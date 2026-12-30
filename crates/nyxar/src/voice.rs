//! Turns speech into text on this computer, with TinyASR.
//!
//! Nothing that is said leaves the computer. The files for a language are
//! downloaded once, when the user asks for it.

use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use nyxar_config::Config;
use tinyasr::{Event, Models, Options, Session, Word};

use crate::i18n;
use crate::mic;
use crate::speech::{LANGUAGES, Language, PACKS, Pack, VAD};
use crate::update;

/// The revision of the files; their checksums are in the program.
const FILES: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models";
/// The models take about 100 MB of memory, so they go when nobody speaks.
const KEEP: Duration = Duration::from_secs(300);
/// A forgotten microphone turns itself off.
pub const LONGEST: Duration = Duration::from_secs(600);
/// Far above the size of any unpacked file.
const MAX_BYTES: u64 = 200 << 20;

/// What the recognizer reports.
#[derive(Debug)]
pub enum Said {
    /// How loud it is, 0 to 1.
    Level(f32),
    /// All of the text so far; its end may still change.
    Text(String),
    Done(Result<String, String>),
}

/// The language that is spoken: the chosen one, or that of the interface.
pub fn language(cfg: &Config) -> &'static Language {
    find(&cfg.voice_language).or_else(|| find(i18n::known(&cfg.language)?)).unwrap_or(&LANGUAGES[0])
}

/// A language by its code or by a name, whole or by its beginning.
pub fn find(name: &str) -> Option<&'static Language> {
    let name = name.trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    let same = |l: &&Language| [l.code, l.name, l.english].iter().any(|n| n.to_lowercase() == name);
    let begins = |l: &&Language| [l.name, l.english].iter().any(|n| n.to_lowercase().starts_with(&name));
    LANGUAGES.iter().find(same).or_else(|| LANGUAGES.iter().find(begins))
}

fn folder() -> Result<PathBuf> {
    // A test neither uses the files of the user nor turns on the microphone.
    #[cfg(test)]
    return std::env::var_os("NYXAR_VOICE_DIR").map(PathBuf::from).context("no files in tests");
    #[cfg(not(test))]
    Ok(Config::data_dir()?.join("voice"))
}

fn needed(l: &Language) -> [&'static Pack; 2] {
    [&VAD, &PACKS[l.pack]]
}

/// The files of a language that are not here yet.
fn missing(l: &Language) -> Vec<&'static Pack> {
    let Ok(dir) = folder() else { return needed(l).into() };
    needed(l).into_iter().filter(|p| !dir.join(p.name).is_file()).collect()
}

pub fn is_ready(l: &Language) -> bool {
    missing(l).is_empty()
}

/// Megabytes still to download.
pub fn megabytes(l: &Language) -> u64 {
    missing(l).iter().map(|p| p.bytes).sum::<u64>().div_ceil(1_000_000)
}

/// Downloads what a language needs. `progress` gets percents.
pub async fn fetch(l: &'static Language, progress: impl Fn(u8)) -> Result<()> {
    let dir = folder()?;
    std::fs::create_dir_all(&dir)?;
    let packs = missing(l);
    let all: u64 = packs.iter().map(|p| p.bytes).sum::<u64>().max(1);
    let mut before = 0;
    for p in packs {
        let bytes = update::get(&format!("{FILES}/{}.gz", p.name), |n, _| progress(((before + n) * 100 / all).min(100) as u8)).await?;
        if update::checksum(&bytes) != p.sha256 {
            bail!(update::damaged());
        }
        let to = dir.join(p.name);
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut file = Vec::new();
            flate2::read::GzDecoder::new(&bytes[..]).take(MAX_BYTES).read_to_end(&mut file)?;
            // A file under its own name is always whole.
            let part = to.with_extension(format!("part{}", std::process::id()));
            std::fs::write(&part, file)?;
            std::fs::rename(&part, &to)?;
            Ok(())
        })
        .await??;
        before += p.bytes;
    }
    Ok(())
}

/// The models used last: their pack, and when.
static LOADED: Mutex<Option<(usize, Arc<Models>, Instant)>> = Mutex::new(None);

fn models(l: &Language) -> Result<Arc<Models>> {
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((pack, m, used)) = &mut *loaded
        && *pack == l.pack
    {
        *used = Instant::now();
        return Ok(m.clone());
    }
    *loaded = None;
    let dir = folder()?;
    let mut m = Models::load_file(dir.join(PACKS[l.pack].name), dir.join(VAD.name)).map_err(|e| anyhow!("{}: {e}", PACKS[l.pack].name))?;
    // More threads than this do not make it faster.
    m.set_threads(std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4));
    let m = Arc::new(m);
    *loaded = Some((l.pack, m.clone(), Instant::now()));
    Ok(m)
}

/// Frees the models once they have not been used for a while.
pub fn tidy() {
    if let Ok(mut loaded) = LOADED.try_lock()
        && loaded.as_ref().is_some_and(|(_, m, used)| used.elapsed() > KEEP && Arc::strong_count(m) == 1)
    {
        *loaded = None;
    }
}

