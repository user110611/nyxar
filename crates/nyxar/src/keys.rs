//! Keyboard layouts, and the shortcuts that can be moved to other keys.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::RwLock;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::i18n::tr;

/// Character keys held with AltGr report both ctrl and alt.
pub fn is_altgr(m: KeyModifiers) -> bool {
    m.contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

/// The Latin letter on the same key of a Russian or Ukrainian layout, so
/// shortcuts work without switching it.
pub fn latin(c: char) -> char {
    const CYRILLIC: &str = "йцукенгшщзхъфывапролджэячсмитьбюіїє";
    const LATIN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.s]'";
    let lower = c.to_lowercase().next().unwrap_or(c);
    match CYRILLIC.chars().position(|x| x == lower) {
        Some(i) => LATIN.chars().nth(i).unwrap_or(c),
        None => c,
    }
}

/// Makes shortcuts work on any layout, and AltGr type its characters.
pub fn normalize(mut k: KeyEvent) -> KeyEvent {
    let shortcut = KeyModifiers::CONTROL | KeyModifiers::ALT;
    if is_altgr(k.modifiers) {
        k.modifiers -= shortcut;
    } else if k.modifiers.intersects(shortcut)
        && let KeyCode::Char(c) = k.code
    {
        k.code = KeyCode::Char(latin(c).to_ascii_lowercase());
    }
    k
}

/// A key with what is held along with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chord {
    code: KeyCode,
    mods: KeyModifiers,
}

impl Chord {
    pub fn of(k: &KeyEvent) -> Self {
        let k = normalize(*k);
        let mods = k.modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
        match k.code {
            // Terminals differ in whether they name shift here.
            KeyCode::BackTab => Self { code: KeyCode::Tab, mods: mods | KeyModifiers::SHIFT },
            code => Self { code, mods },
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim().to_lowercase();
        let mut mods = KeyModifiers::NONE;
        let mut parts = name.split('+').map(str::trim).collect::<Vec<_>>();
        let key = parts.pop()?;
        for m in parts {
            mods |= match m {
                "ctrl" | "control" => KeyModifiers::CONTROL,
                "alt" | "option" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => return None,
            };
        }
        let mut letters = key.chars();
        let code = match (letters.next()?, letters.next()) {
            (c, None) => KeyCode::Char(latin(c)),
            ('f', Some(_)) if key[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => KeyCode::F(key[1..].parse().ok()?),
            _ => NAMED.iter().find(|(n, _)| *n == key)?.1,
        };
        Some(Self { code, mods })
    }

    fn event(self) -> KeyEvent {
        match self.code {
            KeyCode::Tab if self.mods == KeyModifiers::SHIFT => KeyEvent::new(KeyCode::BackTab, self.mods),
            code => KeyEvent::new(code, self.mods),
        }
    }

    /// Whether the key is free to stand for a shortcut: typing and the keys
    /// that every terminal gives a meaning of its own stay what they are.
    fn is_free(self) -> bool {
        let held = self.mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match self.code {
            KeyCode::F(_) | KeyCode::Insert => true,
            KeyCode::Tab => self.mods == KeyModifiers::SHIFT,
            KeyCode::Char(c) if self.mods.contains(KeyModifiers::CONTROL) => !"cvdjhim[".contains(c),
            KeyCode::Char(_) | KeyCode::Home | KeyCode::End | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Up | KeyCode::Down => held,
            _ => false,
        }
    }
}

const NAMED: [(&str, KeyCode); 10] = [
    ("space", KeyCode::Char(' ')),
    ("insert", KeyCode::Insert),
    ("tab", KeyCode::Tab),
    ("home", KeyCode::Home),
    ("end", KeyCode::End),
    ("pgup", KeyCode::PageUp),
    ("pgdn", KeyCode::PageDown),
    ("up", KeyCode::Up),
    ("down", KeyCode::Down),
    ("plus", KeyCode::Char('+')),
];

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (m, name) in [(KeyModifiers::CONTROL, "ctrl+"), (KeyModifiers::ALT, "alt+"), (KeyModifiers::SHIFT, "shift+")] {
            if self.mods.contains(m) {
                f.write_str(name)?;
            }
        }
        match (NAMED.iter().find(|(_, c)| *c == self.code), self.code) {
            (Some((name, _)), _) => f.write_str(name),
            (None, KeyCode::F(n)) => write!(f, "f{n}"),
            (None, KeyCode::Char(c)) => write!(f, "{c}"),
            (None, other) => write!(f, "{other:?}"),
        }
    }
}

