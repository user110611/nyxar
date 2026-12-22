//! Selecting text of the transcript with the mouse.

use std::time::{Duration, Instant};

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use unicode_width::UnicodeWidthStr;

use crate::text::{Join, text_start};
use crate::ui::Cache;

/// Clicks this close in time count as a double or triple click.
const DOUBLE: Duration = Duration::from_millis(400);
/// How long the note about the copied text stays.
const NOTE: Duration = Duration::from_millis(1500);

/// A place in the transcript. It stays put while lines are added below.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    entry: usize,
    line: usize,
    col: usize,
}

#[derive(Default)]
pub struct Selection {
    /// Where the transcript was drawn, and which of its lines came first.
    area: Rect,
    top: usize,
    total: usize,
    /// What the lines were laid out for.
    layout: (usize, bool),
    /// The character, word or paragraph the button went down on.
    from: (Pos, Pos),
    /// The one under the pointer now.
    to: (Pos, Pos),
    shown: bool,
    held: bool,
    clicks: u8,
    pressed: Option<(Instant, u16, u16)>,
    pointer: (u16, u16),
    /// The transcript was at its end when the button went down.
    follow: bool,
    copied: Option<Instant>,
}

impl Selection {
    /// Called once per frame, before drawing, with the layout about to be
    /// shown. Returns by how many lines to scroll to hold the text still.
    pub fn grown(&mut self, total: usize, width: usize, expand: bool) -> usize {
        if self.layout != (width, expand) || total < self.total {
            self.layout = (width, expand);
            self.clear();
        }
        let by = total - self.total.min(total);
        self.total = total;
        if self.held { by } else { 0 }
    }

    pub fn placed(&mut self, area: Rect, top: usize, cache: &Cache) {
        self.area = area;
        self.top = top;
        // The text may have moved under a pointer that did not.
        if self.held {
            self.aim(cache);
        }
    }

    pub fn press(&mut self, x: u16, y: u16, at_end: bool, cache: &Cache) {
        let again = self.pressed.is_some_and(|(t, px, py)| (px, py) == (x, y) && t.elapsed() < DOUBLE);
        self.clear();
        if !self.area.contains((x, y).into()) {
            return;
        }
        self.clicks = if again { self.clicks % 3 + 1 } else { 1 };
        self.pressed = Some((Instant::now(), x, y));
        self.pointer = (x, y);
        self.held = true;
        self.follow = at_end;
        self.from = self.unit(cache);
        self.to = self.from;
        self.shown = self.clicks > 1;
    }

    pub fn drag(&mut self, x: u16, y: u16, cache: &Cache) {
        if self.held {
            self.pointer = (x, y);
            self.shown |= self.pressed.is_none_or(|(_, px, py)| (px, py) != (x, y));
            self.aim(cache);
        }
    }

    /// Ends the drag. Returns whether to go back to the end of the transcript.
    pub fn release(&mut self) -> bool {
        std::mem::take(&mut self.held) && self.follow
    }

    /// Where to scroll while the pointer is held at an edge: 1 is up.
    pub fn pull(&mut self) -> isize {
        let y = self.pointer.1;
        let moved = self.pressed.is_some_and(|(_, _, py)| py != y);
        let by = match () {
            _ if !self.held || !moved => 0,
            _ if y <= self.area.y => 1,
            _ if y >= self.area.bottom() => -1,
            _ => 0,
        };
        self.follow &= by == 0;
        by
    }