/// The words so far: the final ones, then those that may still change.
#[derive(Default)]
struct Transcript {
    sure: Vec<Word>,
    open: Vec<Word>,
}

impl Transcript {
    /// Returns whether anything changed.
    fn take(&mut self, events: Vec<Event>) -> bool {
        let mut changed = false;
        for e in events {
            changed = true;
            match e {
                Event::Commit(words) => {
                    self.sure.extend(words);
                    self.open.clear();
                }
                Event::Replace(words) => {
                    self.sure = words;
                    self.open.clear();
                }
                Event::Partial { open, tail } => self.open = [open, tail].concat(),
                Event::Eou { .. } => changed = false,
            }
        }
        changed
    }

    fn text(&self) -> String {
        let mut s = String::new();
        for w in self.sure.iter().chain(&self.open) {
            if !s.is_empty() && !w.join {
                s.push(' ');
            }
            s.push_str(&w.text);
        }
        s
    }

    /// The text once nobody speaks. The recognizer ends a sentence that broke
    /// off with dots, but here the user may just go on typing.
    fn finished(&self) -> String {
        let text = self.text();
        text.trim().trim_end_matches("...").trim_end_matches('…').to_string()
    }
}

/// How loud a piece of sound is: quiet speech is near 0.3, loud near 1.
fn loudness(sound: &[i16]) -> f32 {
    let power = sound.iter().map(|s| (f32::from(*s) / 32_768.0).powi(2)).sum::<f32>() / sound.len().max(1) as f32;
    ((10.0 * power.max(1e-9).log10() + 55.0) / 45.0).clamp(0.0, 1.0)
}

/// Recognizes what `record` hears until it returns.
fn recognize(l: &Language, stop: &AtomicBool, record: impl FnOnce(&mut dyn FnMut(&[i16])) -> Result<()> + Send, tell: &(impl Fn(Said) + Sync)) -> Result<String> {
    let (tx, rx) = channel::<Vec<i16>>();
    std::thread::scope(|scope| {
        // Sound is kept from the first moment, while the models still load.
        let recorder = scope.spawn(move || {
            record(&mut |sound: &[i16]| {
                tell(Said::Level(loudness(sound)));
                let _ = tx.send(sound.to_vec());
            })
        });
        let text = (|| {
            let models = models(l)?;
            let clock = Instant::now();
            let options = Options { clock: Some(Box::new(move || clock.elapsed().as_secs_f64())), ..Default::default() };
            let mut session = Session::new(&models, l.code, options).map_err(|e| anyhow!(e))?;
            let mut words = Transcript::default();
            while let Ok(mut sound) = rx.recv() {
                sound.extend(rx.try_iter().flatten());
                let sound: Vec<f32> = sound.into_iter().map(|s| f32::from(s) / 32_768.0).collect();
                if words.take(session.push(&sound)) {
                    tell(Said::Text(words.text()));
                }
            }
            words.take(session.finish());
            Ok(words.finished())
        })();
        if text.is_err() {
            stop.store(true, Ordering::Relaxed);
        }
        recorder.join().map_err(|_| anyhow!("the recorder failed"))??;
        text
    })
}

/// Listens to the microphone until `stop` is set, on threads of its own.
pub fn listen(l: &'static Language, stop: Arc<AtomicBool>, tell: impl Fn(Said) + Send + Sync + 'static) {
    std::thread::spawn(move || {
        let work = std::panic::AssertUnwindSafe(|| recognize(l, &stop, |hear| mic::record(&stop, hear), &tell));
        let result = std::panic::catch_unwind(work).unwrap_or_else(|_| Err(anyhow!("the recognizer failed")));
        tell(Said::Done(result.context(l.english).map_err(|e| format!("{e:#}"))));
    });
}

/// Tells holding a key from tapping it.
///
/// Held, it records until it is let go. Tapped, it records until the next tap.
/// Many terminals do not tell when a key is let go, or say so at once: there
/// the key counts as held for as long as it repeats.
#[derive(Debug)]
pub struct Hold {
    pub began: Instant,
    last: Instant,
    repeats: u32,
    release: Release,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Release {
    Unknown,
    /// Came with the press, so it tells nothing.
    Fake,
    /// Came soon: a tap.
    Tap,
}

/// Quicker than a finger.
const AT_ONCE: Duration = Duration::from_millis(40);
const TAP: Duration = Duration::from_millis(350);
/// The longest wait before a held key starts to repeat, and between repeats.
const FIRST_REPEAT: Duration = Duration::from_millis(1100);
const NEXT_REPEAT: Duration = Duration::from_millis(400);

impl Hold {
    pub fn new(now: Instant) -> Self {
        Self { began: now, last: now, repeats: 0, release: Release::Unknown }
    }

    /// The key again. Returns whether to stop, as the other two do.
    pub fn press(&mut self, now: Instant) -> bool {
        let gap = now - std::mem::replace(&mut self.last, now);
        if self.release == Release::Tap || gap > if self.repeats == 0 { FIRST_REPEAT } else { NEXT_REPEAT } {
            return true;
        }
        self.repeats += 1;
        false
    }

