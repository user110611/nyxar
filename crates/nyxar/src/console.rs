//! Keyboard, paste and wheel input from the Windows console.
//!
//! crossterm's reader does not fit a chat: the console delivers a paste as
//! ordinary key presses, line breaks included, so every pasted line would be
//! sent as its own message. crossterm also reports characters missing from
//! the keyboard layout, such as « or —, as released keys, and takes ten
//! seconds to read a log of 80 000 characters.
//!
//! The keys of a paste arrive microseconds apart, which nobody can type: such
//! a burst becomes one paste event.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::Arc;
use std::thread::JoinHandle;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Console::{
    DOUBLE_CLICK, FROM_LEFT_1ST_BUTTON_PRESSED, GetNumberOfConsoleInputEvents, GetStdHandle, INPUT_RECORD, KEY_EVENT, LEFT_ALT_PRESSED, LEFT_CTRL_PRESSED, MOUSE_EVENT, MOUSE_EVENT_RECORD, MOUSE_MOVED, MOUSE_WHEELED,
    RIGHT_ALT_PRESSED, RIGHT_CTRL_PRESSED, ReadConsoleInputW, SHIFT_PRESSED, STD_INPUT_HANDLE, WINDOW_BUFFER_SIZE_EVENT,
};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};

use crate::keys::{is_altgr, is_talk};

/// How long to wait for the key after a typed one, in milliseconds.
const NEXT_KEY: u32 = 4;
/// The same after enter, where sending half a paste would hurt.
const AFTER_ENTER: u32 = 20;
/// Gap allowed inside a burst, which a busy terminal may deliver in pieces.
const IN_BURST: u32 = 50;
/// The shortest burst taken for a paste.
const BURST: usize = 3;

/// The console being read, on a thread of its own.
pub struct Console {
    pub events: UnboundedReceiver<io::Result<Event>>,
    stop: Arc<OwnedHandle>,
    thread: JoinHandle<()>,
}

impl Console {
    pub fn start() -> io::Result<Self> {
        // SAFETY: a new event that nothing else owns.
        let stop = unsafe {
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if event.is_null() {
                return Err(io::Error::last_os_error());
            }
            Arc::new(OwnedHandle::from_raw_handle(event))
        };
        let (tx, events) = unbounded();
        let signal = stop.clone();
        let thread = std::thread::spawn(move || {
            if let Err(e) = read(&tx, &signal) {
                let _ = tx.unbounded_send(Err(e));
            }
        });
        Ok(Self { events, stop, thread })
    }

    /// Leaves the keyboard to another program.
    pub fn stop(self) {
        // SAFETY: the handle is open for as long as `self` is.
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        let _ = self.thread.join();
    }
}

