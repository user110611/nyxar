//! The small window above the prompt with what a command said. In the
//! transcript it would be gone at once while nyxar writes.

use ratatui::layout::Rect;

use crate::app::{App, Entry, Overlay};
use crate::i18n::tr;
use crate::ui::Cache;

pub struct Card {
    /// The command as it was typed.
    pub title: String,
    pub entries: Vec<Entry>,
    pub cache: Cache,
    /// First visible row. Drawing takes it back to the last page.
    pub scroll: usize,
    /// Not all of it fits.
    pub cut: bool,
    pub area: Rect,
}

fn is_pending(e: &Entry) -> bool {
    matches!(e, Entry::Shell { output: None, .. })
}

impl Card {
    pub fn new(title: String, entries: Vec<Entry>) -> Self {
        Self { title, entries, cache: Cache::default(), scroll: 0, cut: false, area: Rect::default() }
    }

    pub fn is_busy(&self) -> bool {
        self.entries.iter().any(is_pending)
    }
}

/// How things stood before a command ran.
pub struct Before {
    entries: usize,
    queue: usize,
    running: bool,
}

impl App {
    /// Runs a command from the prompt; `args` may hold attachments.
    pub async fn typed_command(&mut self, name: &str, args: &str) {
        let title = self.input.chips.labels(format!("/{name} {args}").trim_end());
        let before = self.before_command();
        self.command(name, args).await;
        let silent = match name {
            "new" | "reset" => Some(Entry::Success(tr("New session.", "Новая сессия.").into())),
            "update" => Some(Entry::Notice(tr("Looking for a new version…", "Ищу новую версию…").into())),
            // What these do can be seen.
            "btw" | "yux" | "clear" | "cls" | "paste" | "quit" | "exit" | "q" => None,
            _ => Some(Entry::Success(tr("Done.", "Готово.").into())),
        };
        self.show_card(title, before, silent);
    }

    pub fn typed_shell(&mut self, command: &str) {
        let before = self.before_command();
        self.run_shell(command.to_string());
        self.show_card(format!("! {command}"), before, None);
    }

    fn before_command(&mut self) -> Before {
        self.close_card();
        Before { entries: self.entries.len(), queue: self.queue.len(), running: self.is_running() }
    }

    /// Takes what a command wrote out of the transcript and into its window.
    fn show_card(&mut self, title: String, before: Before, silent: Option<Entry>) {
        // A turn it started belongs into the transcript.
        if self.is_running() && !before.running {
            return;
        }
        let mut entries = if self.entries.len() > before.entries { self.entries.split_off(before.entries) } else { Vec::new() };
        if entries.is_empty() {
            if self.queue.len() > before.queue {
                entries.push(Entry::Notice(tr("Queued: it starts when the current work is done.", "В очереди: начнётся, когда закончится текущая работа.").into()));
            } else if matches!(self.overlay, Overlay::None) && !self.restart {
                entries.extend(silent);
            }
        }
        if !entries.is_empty() {
            self.card = Some(Card::new(title, entries));
        }
    }

    /// Closes the window. Output stays in the transcript, for later.
    pub fn close_card(&mut self) {
        let entries = self.card.take().map(|c| c.entries).unwrap_or_default();
        for e in entries.into_iter().filter(|e| matches!(e, Entry::Shell { .. } | Entry::Aside { .. })) {
            self.push_between(e);
        }
    }

    /// Adds to the transcript without cutting an answer that is being written.
    fn push_between(&mut self, e: Entry) {
        let writing = self.text_open && matches!(self.entries.last(), Some(Entry::Assistant(_)));
        self.entries.insert(self.entries.len() - writing as usize, e);
    }

    /// Something a command brought up later on.
    pub fn tell(&mut self, e: Entry) {
        match &mut self.card {
            Some(c) => c.entries.push(e),
            None => self.push_between(e),
        }
    }

    /// Whether a command in a window still runs.
    pub fn card_is_busy(&self) -> bool {
        self.card.iter().chain(self.side.card()).any(Card::is_busy)
    }

    /// Whether any command still runs, in a window or in the transcript.
    pub fn shell_is_busy(&self) -> bool {
        self.card_is_busy() || self.entries.iter().any(is_pending)
    }

    /// Hands a command its output.
    pub fn shell_done(&mut self, command: &str, ok: bool, text: &str) {
        let (side_card, side_entries) = self.side.shells();
        for card in [self.card.as_mut(), side_card].into_iter().flatten() {
            if finish(&mut card.entries, command, ok, text) {
                // The end of a long output says how it went.
                card.scroll = usize::MAX;
                return;
            }
        }
        let _ = finish(&mut self.entries, command, ok, text) || finish(side_entries, command, ok, text);
    }
}