/// The shortcut held to speak.
pub const VOICE: usize = 0;
/// The shortcut that counts the price again.
const RECOUNT: usize = 12;

/// Shortcuts that can be moved: the name in the config and the usual key.
pub const SHORTCUTS: [(&str, &str); 13] = [
    ("voice", "f4"),
    ("image", "alt+v"),
    ("screenshot", "alt+s"),
    ("copy", "alt+c"),
    ("undo", "ctrl+z"),
    ("redo", "ctrl+y"),
    ("mode", "shift+tab"),
    ("history", "ctrl+r"),
    ("expand", "ctrl+o"),
    ("tasks", "ctrl+t"),
    ("help", "f1"),
    ("settings", "f2"),
    ("recount", "f3"),
];

/// What a shortcut does, for the menu.
pub fn about(i: usize) -> &'static str {
    match SHORTCUTS[i].0 {
        "voice" => tr("Hold and speak", "Зажать и говорить"),
        "image" => tr("Attach a copied image", "Прикрепить картинку из буфера"),
        "screenshot" => tr("Take a screenshot", "Сделать скриншот"),
        "copy" => tr("Copy the answer", "Скопировать ответ"),
        "undo" => tr("Undo", "Отменить правку"),
        "redo" => tr("Redo", "Вернуть правку"),
        "mode" => tr("Permission mode", "Режим прав"),
        "history" => tr("Earlier prompts", "Прошлые запросы"),
        "expand" => tr("Expand details", "Развернуть подробности"),
        "tasks" => tr("Task list", "Список задач"),
        "help" => tr("Help", "Справка"),
        "recount" => tr("Count the price again", "Пересчитать цену"),
        _ => tr("Settings", "Настройки"),
    }
}

fn usual(i: usize) -> Chord {
    Chord::parse(SHORTCUTS[i].1).expect("a known key")
}

/// The key to speak, for the reader of the Windows console, which tells only
/// of this one that it was let go.
static TALK: RwLock<Option<Chord>> = RwLock::new(None);

/// Whether a key event is about the key to speak.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_talk(k: &KeyEvent) -> bool {
    *TALK.read().unwrap_or_else(|e| e.into_inner()) == Some(Chord::of(k))
}

/// The keys of the shortcuts, in their order.
pub struct Keys([Chord; SHORTCUTS.len()]);

impl Keys {
    /// The usual keys with those of the config in place. A key that does not
    /// exist or is taken leaves the usual one.
    pub fn new(chosen: &BTreeMap<String, String>) -> Self {
        let mut keys = Self(std::array::from_fn(usual));
        for (i, (name, _)) in SHORTCUTS.iter().enumerate() {
            if let Some(c) = chosen.get(*name).and_then(|k| Chord::parse(k)).filter(|c| c.is_free()) {
                keys.0[i] = c;
            }
        }
        let taken = |keys: &Self, i: usize, c: Chord| keys.0.iter().enumerate().any(|(j, own)| j != i && j != RECOUNT && *own == c);
        for i in 0..RECOUNT {
            if taken(&keys, i, keys.0[i]) && keys.0[i] != usual(i) {
                keys.0[i] = usual(i);
            }
        }
        // f3 was free for the other shortcuts before it got this one, so it
        // gives way to them.
        if taken(&keys, RECOUNT, keys.0[RECOUNT]) {
            let spare = [3].into_iter().chain(5..=24).map(|n| Chord { code: KeyCode::F(n), mods: KeyModifiers::NONE });
            keys.0[RECOUNT] = spare.into_iter().find(|c| !taken(&keys, RECOUNT, *c)).expect("more keys than shortcuts");
        }
        *TALK.write().unwrap_or_else(|e| e.into_inner()) = Some(keys.0[VOICE]);
        keys
    }

    pub fn name(&self, i: usize) -> String {
        self.0[i].to_string()
    }

    pub fn is_usual(&self, i: usize) -> bool {
        self.0[i] == usual(i)
    }

    pub fn is(&self, i: usize, k: &KeyEvent) -> bool {
        self.0[i] == Chord::of(k)
    }

    /// Why a key cannot stand for shortcut `i`.
    pub fn refusal(&self, i: usize, k: &KeyEvent) -> Option<String> {
        let c = Chord::of(k);
        if !c.is_free() {
            return Some(format!("{c}: {}", tr("take f1 to f24, insert, or a key with ctrl or alt", "подойдут f1–f24, insert или клавиша с ctrl либо alt")));
        }
        let other = (0..self.0.len()).find(|&j| j != i && self.0[j] == c)?;
        Some(format!("{c}: {} «{}»", tr("already used for", "уже занята:"), about(other)))
    }