    /// The user scrolled, so the place is theirs to keep.
    pub fn scrolled(&mut self) {
        self.follow = false;
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn clear(&mut self) {
        self.shown = false;
        self.held = false;
    }

    pub fn note_copied(&mut self) {
        self.copied = Some(Instant::now());
    }

    pub fn has_note(&self) -> bool {
        self.copied.is_some()
    }

    /// Takes the note away in time. Returns whether it just went.
    pub fn expire(&mut self) -> bool {
        self.copied.take_if(|t| t.elapsed() > NOTE).is_some()
    }

    fn aim(&mut self, cache: &Cache) {
        self.to = self.unit(cache);
    }

    fn range(&self) -> (Pos, Pos) {
        (self.from.0.min(self.to.0), self.from.1.max(self.to.1))
    }

    /// What one step of the selection covers at the pointer.
    fn unit(&self, cache: &Cache) -> (Pos, Pos) {
        let (x, y) = self.pointer;
        let row = y.clamp(self.area.y, self.area.bottom().saturating_sub(1).max(self.area.y)) - self.area.y;
        let (entry, line) = cache.locate(self.top + row as usize);
        let col = match () {
            _ if y < self.area.y => 0,
            _ if y >= self.area.bottom() => usize::MAX - 1,
            _ => x.saturating_sub(self.area.x) as usize,
        };
        let pos = |line, col| Pos { entry, line, col };
        let lines = cache.entry(entry);
        let Some(l) = lines.get(line) else { return (pos(line, col), pos(line, col)) };
        match self.clicks {
            2 => {
                let (a, b) = word(l, col);
                (pos(line, a), pos(line, b))
            }
            3 => {
                let joined = |i: usize| lines.get(i).is_some_and(|l| matches!(text_start(l).1, Join::Space | Join::Word));
                let (mut a, mut b) = (line, line);
                while a > 0 && joined(a) {
                    a -= 1;
                }
                while joined(b + 1) {
                    b += 1;
                }
                (pos(a, 0), pos(b, usize::MAX))
            }
            _ => (pos(line, col), pos(line, col + 1)),
        }
    }

    /// The columns to highlight in a line, counted from the top.
    pub fn columns(&self, n: usize, cache: &Cache) -> Option<(usize, usize)> {
        if !self.shown {
            return None;
        }
        let (entry, line) = cache.locate(n);
        let l = cache.entry(entry).get(line)?;
        let (a, b) = self.part(entry, line, l)?;
        let mut hit = cells(l).filter(|(c, w, _)| c + w > a && *c < b);
        let first = hit.next()?;
        let last = hit.last().unwrap_or(first);
        Some((first.0, last.0 + last.1))
    }

    /// The selected columns of a line, without the marks to its left.
    fn part(&self, entry: usize, line: usize, l: &Line) -> Option<(usize, usize)> {
        let (from, to) = self.range();
        let here = (entry, line);
        if here < (from.entry, from.line) || here > (to.entry, to.line) {
            return None;
        }
        let a = if here == (from.entry, from.line) { from.col } else { 0 };
        let b = if here == (to.entry, to.line) { to.col } else { usize::MAX };
        Some((a.max(text_start(l).0), b))
    }

    /// The selected text, with lines that were wrapped to fit put together.
    pub fn text(&self, cache: &Cache) -> String {
        let mut out = String::new();
        if !self.shown {
            return out;
        }
        let (from, to) = self.range();
        for entry in from.entry..=to.entry {
            for (line, l) in cache.entry(entry).iter().enumerate() {
                let Some((a, b)) = self.part(entry, line, l) else { continue };
                let join = text_start(l).1;
                if join == Join::Label {
                    continue;
                }
                if (entry, line) != (from.entry, from.line) {
                    match join {
                        Join::New => {
                            out.truncate(out.trim_end_matches(' ').len());
                            out.push('\n');
                        }
                        Join::Space => out.push(' '),
                        Join::Word | Join::Label => {}
                    }
                }
                out.extend(cells(l).filter(|(c, w, _)| c + w > a && *c < b).map(|(_, _, s)| s));
            }
        }
        out.trim_end().trim_start_matches('\n').to_string()
    }
}

/// The characters of a line as drawn: column, width, text.
fn cells<'a>(l: &'a Line<'_>) -> impl Iterator<Item = (usize, usize, &'a str)> {
    let mut col = 0;
    l.styled_graphemes(Style::default()).map(move |g| {
        let w = g.symbol.width();
        col += w;
        (col - w, w, g.symbol)
    })
}