fn finish(entries: &mut [Entry], command: &str, ok: bool, text: &str) -> bool {
    let open = entries.iter_mut().find_map(|e| match e {
        Entry::Shell { command: c, output: o @ None } if c == command => Some(o),
        _ => None,
    });
    let Some(o) = open else { return false };
    *o = Some((ok, text.to_string()));
    true
}

#[cfg(test)]
mod tests {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    fn stage() -> App {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        app.theme.plain = true;
        app
    }

    async fn key(app: &mut App, code: KeyCode) {
        app.on_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE))).await;
    }

    async fn enter(app: &mut App, text: &str) {
        app.input.set(text);
        app.submit().await;
    }

    fn draw(app: &mut App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| crate::ui::draw(f, app)).unwrap();
        let b = term.backend().buffer();
        (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect::<String>() + "\n").collect()
    }

    /// An answer that is being written, which would carry a notice away.
    fn write(app: &mut App) {
        app.running = Some(tokio::spawn(std::future::pending::<()>()));
        app.on_agent(nyxar_core::AgentEvent::Text("first **half".into()));
    }

    #[tokio::test]
    async fn an_answer_to_a_command_stays_in_sight_while_nyxar_writes() {
        let mut app = stage();
        write(&mut app);
        enter(&mut app, "/effort low").await;
        for _ in 0..50 {
            app.on_agent(nyxar_core::AgentEvent::Text("\n\nmore".into()));
        }
        let screen = draw(&mut app, 90, 30);
        assert!(screen.contains("※ /effort low") && screen.contains("Effort: low"), "{screen}");
        // The answer being written stays in one piece.
        assert!(matches!(app.entries.last(), Some(Entry::Assistant(s)) if s.starts_with("first **half\n")));
        assert_eq!(app.entries.len(), 2);
        // Every command says something, and a new one takes the place of the last.
        for (typed, says) in [("/title A name", "Done."), ("/nonsense", "/nonsense"), ("/commit", "Queued"), ("/export", "Nothing to export")] {
            enter(&mut app, typed).await;
            let screen = draw(&mut app, 90, 30);
            assert!(screen.contains(says) && !screen.contains("Effort"), "{typed}: {screen}");
        }
        assert_eq!(app.queue.len(), 1);
        // Esc closes the window first; the work goes on.
        app.input.clear();
        key(&mut app, KeyCode::Esc).await;
        assert!(app.card.is_none() && app.is_running());
        key(&mut app, KeyCode::Esc).await;
        assert!(!app.is_running());
    }

    #[tokio::test]
    async fn output_scrolls_and_moves_to_the_transcript_when_closed() {
        let mut app = stage();
        write(&mut app);
        enter(&mut app, "!make").await;
        assert!(app.card_is_busy() && draw(&mut app, 90, 30).contains("! make"));
        let out: String = (0..60).map(|i| format!("row{i:02}\n")).collect();
        app.shell_done("make", true, &out);
        let screen = draw(&mut app, 90, 30);
        println!("{screen}");
        assert!(screen.contains("✓ ! make") && screen.contains("row59") && !screen.contains("row00"), "{screen}");
        for _ in 0..12 {
            key(&mut app, KeyCode::PageUp).await;
        }
        assert!(draw(&mut app, 90, 30).contains("row00"));
        key(&mut app, KeyCode::Esc).await;
        // In front of the answer, which goes on.
        assert!(matches!(&app.entries[..], [Entry::Banner, Entry::Shell { output: Some(_), .. }, Entry::Assistant(_)]));

        // One closed too early still gets its output.
        enter(&mut app, "!slow").await;
        key(&mut app, KeyCode::Esc).await;
        assert!(app.shell_is_busy());
        app.shell_done("slow", false, "");
        assert!(!app.shell_is_busy());
        for (w, h) in [(1, 1), (12, 5), (30, 8), (80, 24)] {
            enter(&mut app, "/cost").await;
            draw(&mut app, w, h);
        }
    }

    #[tokio::test]
    async fn a_command_from_the_side_chat_answers_there() {
        let mut app = stage();
        enter(&mut app, "/btw").await;
        app.input.clear();
        for c in "/effort max".chars() {
            key(&mut app, KeyCode::Char(c)).await;
        }
        key(&mut app, KeyCode::Enter).await;
        assert_eq!(app.status.effort, "max");
        assert!(app.card.is_none() && app.side.card().is_some());
        let screen = draw(&mut app, 120, 30);
        assert!(screen.lines().any(|l| l.contains("│") && l.contains("Effort: max")), "{screen}");
        for c in "!ls".chars() {
            key(&mut app, KeyCode::Char(c)).await;
        }
        key(&mut app, KeyCode::Enter).await;
        app.shell_done("ls", true, "file.txt");
        assert!(draw(&mut app, 120, 30).contains("file.txt"));
    }
}
