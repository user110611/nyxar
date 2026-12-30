//! Speaking a prompt: the key and the button, what is on them, and the text.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use crate::app::{App, Overlay, PickItem, PickKind, Picker, SettingsMenu, UiMsg};
use crate::i18n::tr;
use crate::keys::{self, Keys, SHORTCUTS, VOICE};
use crate::settings;
use crate::speech::{LANGUAGES, Language};
use crate::voice::{self, Hold, Said};

/// How many levels of sound the button shows.
pub const LEVELS: usize = 8;

#[derive(Default)]
pub enum Phase {
    #[default]
    Off,
    /// Downloading a language: percents.
    Fetching(u8),
    Listening(Hold),
    /// Nobody speaks any more; the last words are on their way.
    Writing,
}

#[derive(Default)]
pub struct Voice {
    pub phase: Phase,
    /// How loud the last pieces of sound were.
    pub levels: VecDeque<f32>,
    began: Option<Instant>,
    /// Where the button was drawn.
    pub button: Rect,
    /// A word on the button for a moment.
    note: Option<(&'static str, Instant)>,
    /// Counts the recordings, to tell late words of an earlier one.
    round: u64,
    stop: Arc<AtomicBool>,
    /// The words go to the side chat.
    side: bool,
    /// Send the prompt as soon as the last words are there.
    send: bool,
}

impl Voice {
    pub fn is_on(&self) -> bool {
        matches!(self.phase, Phase::Listening(_) | Phase::Writing)
    }

    pub fn note(&self) -> Option<&'static str> {
        self.note.filter(|(_, at)| at.elapsed() < Duration::from_millis(2500)).map(|(n, _)| n)
    }
}

/// The question before the first download.
pub struct VoiceOffer {
    pub language: &'static Language,
}

/// A shortcut that waits for its new key.
pub struct Rebind {
    pub shortcut: usize,
    pub problem: Option<String>,
    /// The row of the settings to go back to; without it, the list of keys.
    settings: Option<usize>,
}

impl App {
    /// The key or the button was pressed, or repeats while it is held.
    pub fn voice_press(&mut self) {
        let now = Instant::now();
        match &mut self.voice.phase {
            Phase::Fetching(_) | Phase::Writing => {}
            Phase::Listening(h) => {
                if h.press(now) {
                    self.voice_stop();
                }
            }
            Phase::Off if !self.cfg.voice || !matches!(self.overlay, Overlay::None) => {}
            Phase::Off => {
                let language = voice::language(&self.cfg);
                if !voice::is_ready(language) {
                    self.overlay = Overlay::VoiceOffer(VoiceOffer { language });
                    return;
                }
                self.begin_dictation(now);
                let (round, tx) = (self.voice.round, self.ui_tx.clone());
                voice::listen(language, self.voice.stop.clone(), move |said| {
                    let _ = tx.send(UiMsg::Voice(round, said));
                });
            }
        }
    }

    pub(crate) fn begin_dictation(&mut self, now: Instant) {
        self.sel.clear();
        self.input.begin_dictation();
        let round = self.voice.round + 1;
        self.voice = Voice { phase: Phase::Listening(Hold::new(now)), began: Some(now), round, side: self.side.here, button: self.voice.button, ..Default::default() };
    }

    /// Milliseconds since the recording began.
    pub fn voice_clock(&self) -> u64 {
        self.voice.began.map_or(0, |at| at.elapsed().as_millis() as u64)
    }

    pub fn voice_let_go(&mut self) {
        if let Phase::Listening(h) = &mut self.voice.phase
            && h.let_go(Instant::now())
        {
            self.voice_stop();
        }
    }

    /// Stops recording; the last words still come.
    fn voice_stop(&mut self) {
        self.voice.stop.store(true, Ordering::Relaxed);
        self.voice.phase = Phase::Writing;
    }

    /// Takes the words back.
    fn voice_cancel(&mut self) {
        self.voice.stop.store(true, Ordering::Relaxed);
        self.voice.round += 1;
        self.voice.phase = Phase::Off;
        self.with_dictated(|app| {
            app.input.hear("");
            app.input.end_dictation();
        });
    }