/// The columns of the word at `col`, or of the run of spaces or signs there.
fn word(l: &Line, col: usize) -> (usize, usize) {
    let kind = |s: &str| match s.chars().next() {
        Some(c) if c.is_alphanumeric() || c == '_' => 0,
        Some(c) if c.is_whitespace() => 1,
        _ => 2,
    };
    let start = text_start(l).0;
    let mut run: Option<(usize, usize, usize)> = None;
    for (c, w, s) in cells(l).filter(|(c, ..)| *c >= start) {
        let k = kind(s);
        match &mut run {
            Some((_, b, prev)) if *prev == k => *b = c + w,
            Some((a, b, _)) if (*a..*b).contains(&col) => break,
            _ => run = Some((c, c + w, k)),
        }
    }
    run.filter(|(a, b, _)| (*a..*b).contains(&col)).map_or((col, col), |(a, b, _)| (a, b))
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Modifier;

    use crate::app::{App, Entry};

    struct Screen {
        app: App,
        term: Terminal<TestBackend>,
    }

    impl Screen {
        fn new(entries: Vec<Entry>, w: u16, h: u16) -> Self {
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let store = nyxar_store::Store::open_in_memory().unwrap();
            let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
            let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
            app.theme.plain = true;
            app.entries = entries;
            let mut s = Self { app, term: Terminal::new(TestBackend::new(w, h)).unwrap() };
            s.draw();
            s
        }

        fn draw(&mut self) {
            self.term.draw(|f| crate::ui::draw(f, &mut self.app)).unwrap();
        }

        /// Where `what` stands on screen.
        fn find(&self, what: &str) -> (u16, u16) {
            let b = self.term.backend().buffer();
            for y in 0..b.area.height {
                let cells: Vec<&str> = (0..b.area.width).map(|x| b[(x, y)].symbol()).collect();
                if let Some(x) = (0..cells.len()).find(|x| cells[*x..].concat().starts_with(what)) {
                    return (x as u16, y);
                }
            }
            panic!("no {what} on screen");
        }

        fn lit(&self) -> String {
            let b = self.term.backend().buffer();
            b.content.iter().filter(|c| c.modifier.contains(Modifier::REVERSED)).map(|c| c.symbol()).collect()
        }

        fn click(&mut self, (x, y): (u16, u16)) -> String {
            self.app.sel.press(x, y, self.app.scroll == 0, &self.app.cache);
            self.app.sel.drag(x, y, &self.app.cache);
            self.app.sel.release();
            self.app.sel.text(&self.app.cache)
        }

        fn drag(&mut self, from: (u16, u16), to: (u16, u16)) -> String {
            self.app.sel.press(from.0, from.1, self.app.scroll == 0, &self.app.cache);
            self.app.sel.drag(to.0, to.1, &self.app.cache);
            self.draw();
            self.app.sel.text(&self.app.cache)
        }
    }

    fn says(s: &str) -> Entry {
        Entry::Assistant(s.into())
    }

    #[tokio::test]
    async fn copies_what_was_written_not_how_it_was_drawn() {
        let long = "one two three four five six seven eight nine ten eleven twelve";
        let url = format!("https://example.com/{}", "x".repeat(60));
        let text = format!("{long}\n\n- {long}\n\n```rust\nfn main() {{\n    run();\n}}\n```\n{url}\nend");
        let mut s = Screen::new(vec![says(&text)], 40, 40);
        let want = format!("{long}\n\n• {long}\n\nfn main() {{\n    run();\n}}\n{url}\nend");
        let (from, to) = (s.find("one"), s.find("end"));
        assert_eq!(s.drag((0, from.1), (39, to.1)), want);
        // The other way round it is the same.
        assert_eq!(s.drag((39, to.1), (0, from.1)), want);
        let at = s.find("run");
        assert_eq!(s.drag(at, (at.0 + 2, at.1)), "run");
        assert_eq!(s.lit(), "run");
        assert_eq!(s.drag((0, at.1), (39, at.1)), "    run();");
        assert_eq!(s.lit(), "    run();");
    }

    #[tokio::test]
    async fn leaves_out_marks_and_line_numbers() {
        let d = nyxar_core::diff::diff("a\nb\nc\n", "a\n\tB\nc\n", 1);
        let tool = Entry::Tool { id: "1".into(), name: "edit_file".into(), summary: "x.rs".into(), done: Some((true, "Updated".into())), diff: Some(d) };
        let mut s = Screen::new(vec![Entry::User { text: "привет, 世界!".into(), full: None }, tool], 60, 30);
        let (hi, end) = (s.find("› "), s.find("B"));
        let all = s.drag(hi, (59, end.1 + 1));
        assert_eq!(all, format!("привет, 世界!\n\n{}(x.rs)\nUpdated\na\nb\n    B\nc", crate::app::display_name("edit_file")));
        // Half of a wide character takes all of it.
        let (x, y) = s.find("世");
        assert_eq!(s.drag((x + 1, y), (x + 2, y)), "世界");
    }

    #[tokio::test]
    async fn clicks_take_a_word_then_a_paragraph() {
        let text = "a quick brown fox_1 jumps, over the lazy dog and goes on for long\nnext";
        let mut s = Screen::new(vec![says(text)], 40, 30);
        let at = s.find("x_1");
        assert_eq!(s.click(at), "");
        assert_eq!(s.click(at), "fox_1");
        assert_eq!(s.click(at), text.lines().next().unwrap());
        assert_eq!(s.click(at), "");
        // Outside of the text there is no word.
        let blank = (38, s.find("next").1);
        s.click(blank);
        assert_eq!(s.click(blank), "");
        // A click elsewhere takes the selection away.
        s.click(at);
        s.click(at);
        s.click((3, 29));
        assert!(!s.app.sel.is_shown());
    }

    #[tokio::test]
    async fn stays_on_the_text_while_more_arrives() {
        let lines: String = (0..60).map(|i| format!("line{i:02}\n\n")).collect();
        let mut s = Screen::new(vec![says(&lines)], 80, 24);
        let at = s.find("line55");
        assert_eq!(s.drag(at, (at.0 + 5, at.1)), "line55");
        s.app.entries.push(says("more\n\nand more"));
        s.draw();
        assert_eq!(s.find("line55"), at);
        assert!(s.lit().starts_with("line55 ↓"), "{}", s.lit());
        // Held at the top, it goes on up.
        s.app.sel.drag(0, 0, &s.app.cache);
        for _ in 0..10 {
            let by = s.app.sel.pull();
            assert_eq!(by, 1);
            s.app.scroll += 2;
            s.draw();
        }
        let text = s.app.sel.text(&s.app.cache);
        let got: Vec<&str> = text.split("\n\n").collect();
        // Going up, it ends with the letter it began on.
        let want: Vec<String> = (56 - got.len()..55).map(|i| format!("line{i:02}")).chain(["l".into()]).collect();
        assert_eq!(got, want);
        assert!(got.len() > 10, "{text}");
        assert!(!s.app.sel.release());
        // New lines after that leave the selection alone.
        s.app.entries.push(says("last"));
        s.draw();
        assert_eq!(s.app.sel.text(&s.app.cache), text);
        // Folding moves everything about.
        s.app.expand = true;
        s.draw();
        assert!(!s.app.sel.is_shown());
    }

    #[tokio::test]
    async fn goes_back_to_the_end_after_a_quick_drag() {
        let mut s = Screen::new(vec![says(&"text\n".repeat(60))], 80, 24);
        s.drag((3, 5), (5, 5));
        s.app.entries.push(says("more"));
        s.draw();
        assert!(s.app.scroll > 0);
        assert!(s.app.sel.release());
    }
}