    pub fn let_go(&mut self, now: Instant) -> bool {
        if self.release != Release::Unknown {
            return false;
        }
        match now - self.began {
            d if d < AT_ONCE => self.release = Release::Fake,
            d if d < TAP => self.release = Release::Tap,
            _ => return true,
        }
        false
    }

    pub fn tick(&self, now: Instant) -> bool {
        now - self.began > LONGEST || (self.repeats > 0 && self.release != Release::Tap && now - self.last > NEXT_REPEAT)
    }

    /// Whether the next tap ends it, rather than letting go.
    pub fn is_tapped(&self) -> bool {
        self.release == Release::Tap || (self.repeats == 0 && self.last.elapsed() > FIRST_REPEAT && self.release == Release::Fake)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> Word {
        Word { text: text.into(), start: 0.0, end: 0.0, join }
    }

    #[test]
    fn a_held_key_and_a_tapped_one() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // Let go after a while, with and without repeats in between.
        let mut h = Hold::new(t0);
        assert!(!h.press(at(500)) && !h.press(at(530)) && !h.tick(at(600)));
        assert!(h.let_go(at(610)));
        assert!(Hold::new(t0).let_go(at(2000)));
        // A tap goes on until the next one.
        let mut h = Hold::new(t0);
        assert!(!h.let_go(at(90)) && h.is_tapped() && !h.tick(at(60_000)));
        assert!(h.press(at(60_000)));
        assert!(h.tick(t0 + LONGEST + Duration::from_secs(1)));
        // A terminal that lets go at once: held while it repeats.
        let mut h = Hold::new(t0);
        for ms in [0, 500, 533, 566] {
            assert!(ms == 0 || !h.press(at(ms)));
            assert!(!h.let_go(at(ms + 1)));
        }
        assert!(!h.tick(at(900)) && h.tick(at(1000)));
        // The same without repeats: the second tap ends it.
        let mut h = Hold::new(t0);
        assert!(!h.let_go(at(1)) && !h.tick(at(5000)) && h.press(at(5000)));
    }

    #[test]
    fn words_become_text() {
        let mut t = Transcript::default();
        assert!(t.take(vec![Event::Partial { open: vec![word("Привет", false)], tail: vec![word("ми", false)] }]));
        assert_eq!(t.text(), "Привет ми");
        t.take(vec![Event::Commit(vec![word("Привет,", false), word("мир...", false)])]);
        assert_eq!((t.text().as_str(), t.finished().as_str()), ("Привет, мир...", "Привет, мир"));
        let mut zh = Transcript::default();
        zh.take(vec![Event::Commit(vec![word("你", false), word("好", true), word("。", true)])]);
        assert_eq!(zh.finished(), "你好。");
    }

    #[test]
    fn finds_languages() {
        let mut c = Config { language: "ru".into(), ..Default::default() };
        assert_eq!(language(&c).code, "ru");
        c.voice_language = "it".into();
        assert_eq!(language(&c).code, "it");
        c.voice_language = "klingon".into();
        assert_eq!(language(&c).code, "ru");
        assert_eq!(find("укр").map(|l| l.code), Some("uk"));
        assert_eq!(find("german").map(|l| l.code), Some("de"));
        for l in LANGUAGES {
            assert!(l.pack < PACKS.len() && find(l.code).unwrap().code == l.code, "{}", l.code);
        }
        for (i, p) in PACKS.iter().enumerate() {
            assert!(LANGUAGES.iter().any(|l| l.pack == i) && p.sha256.len() == 64, "{}", p.name);
        }
    }

    #[test]
    fn loudness_stays_in_range() {
        assert_eq!(loudness(&[0; 800]), 0.0);
        assert_eq!(loudness(&[i16::MIN; 800]), 1.0);
        assert!((0.2..0.8).contains(&loudness(&[600, -600].repeat(400))));
    }

    /// Recognizes a real recording. Needs the files of its language:
    /// NYXAR_VOICE_DIR, NYXAR_VOICE_LANG and NYXAR_VOICE_PCM (16 kHz, 16-bit).
    #[test]
    fn recognizes_a_recording() {
        let (Ok(pcm), Ok(lang)) = (std::env::var("NYXAR_VOICE_PCM"), std::env::var("NYXAR_VOICE_LANG")) else { return };
        let bytes = std::fs::read(pcm).unwrap();
        let sound: Vec<i16> = bytes.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        let l = find(&lang).unwrap();
        // The second time at the speed of speech.
        for pause in [0, 50] {
            let began = Instant::now();
            let steps = Mutex::new(0);
            let play = |hear: &mut dyn FnMut(&[i16])| {
                for piece in sound.chunks(800) {
                    hear(piece);
                    std::thread::sleep(Duration::from_millis(pause));
                }
                Ok(())
            };
            let text = recognize(l, &AtomicBool::new(false), play, &|s| {
                if let Said::Text(t) = s {
                    println!("{t}");
                    *steps.lock().unwrap() += 1;
                }
            });
            println!("{:.1} s of sound in {:?}, {} steps: {}", sound.len() as f32 / 16_000.0, began.elapsed(), steps.lock().unwrap(), text.unwrap());
        }
    }
}