    /// Does something in the chat that the words go to.
    fn with_dictated(&mut self, f: impl FnOnce(&mut Self)) {
        let other = self.voice.side != self.side.here;
        if other {
            self.swap_side();
        }
        f(self);
        if other {
            self.swap_side();
        }
    }

    /// Keys while a prompt is spoken: only those that end it do anything.
    pub fn on_voice_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Esc => self.voice_cancel(),
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => self.voice_cancel(),
            KeyCode::Enter => {
                self.voice.send = true;
                if !matches!(self.voice.phase, Phase::Writing) {
                    self.voice_stop();
                }
            }
            _ => {}
        }
    }

    /// Returns whether the button changes with time.
    pub fn voice_tick(&mut self) -> bool {
        voice::tidy();
        if self.voice.is_on() && self.voice.side && !self.side.open {
            self.voice_cancel();
        }
        if matches!(&self.voice.phase, Phase::Listening(h) if h.tick(Instant::now())) {
            self.voice_stop();
        }
        if self.voice.note.is_some() && self.voice.note().is_none() {
            self.voice.note = None;
            return true;
        }
        self.voice.is_on()
    }

    pub fn on_said(&mut self, round: u64, said: Said) {
        if round != self.voice.round || !self.voice.is_on() {
            return;
        }
        match said {
            Said::Level(l) => {
                self.voice.levels.push_back(l);
                if self.voice.levels.len() > LEVELS {
                    self.voice.levels.pop_front();
                }
            }
            Said::Text(text) => self.with_dictated(|app| app.input.hear(&text)),
            Said::Done(result) => {
                self.voice.phase = Phase::Off;
                let text = result.as_deref().unwrap_or_default().to_string();
                self.with_dictated(|app| {
                    // After a failure, the words that came through stay.
                    if result.is_ok() {
                        app.input.hear(&text);
                    }
                    app.input.end_dictation();
                });
                match result {
                    Ok(t) if t.is_empty() => {
                        self.voice.send = false;
                        self.voice.note = Some((tr("nothing heard", "ничего не слышно"), Instant::now()));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        self.voice.send = false;
                        self.voice_problem(&e);
                    }
                }
            }
        }
    }

    fn voice_problem(&mut self, e: &str) {
        self.error(format!("{}: {e}", tr("Voice input", "Голосовой ввод")));
    }

    /// Sends a prompt whose last words have just come.
    pub async fn send_spoken(&mut self) {
        if !self.voice.send || self.voice.is_on() {
            return;
        }
        self.voice.send = false;
        let other = self.voice.side != self.side.here;
        if other {
            self.swap_side();
        }
        if !self.input.is_empty() {
            self.submit().await;
        }
        if other {
            self.swap_side();
        }
    }

    // ----- languages -----------------------------------------------------

    /// Lists the languages that can be spoken.
    pub fn open_voice_languages(&mut self) {
        let now = voice::language(&self.cfg).code;
        let items: Vec<PickItem> = LANGUAGES
            .iter()
            .map(|l| {
                let state = match voice::megabytes(l) {
                    0 => tr("✓ ready", "✓ готов").to_string(),
                    mb => format!("{mb} {}", tr("MB", "МБ")),
                };
                PickItem { key: l.code.into(), label: l.name.into(), detail: format!("{:<26}{state}", l.english), group: String::new() }
            })
            .collect();
        let mut p = Picker::new(
            PickKind::Voice,
            tr("Language to speak", "Язык голосового ввода"),
            items,
            tr("↑↓ select · enter choose · type to search · esc close", "↑↓ выбор · enter выбрать · буквы: поиск · esc закрыть"),
        );
        p.sel = LANGUAGES.iter().position(|l| l.code == now).unwrap_or(0);
        self.overlay = Overlay::Picker(p);
    }

    pub fn choose_voice_language(&mut self, l: &'static Language) {
        if let Err(e) = self.apply_setting(settings::Id::VoiceLanguage, l.code) {
            return self.voice_problem(&e.to_string());
        }
        if voice::is_ready(l) {
            self.voice.note = Some((l.name, Instant::now()));
        } else if !matches!(self.voice.phase, Phase::Fetching(_)) {
            self.overlay = Overlay::VoiceOffer(VoiceOffer { language: l });
        }
    }

    /// Keys in the question before a download. Returns whether it stays open.
    pub fn on_offer_key(&mut self, offer: &VoiceOffer, k: KeyEvent) -> bool {
        match k.code {
            KeyCode::Enter => {
                self.voice.phase = Phase::Fetching(0);
                let (tx, language) = (self.ui_tx.clone(), offer.language);
                tokio::spawn(async move {
                    let last = std::sync::atomic::AtomicU8::new(0);
                    let result = voice::fetch(language, |percent| {
                        if last.swap(percent, Ordering::Relaxed) != percent {
                            let _ = tx.send(UiMsg::VoiceFile(Ok(percent)));
                        }
                    });
                    let _ = tx.send(match result.await {
                        Ok(()) => UiMsg::VoiceReady,
                        Err(e) => UiMsg::VoiceFile(Err(format!("{e:#}"))),
                    });
                });
                false
            }
            KeyCode::Tab => {
                self.open_voice_languages();
                false
            }
            KeyCode::Esc => false,
            _ => true,
        }
    }

    pub fn on_voice_file(&mut self, state: Result<u8, String>) {
        match state {
            Ok(percent) => self.voice.phase = Phase::Fetching(percent),
            Err(e) => {
                self.voice.phase = Phase::Off;
                self.voice_problem(&e);
            }
        }
    }

    pub fn on_voice_ready(&mut self) {
        self.voice.phase = Phase::Off;
        let text = tr("Voice input is ready. Hold {key} and speak.", "Голосовой ввод готов. Зажмите {key} и говорите.");
        self.success(text.replace("{key}", &self.keys.name(VOICE)));
    }

    // ----- shortcuts -----------------------------------------------------

    /// Takes the shortcuts from the config.
    pub fn read_keys(&mut self) {
        self.keys = Keys::new(&self.cfg.keys);
        // Lines that are laid out already may name a key.
        self.cache = Default::default();
        self.swap_side();
        self.cache = Default::default();
        self.swap_side();
    }

    /// Lists the shortcuts, to move one to another key.
    pub fn open_shortcuts(&mut self, at: usize) {
        let items = (0..SHORTCUTS.len())
            .map(|i| {
                let was = if self.keys.is_usual(i) { String::new() } else { format!("  ({})", SHORTCUTS[i].1) };
                PickItem { key: SHORTCUTS[i].0.into(), label: keys::about(i).into(), detail: self.keys.name(i) + &was, group: String::new() }
            })
            .collect();
        let hint = tr("↑↓ select · enter change the key · esc close", "↑↓ выбор · enter сменить клавишу · esc закрыть");
        let mut p = Picker::new(PickKind::Shortcut, tr("Shortcuts", "Горячие клавиши"), items, hint);
        p.sel = at;
        self.overlay = Overlay::Picker(p);
    }

    pub fn rebind(&mut self, shortcut: usize, settings: Option<usize>) {
        self.overlay = Overlay::Rebind(Rebind { shortcut, problem: None, settings });
    }

    pub fn on_rebind_key(&mut self, mut r: Rebind, k: KeyEvent) {
        let name = SHORTCUTS[r.shortcut].0;
        match k.code {
            KeyCode::Esc => {}
            KeyCode::Backspace | KeyCode::Delete => self.save_shortcut(name, None),
            _ => match self.keys.refusal(r.shortcut, &k) {
                Some(why) => {
                    r.problem = Some(why);
                    self.overlay = Overlay::Rebind(r);
                    return;
                }
                None => self.save_shortcut(name, Some(keys::Chord::of(&k).to_string())),
            },
        }
        match r.settings {
            Some(sel) => self.overlay = Overlay::Settings(SettingsMenu { sel, ..Default::default() }),
            None => self.open_shortcuts(r.shortcut),
        }
    }

    fn save_shortcut(&mut self, name: &str, key: Option<String>) {
        let usual = SHORTCUTS.iter().find(|(n, _)| *n == name).map(|(_, k)| *k);
        let key = key.filter(|k| Some(k.as_str()) != usual);
        let put = |c: &mut nyxar_config::Config| match &key {
            Some(k) => {
                c.keys.insert(name.into(), k.clone());
            }
            None => {
                c.keys.remove(name);
            }
        };
        put(&mut self.cfg);
        self.save_setting(put);
        self.read_keys();
    }
}