fn read(tx: &UnboundedSender<io::Result<Event>>, stop: &OwnedHandle) -> io::Result<()> {
    const CHUNK: usize = 4096;
    let mut burst = Burst::default();
    let mut high = None;
    let mut held = false;
    // The key to speak while it is down, as only its release matters.
    let mut talk: Option<(u16, KeyEvent)> = None;
    let mut taken = TakenPaste::default();
    let mut out = Vec::new();
    // SAFETY: an all-zero INPUT_RECORD is valid, the buffer is CHUNK records
    // long, and each union is read as the kind EventType names.
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE);
        let mut records: Vec<INPUT_RECORD> = vec![std::mem::zeroed(); CHUNK];
        loop {
            let handles = [stop.as_raw_handle(), input];
            let woken = WaitForMultipleObjects(2, handles.as_ptr(), 0, burst.wait());
            if woken == WAIT_OBJECT_0 {
                return Ok(());
            }
            let mut n = 0;
            if woken == WAIT_TIMEOUT {
                burst.end(&mut out);
            } else if GetNumberOfConsoleInputEvents(input, &mut n) != 0 && n == 0 {
                // Another program was faster; reading now would block.
                continue;
            } else {
                if ReadConsoleInputW(input, records.as_mut_ptr(), CHUNK as u32, &mut n) == 0 {
                    return Err(io::Error::last_os_error());
                }
                for r in &records[..n as usize] {
                    match u32::from(r.EventType) {
                        KEY_EVENT => {
                            let k = r.Event.KeyEvent;
                            let key = Key {
                                down: k.bKeyDown != 0,
                                vk: k.wVirtualKeyCode,
                                unit: k.uChar.UnicodeChar,
                                state: k.dwControlKeyState,
                            };
                            if !key.down
                                && let Some((_, k)) = talk.take_if(|(vk, _)| *vk == key.vk)
                            {
                                burst.end(&mut out);
                                out.push(Event::Key(KeyEvent { kind: KeyEventKind::Release, ..k }));
                                continue;
                            }
                            if taken.is_over(key) {
                                burst.end(&mut out);
                                out.push(Event::Key(KeyEvent { kind: KeyEventKind::Release, ..KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL) }));
                                continue;
                            }
                            let Some(event) = key.event(&mut high) else { continue };
                            if key.down && is_talk(&event) {
                                talk = Some((key.vk, event));
                            }
                            for _ in 0..k.wRepeatCount.max(1) {
                                burst.push(event, key.unit, &mut out);
                            }
                        }
                        MOUSE_EVENT if r.Event.MouseEvent.dwEventFlags == MOUSE_WHEELED => {
                            let m = r.Event.MouseEvent;
                            let up = (m.dwButtonState as i32) > 0;
                            burst.end(&mut out);
                            out.push(Event::Mouse(MouseEvent {
                                kind: if up { MouseEventKind::ScrollUp } else { MouseEventKind::ScrollDown },
                                column: m.dwMousePosition.X.max(0) as u16,
                                row: m.dwMousePosition.Y.max(0) as u16,
                                modifiers: modifiers(m.dwControlKeyState),
                            }));
                        }
                        // The left button; moves without it are left out.
                        MOUSE_EVENT => {
                            let m = r.Event.MouseEvent;
                            let Some(kind) = left_button(&m, &mut held) else { continue };
                            burst.end(&mut out);
                            out.push(Event::Mouse(MouseEvent {
                                kind,
                                column: m.dwMousePosition.X.max(0) as u16,
                                row: m.dwMousePosition.Y.max(0) as u16,
                                modifiers: KeyModifiers::NONE,
                            }));
                        }
                        WINDOW_BUFFER_SIZE_EVENT => {
                            let size = r.Event.WindowBufferSizeEvent.dwSize;
                            out.push(Event::Resize(size.X.max(0) as u16, size.Y.max(0) as u16));
                        }
                        _ => {}
                    }
                }
            }
            for event in out.drain(..) {
                if tx.unbounded_send(Ok(event)).is_err() {
                    return Ok(());
                }
            }
        }
    }
}

/// What a mouse record says about the left button, which was `held` or not.
fn left_button(m: &MOUSE_EVENT_RECORD, held: &mut bool) -> Option<MouseEventKind> {
    // For the wheel the upper half of the state is the distance.
    if m.dwEventFlags & !(MOUSE_MOVED | DOUBLE_CLICK) != 0 {
        return None;
    }
    let down = m.dwButtonState & FROM_LEFT_1ST_BUTTON_PRESSED != 0;
    match (std::mem::replace(held, down), down) {
        (false, true) => Some(MouseEventKind::Down(MouseButton::Left)),
        (true, true) => Some(MouseEventKind::Drag(MouseButton::Left)),
        (true, false) => Some(MouseEventKind::Up(MouseButton::Left)),
        (false, false) => None,
    }
}

/// Notices a ctrl+v that the terminal kept for itself.
///
/// Windows Terminal and the older console paste the text of the clipboard on
/// their own, and do nothing when there is only a picture. The program then
/// sees ctrl going down and v going up, but never v going down.
#[derive(Default)]
struct TakenPaste {
    ctrl: bool,
    v: bool,
}

impl TakenPaste {
    /// Whether this event ends such a ctrl+v.
    fn is_over(&mut self, key: Key) -> bool {
        const CTRL: u16 = 0x11;
        const V: u16 = 0x56;
        match (key.vk, key.down) {
            // It may go up before v does.
            (CTRL, down) => self.ctrl |= down,
            (V, false) => {
                let ctrl = std::mem::take(&mut self.ctrl);
                let mods = modifiers(key.state) - KeyModifiers::CONTROL;
                return !std::mem::take(&mut self.v) && ctrl && mods.is_empty();
            }
            (vk, true) => (self.v, self.ctrl) = (vk == V, false),
            _ => {}
        }
        false
    }
}