    /// The key press as the rest of the program knows it: a moved shortcut
    /// comes as its usual key, and that key no longer does anything.
    pub fn usual_for(&self, k: KeyEvent) -> Option<KeyEvent> {
        let c = Chord::of(&k);
        if let Some(i) = self.0.iter().position(|own| *own == c) {
            return Some(if self.is_usual(i) { k } else { usual(i).event() });
        }
        (0..self.0.len()).all(|i| usual(i) != c).then_some(k)
    }

    /// Puts the keys in use into a text that names the usual ones.
    pub fn shown(&self, text: &str) -> String {
        let mut out = text.to_string();
        let moved: Vec<_> = (0..self.0.len()).filter(|&i| !self.is_usual(i)).collect();
        // In two steps, as two shortcuts may have changed places.
        for &i in &moved {
            out = out.replace(SHORTCUTS[i].1, &format!("\u{1}{i}\u{2}"));
        }
        for &i in &moved {
            out = out.replace(&format!("\u{1}{i}\u{2}"), &self.name(i));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_cyrillic_keys() {
        assert_eq!("смщкынт".chars().map(latin).collect::<String>(), "cvorsyn");
        assert_eq!(latin('С'), 'c');
        assert_eq!(latin('x'), 'x');
    }

    #[test]
    fn names_of_keys_read_back() {
        for name in ["f4", "alt+v", "ctrl+space", "shift+tab", "ctrl+alt+r", "insert", "ctrl+plus", "alt+pgup"] {
            assert_eq!(Chord::parse(name).unwrap().to_string(), name);
        }
        assert_eq!(Chord::parse("Ctrl + К"), Chord::parse("ctrl+r"));
        for bad in ["", "f0", "f99", "meta+x", "fn", "ctrl+"] {
            assert_eq!(Chord::parse(bad), None, "{bad}");
        }
        assert!((0..SHORTCUTS.len()).all(|i| usual(i).is_free()));
    }

    #[test]
    fn a_moved_shortcut_leaves_its_old_key() {
        let press = |name: &str| Chord::parse(name).unwrap().event();
        let chosen = |list: &[(&str, &str)]| list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let k = Keys::new(&chosen(&[("copy", "alt+x"), ("undo", "ctrl+y"), ("redo", "ctrl+z"), ("help", "a"), ("tasks", "f2")]));
        assert_eq!(k.usual_for(press("alt+x")), Some(press("alt+c")));
        assert_eq!(k.usual_for(press("alt+c")), None);
        assert_eq!(k.usual_for(press("ctrl+z")), Some(press("ctrl+y")));
        assert_eq!(k.usual_for(press("a")), Some(press("a")));
        // A letter is for typing, and settings already have f2.
        assert_eq!((k.name(10), k.name(9)), ("f1".into(), "ctrl+t".into()));
        assert_eq!(k.shown("alt+c, ctrl+z / ctrl+y, f1"), "alt+x, ctrl+y / ctrl+z, f1");
        assert!(k.refusal(VOICE, &press("f2")).is_some() && k.refusal(VOICE, &press("x")).is_some());
        assert!(k.refusal(VOICE, &press("ctrl+space")).is_none() && k.refusal(VOICE, &press("f4")).is_none());
        // Who had moved one to f3 keeps it, and the price gets the next free key.
        let k = Keys::new(&chosen(&[("voice", "f3"), ("copy", "f5")]));
        assert_eq!((k.name(VOICE), k.name(RECOUNT), k.shown("f3")), ("f3".into(), "f6".into(), "f6".into()));
        assert_eq!((k.usual_for(press("f3")), k.usual_for(press("f6"))), (Some(press("f4")), Some(press("f3"))));
        let k = Keys::new(&chosen(&[("screenshot", "f3"), ("recount", "f4")]));
        assert_eq!((k.name(VOICE), k.name(2), k.name(RECOUNT)), ("f4".into(), "f3".into(), "f5".into()));
        assert_eq!(Keys::new(&chosen(&[("recount", "f2")])).name(RECOUNT), "f3");
        assert_eq!((SHORTCUTS[RECOUNT].0, Keys::new(&BTreeMap::new()).name(RECOUNT)), ("recount", "f3".into()));
    }
}