/// Characters that arrived together so far.
#[derive(Default)]
struct Burst {
    keys: Vec<KeyEvent>,
    text: String,
}

impl Burst {
    /// How long the next character may take to belong to the burst.
    fn wait(&self) -> u32 {
        match self.text.chars().next_back() {
            None => INFINITE,
            _ if self.keys.len() >= BURST => IN_BURST,
            Some('\n') => AFTER_ENTER,
            _ => NEXT_KEY,
        }
    }

    fn push(&mut self, key: KeyEvent, unit: u16, out: &mut Vec<Event>) {
        match typed(&key, unit) {
            Some(c) => {
                self.text.push(c);
                self.keys.push(key);
            }
            None => {
                self.end(out);
                out.push(Event::Key(key));
            }
        }
    }

    fn end(&mut self, out: &mut Vec<Event>) {
        let text = std::mem::take(&mut self.text);
        if self.keys.len() >= BURST {
            self.keys.clear();
            out.push(Event::Paste(text));
        } else {
            out.extend(self.keys.drain(..).map(Event::Key));
        }
    }
}

/// The character a key press would type.
fn typed(k: &KeyEvent, unit: u16) -> Option<char> {
    match k.code {
        // A line feed in a paste comes as ctrl+j or ctrl+enter.
        _ if unit == 0x0a && k.modifiers == KeyModifiers::CONTROL => Some('\n'),
        KeyCode::Enter if k.modifiers.is_empty() => Some('\n'),
        KeyCode::Tab if k.modifiers.is_empty() => Some('\t'),
        KeyCode::Char(c) if (k.modifiers - KeyModifiers::SHIFT).is_empty() || is_altgr(k.modifiers) => Some(c),
        _ => None,
    }
}

fn modifiers(state: u32) -> KeyModifiers {
    let mut m = KeyModifiers::NONE;
    m.set(KeyModifiers::SHIFT, state & SHIFT_PRESSED != 0);
    m.set(KeyModifiers::CONTROL, state & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0);
    m.set(KeyModifiers::ALT, state & (LEFT_ALT_PRESSED | RIGHT_ALT_PRESSED) != 0);
    m
}

/// A key event of the console.
#[derive(Clone, Copy)]
struct Key {
    down: bool,
    vk: u16,
    /// A UTF-16 code unit.
    unit: u16,
    state: u32,
}

impl Key {
    /// The key press this event stands for. `high` keeps the first half of a
    /// character that comes in two events.
    fn event(self, high: &mut Option<u16>) -> Option<KeyEvent> {
        const SHIFT: u16 = 0x10;
        const ALT: u16 = 0x12;
        const CAPS_LOCK: u16 = 0x14;

        // Alt with a letter that the layout does not have comes with every
        // modifier set and no key.
        let mods = if self.vk == 0xff { KeyModifiers::ALT } else { modifiers(self.state) };
        // A character missing from the layout, or typed by its code on the
        // number pad, comes when alt is released.
        if self.vk == ALT && !self.down && self.unit != 0 {
            return self.char(high).map(|c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        if !self.down {
            return None;
        }
        let code = match self.vk {
            SHIFT..=ALT | CAPS_LOCK => return None,
            // Digits of such a code.
            0x60..=0x69 if mods == KeyModifiers::ALT => return None,
            0x08 => KeyCode::Backspace,
            0x09 if mods.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
            0x09 => KeyCode::Tab,
            0x0d => KeyCode::Enter,
            0x1b => KeyCode::Esc,
            0x21 => KeyCode::PageUp,
            0x22 => KeyCode::PageDown,
            0x23 => KeyCode::End,
            0x24 => KeyCode::Home,
            0x25 => KeyCode::Left,
            0x26 => KeyCode::Up,
            0x27 => KeyCode::Right,
            0x28 => KeyCode::Down,
            0x2d => KeyCode::Insert,
            0x2e => KeyCode::Delete,
            0x70..=0x87 => KeyCode::F((self.vk - 0x6f) as u8),
            _ => KeyCode::Char(self.char(high)?),
        };
        Some(KeyEvent::new(code, mods))
    }

    fn char(self, high: &mut Option<u16>) -> Option<char> {
        match self.unit {
            // With ctrl held there is a control code or nothing at all.
            0..0x20 => {
                let mods = modifiers(self.state);
                // Otherwise it is a dead key, or one with nothing on it.
                if !mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) || is_altgr(mods) {
                    return None;
                }
                // SAFETY: looks a key up in the current layout.
                let c = unsafe { MapVirtualKeyW(self.vk.into(), MAPVK_VK_TO_CHAR) };
                char::from_u32(c).filter(|c| !c.is_control()).map(|c| c.to_ascii_lowercase())
            }
            0xd800..0xdc00 => {
                *high = Some(self.unit);
                None
            }
            unit => char::decode_utf16(high.take().into_iter().chain([unit])).last()?.ok(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(vk: u16, unit: u16, state: u32) -> Vec<Key> {
        vec![Key { down: true, vk, unit, state }, Key { down: false, vk, unit, state }]
    }

    /// Text the way the console sends it: characters without a key of their
    /// own as codes typed on the number pad.
    fn keys(s: &str) -> Vec<Key> {
        s.encode_utf16()
            .flat_map(|unit| match unit {
                0x0d => press(0x0d, unit, 0),
                0x09 => press(0x09, unit, 0),
                0x20..0x7f | 0x400..0x500 => press(0, unit, 0),
                _ => {
                    let digits = [press(0x66, 0, LEFT_ALT_PRESSED), press(0x63, 0, LEFT_ALT_PRESSED)].concat();
                    let alt = |down, unit, state| Key { down, vk: 0x12, unit, state };
                    [vec![alt(true, 0, LEFT_ALT_PRESSED)], digits, vec![alt(false, unit, 0)]].concat()
                }
            })
            .collect()
    }

    /// The events of keys that arrive together.
    fn read(keys: Vec<Key>) -> Vec<Event> {
        let (mut burst, mut high, mut out) = (Burst::default(), None, Vec::new());
        for k in keys {
            if let Some(e) = k.event(&mut high) {
                burst.push(e, k.unit, &mut out);
            }
        }
        burst.end(&mut out);
        out
    }

    #[test]
    fn notices_a_paste_that_the_terminal_took() {
        let taken = |keys: &[(u16, bool, u32)]| {
            let mut t = TakenPaste::default();
            keys.iter().filter(|&&(vk, down, state)| t.is_over(Key { down, vk, unit: 0, state })).count()
        };
        let c = LEFT_CTRL_PRESSED;
        assert_eq!(taken(&[(0x11, true, c), (0x56, false, c), (0x11, false, 0)]), 1);
        assert_eq!(taken(&[(0x11, true, c), (0x11, false, 0), (0x56, false, 0)]), 1);
        assert_eq!(taken(&[(0x11, true, c), (0x56, false, c), (0x56, false, c)]), 1);
        // The program got all of it, or it was another key.
        assert_eq!(taken(&[(0x11, true, c), (0x56, true, c), (0x56, true, c), (0x56, false, c), (0x11, false, 0)]), 0);
        assert_eq!(taken(&[(0x56, true, 0), (0x56, false, 0)]), 0);
        assert_eq!(taken(&[(0x11, true, c), (0x43, true, c), (0x43, false, c), (0x56, false, 0)]), 0);
        assert_eq!(taken(&[(0x11, true, c), (0x10, true, c | SHIFT_PRESSED), (0x56, false, c | SHIFT_PRESSED)]), 0);
    }

    fn key(code: KeyCode, m: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, m))
    }

    #[test]
    fn left_button_goes_down_drags_and_comes_up() {
        use windows_sys::Win32::System::Console::MOUSE_WHEELED;
        let mut held = false;
        let mut see = |flags, state| {
            // SAFETY: plain numbers, for which zero is fine.
            let mut m: MOUSE_EVENT_RECORD = unsafe { std::mem::zeroed() };
            (m.dwEventFlags, m.dwButtonState) = (flags, state);
            left_button(&m, &mut held)
        };
        let left = MouseButton::Left;
        assert_eq!(see(MOUSE_MOVED, 0), None);
        assert_eq!(see(0, 2), None);
        assert_eq!(see(0, 1), Some(MouseEventKind::Down(left)));
        assert_eq!(see(MOUSE_WHEELED, 120 << 16), None);
        assert_eq!(see(MOUSE_MOVED, 1), Some(MouseEventKind::Drag(left)));
        assert_eq!(see(0, 0), Some(MouseEventKind::Up(left)));
        assert_eq!(see(DOUBLE_CLICK, 1), Some(MouseEventKind::Down(left)));
        // Let go outside the window.
        assert_eq!(see(MOUSE_MOVED, 0), Some(MouseEventKind::Up(left)));
    }

    #[test]
    fn a_burst_becomes_one_paste() {
        let text = "fn main() {\r\tпривет(\"🦊\"); // «да» — нет…\r}\r";
        assert_eq!(read(keys(text)), [Event::Paste(text.replace('\r', "\n"))]);
        assert_eq!(read(keys("a\rb")), [Event::Paste("a\nb".into())]);
        // A bare line feed is ctrl+j.
        let lf = [keys("a"), press(0x4a, 0x0a, LEFT_CTRL_PRESSED), keys("b")].concat();
        assert_eq!(read(lf), [Event::Paste("a\nb".into())]);
    }

    #[test]
    fn typed_keys_stay_keys() {
        assert_eq!(read(keys("—")), [key(KeyCode::Char('—'), KeyModifiers::NONE)]);
        assert_eq!(read(keys("🦊")), [key(KeyCode::Char('🦊'), KeyModifiers::NONE)]);
        assert_eq!(read(keys("\r")), [key(KeyCode::Enter, KeyModifiers::NONE)]);
        assert_eq!(read(press(0x41, 'A' as u16, SHIFT_PRESSED)), [key(KeyCode::Char('A'), KeyModifiers::SHIFT)]);
        assert_eq!(read(press(0x0d, 0x0a, LEFT_CTRL_PRESSED)), [key(KeyCode::Enter, KeyModifiers::CONTROL)]);
    }

    #[test]
    fn reads_shortcuts() {
        // The same key on a Latin and on a Russian layout.
        assert_eq!(read(press(0x43, 3, LEFT_CTRL_PRESSED)), [key(KeyCode::Char('c'), KeyModifiers::CONTROL)]);
        assert_eq!(read(press(0x56, 'м' as u16, LEFT_ALT_PRESSED)), [key(KeyCode::Char('м'), KeyModifiers::ALT)]);
        assert_eq!(read(press(0xff, 'v' as u16, 0x1a)), [key(KeyCode::Char('v'), KeyModifiers::ALT)]);
        assert_eq!(read(press(0x09, 9, SHIFT_PRESSED)), [key(KeyCode::BackTab, KeyModifiers::SHIFT)]);
        assert_eq!(read(press(0x71, 0, 0)), [key(KeyCode::F(2), KeyModifiers::NONE)]);
        assert_eq!(read(press(0xbf, 0, LEFT_CTRL_PRESSED)).len(), 1);
        // Shift alone, a dead key, AltGr with nothing on it.
        for k in [press(0x10, 0, SHIFT_PRESSED), press(0xde, 0, 0), press(0x51, 0, LEFT_CTRL_PRESSED | RIGHT_ALT_PRESSED)] {
            assert_eq!(read(k), []);
        }
    }

    #[test]
    fn what_follows_a_burst_is_kept() {
        let left = press(0x25, 0, 0);
        let after = key(KeyCode::Left, KeyModifiers::NONE);
        assert_eq!(read([keys("one\rtwo"), left].concat()), [Event::Paste("one\ntwo".into()), after]);
    }

    #[test]
    fn waits_longer_inside_a_burst() {
        let mut burst = Burst::default();
        let mut waits = vec![burst.wait()];
        for k in keys("\rab").into_iter().filter(|k| k.down) {
            burst.push(k.event(&mut None).unwrap(), k.unit, &mut Vec::new());
            waits.push(burst.wait());
        }
        assert_eq!(waits, [INFINITE, AFTER_ENTER, NEXT_KEY, IN_BURST]);
    }
}
