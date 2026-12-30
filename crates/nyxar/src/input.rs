//! The prompt editor: multi-line text with attachments, undo and history.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::attach::{Chips, is_chip};

const UNDO_STEPS: usize = 200;

/// Consecutive edits of one kind undo together.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Type,
    Erase,
    Other,
}

#[derive(Default)]
pub struct Input {
    /// Text as characters, so the cursor never splits one. An attachment is
    /// one character that stands for a chip.
    chars: Vec<char>,
    pub cursor: usize,
    pub chips: Chips,
    history: Vec<String>,
    /// Position while browsing history; None when editing a new prompt.
    hist_pos: Option<usize>,
    draft: String,
    undo: Vec<(Vec<char>, usize)>,
    redo: Vec<(Vec<char>, usize)>,
    last_edit: Option<Edit>,
    /// Where the words being spoken stand: their start and how many
    /// characters they take.
    dictated: Option<(usize, usize)>,
    /// Columns the text was last laid out in.
    width: usize,
}

/// A piece of a row: plain text or an attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    pub text: String,
    pub chip: bool,
}

/// One row on screen, covering `start..end` of the characters.
pub struct Row {
    start: usize,
    end: usize,
    pub segs: Vec<Seg>,
}

impl Input {
    /// Sets the earlier prompts; they may hold chips of this editor.
    pub fn load_history(&mut self, history: Vec<String>) {
        self.history = history;
        self.chips.restart_numbers();
    }

    /// The text, with a chip character for each attachment.
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// Replaces the text; `s` may hold chips.
    pub fn set(&mut self, s: &str) {
        self.remember(Edit::Other);
        self.chars = s.chars().collect();
        self.cursor = self.chars.len();
    }

    pub fn clear(&mut self) {
        self.remember(Edit::Other);
        self.chars.clear();
        self.cursor = 0;
        self.hist_pos = None;
    }

    /// Takes the text out and records it in the history.
    pub fn submit(&mut self) -> String {
        let t = self.text();
        if !t.trim().is_empty() && self.history.last() != Some(&t) {
            self.history.push(t.clone());
        }
        self.clear();
        self.undo.clear();
        self.redo.clear();
        t
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Saves the state before an edit.
    fn remember(&mut self, edit: Edit) {
        self.redo.clear();
        if edit != Edit::Other && self.last_edit == Some(edit) {
            return;
        }
        self.last_edit = Some(edit);
        if self.undo.last().is_some_and(|(c, _)| *c == self.chars) {
            return;
        }
        self.undo.push((self.chars.clone(), self.cursor));
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
    }

    pub fn undo(&mut self) {
        while let Some((chars, cursor)) = self.undo.pop() {
            if chars != self.chars {
                self.redo.push((std::mem::replace(&mut self.chars, chars), self.cursor));
                self.cursor = cursor;
                break;
            }
        }
        self.last_edit = None;
    }

    pub fn redo(&mut self) {
        if let Some((chars, cursor)) = self.redo.pop() {
            self.undo.push((std::mem::replace(&mut self.chars, chars), self.cursor));
            self.cursor = cursor;
        }
        self.last_edit = None;
    }

    pub fn insert(&mut self, c: char) {
        self.remember(Edit::Type);
        if c.is_whitespace() {
            // The next word undoes on its own.
            self.last_edit = None;
        }
        self.put(c);
    }

    fn put(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    /// Inserts text as one edit. Control characters cannot be shown, and a
    /// tab would have no width.
    pub fn insert_str(&mut self, s: &str) {
        self.remember(Edit::Other);
        let clean: Vec<char> =
            s.replace('\t', "    ").chars().filter(|&c| c == '\n' || !(c.is_control() || is_chip(c))).collect();
        let n = clean.len();
        self.chars.splice(self.cursor..self.cursor, clean);
        self.cursor += n;
    }

    /// From now on `hear` puts what is said at the cursor. All of it undoes
    /// as one edit.
    pub fn begin_dictation(&mut self) {
        self.remember(Edit::Other);
        self.dictated = Some((self.cursor, 0));
    }

    /// Puts the words said so far in place of those before.
    pub fn hear(&mut self, said: &str) {
        let Some((start, n)) = self.dictated else { return };
        let (start, end) = (start.min(self.chars.len()), (start + n).min(self.chars.len()));
        let mut words: Vec<char> = said.trim().chars().filter(|&c| c == '\n' || !(c.is_control() || is_chip(c))).collect();
        if !words.is_empty() {
            if start > 0 && !self.chars[start - 1].is_whitespace() {
                words.insert(0, ' ');
            }
            if self.chars.get(end).is_some_and(|c| !c.is_whitespace()) {
                words.push(' ');
            }
        }
        self.cursor = start + words.len();
        self.dictated = Some((start, words.len()));
        self.chars.splice(start..end, words);
    }

    pub fn end_dictation(&mut self) {
        self.dictated = None;
        self.last_edit = None;
    }

    /// Inserts an attachment, set apart from the words around it.
    pub fn insert_chip(&mut self, chip: char) {
        self.remember(Edit::Other);
        if self.cursor > 0 && !self.chars[self.cursor - 1].is_whitespace() {
            self.put(' ');
        }
        self.put(chip);
        if !self.chars.get(self.cursor).is_some_and(|c| c.is_whitespace()) {
            self.put(' ');
        }
    }

    /// The attachment right before the cursor, which may follow its space.
    pub fn chip_before_cursor(&self) -> Option<char> {
        let before = &self.chars[..self.cursor];
        let before = before.strip_suffix(&[' ']).unwrap_or(before);
        before.last().copied().filter(|c| is_chip(*c))
    }

    /// Puts plain text in place of the attachment before the cursor.
    pub fn unfold_chip(&mut self, text: &str) {
        let Some(chip) = self.chip_before_cursor() else { return };
        let Some(at) = self.chars[..self.cursor].iter().rposition(|&c| c == chip) else { return };
        self.remember(Edit::Other);
        self.chars.drain(at..self.cursor);
        self.cursor = at;
        self.insert_str(text);
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.remember(Edit::Erase);
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.remember(Edit::Erase);
            self.chars.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub fn word_left(&mut self) {
        while self.cursor > 0 && self.chars[self.cursor - 1].is_whitespace() {
            self.cursor -= 1;
        }
        while self.cursor > 0 && !self.chars[self.cursor - 1].is_whitespace() {
            self.cursor -= 1;
        }
    }

    pub fn word_right(&mut self) {
        let n = self.chars.len();
        while self.cursor < n && !self.chars[self.cursor].is_whitespace() {
            self.cursor += 1;
        }
        while self.cursor < n && self.chars[self.cursor].is_whitespace() {
            self.cursor += 1;
        }
    }

    pub fn delete_word(&mut self) {
        self.remember(Edit::Other);
        let end = self.cursor;
        self.word_left();
        self.chars.drain(self.cursor..end);
    }

    fn line_start(&self) -> usize {
        self.chars[..self.cursor].iter().rposition(|&c| c == '\n').map_or(0, |p| p + 1)
    }

    fn line_end(&self) -> usize {
        self.chars[self.cursor..].iter().position(|&c| c == '\n').map_or(self.chars.len(), |p| self.cursor + p)
    }

    pub fn home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn end(&mut self) {
        self.cursor = self.line_end();
    }

    pub fn kill_to_start(&mut self) {
        self.remember(Edit::Other);
        let s = self.line_start();
        self.chars.drain(s..self.cursor);
        self.cursor = s;
    }

    pub fn kill_to_end(&mut self) {
        self.remember(Edit::Other);
        let e = self.line_end();
        self.chars.drain(self.cursor..e);
    }

    /// Turns a backslash before the cursor into a new line, for terminals
    /// that cannot tell shift+enter from enter.
    pub fn continue_line(&mut self) -> bool {
        if self.cursor == 0 || self.chars[self.cursor - 1] != '\\' {
            return false;
        }
        self.remember(Edit::Other);
        self.chars[self.cursor - 1] = '\n';
        true
    }

    /// Moves up a row on screen; returns false at the first one.
    pub fn up(&mut self) -> bool {
        self.move_row(-1)
    }

    /// Moves down a row on screen; returns false at the last one.
    pub fn down(&mut self) -> bool {
        self.move_row(1)
    }

    fn move_row(&mut self, by: isize) -> bool {
        let width = if self.width == 0 { 80 } else { self.width };
        let (rows, (row, col)) = self.layout(width);
        let Some(target) = row.checked_add_signed(by).and_then(|r| rows.get(r)) else { return false };
        let (start, end) = (target.start, target.end);
        // The end of a wrapped row belongs to the next one.
        let last = if self.chars.get(end).is_none_or(|&c| c == '\n') { end } else { end - 1 };
        let mut w = 0;
        self.cursor = start;
        while self.cursor < last {
            w += self.char_width(self.chars[self.cursor], width);
            if w > col {
                break;
            }
            self.cursor += 1;
        }
        true
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let pos = match self.hist_pos {
            None => {
                self.draft = self.text();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(p) => p - 1,
        };
        self.hist_pos = Some(pos);
        let t = self.history[pos].clone();
        self.set(&t);
    }

    pub fn history_next(&mut self) {
        let Some(p) = self.hist_pos else { return };
        if p + 1 >= self.history.len() {
            self.hist_pos = None;
            let d = std::mem::take(&mut self.draft);
            self.set(&d);
        } else {
            self.hist_pos = Some(p + 1);
            let t = self.history[p + 1].clone();
            self.set(&t);
        }
    }

    /// The word under the cursor, with its start index.
    pub fn current_word(&self) -> (usize, String) {
        let start = self.chars[..self.cursor].iter().rposition(|c| c.is_whitespace() || is_chip(*c)).map_or(0, |p| p + 1);
        (start, self.chars[start..self.cursor].iter().collect())
    }

    /// Replaces the word under the cursor.
    pub fn replace_current_word(&mut self, with: &str) {
        self.remember(Edit::Other);
        let (start, _) = self.current_word();
        let end = self.chars[self.cursor..].iter().position(|c| c.is_whitespace()).map_or(self.chars.len(), |p| self.cursor + p);
        self.chars.splice(start..end, with.chars());
        self.cursor = start + with.chars().count();
    }

    fn label(&self, c: char, width: usize) -> Option<String> {
        self.chips.get(c).map(|chip| crate::text::ellipsize(&chip.label, width))
    }

    fn char_width(&self, c: char, width: usize) -> usize {
        match self.label(c, width) {
            Some(l) => l.width(),
            None => c.width().unwrap_or(0),
        }
    }

    /// Lays the text out like [`Self::layout`] and keeps the width for moving
    /// up and down.
    pub fn view(&mut self, width: usize) -> (Vec<Row>, (usize, usize)) {
        self.width = width;
        self.layout(width)
    }

    /// Rows for a box `width` columns wide, wrapped at words, and the
    /// cursor's (row, column) in them.
    fn layout(&self, width: usize) -> (Vec<Row>, (usize, usize)) {
        let width = width.max(8);
        let mut bounds = Vec::new();
        let (mut start, mut col, mut last_break) = (0, 0, 0);
        for (i, &c) in self.chars.iter().enumerate() {
            if c == '\n' {
                bounds.push((start, i));
                (start, col, last_break) = (i + 1, 0, i + 1);
                continue;
            }
            let w = self.char_width(c, width);
            // Spaces may hang over the edge; they are not worth a row.
            if col + w > width && c != ' ' && i > start {
                let cut = if last_break > start { last_break } else { i };
                bounds.push((start, cut));
                start = cut;
                last_break = cut;
                col = self.chars[cut..i].iter().map(|&c| self.char_width(c, width)).sum();
            }
            col += w;
            if c == ' ' || is_chip(c) {
                last_break = i + 1;
            }
        }
        bounds.push((start, self.chars.len()));
        if self.cursor == self.chars.len() && col >= width {
            bounds.push((self.chars.len(), self.chars.len()));
        }

        let row = bounds.iter().rposition(|&(s, _)| s <= self.cursor).unwrap_or(0);
        let col: usize = self.chars[bounds[row].0..self.cursor].iter().map(|&c| self.char_width(c, width)).sum();
        let rows = bounds
            .into_iter()
            .map(|(start, end)| {
                let mut segs: Vec<Seg> = Vec::new();
                for &c in &self.chars[start..end] {
                    match (self.label(c, width), segs.last_mut()) {
                        (Some(text), _) => segs.push(Seg { text, chip: true }),
                        (None, Some(s)) if !s.chip => s.text.push(c),
                        (None, _) => segs.push(Seg { text: c.into(), chip: false }),
                    }
                }
                Row { start, end, segs }
            })
            .collect();
        (rows, (row, col.min(width)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(i: &Input, width: usize) -> Vec<String> {
        i.layout(width).0.iter().map(|r| r.segs.iter().map(|s| s.text.as_str()).collect()).collect()
    }

    #[test]
    fn edits_and_moves() {
        let mut i = Input::default();
        i.insert_str("hello world");
        i.word_left();
        i.insert_str("big ");
        assert_eq!(i.text(), "hello big world");
        i.delete_word();
        assert_eq!(i.text(), "hello world");
    }

    #[test]
    fn browses_history() {
        let mut i = Input::default();
        i.load_history(vec!["a".into(), "b".into()]);
        i.insert_str("draft");
        i.history_prev();
        assert_eq!(i.text(), "b");
        i.history_prev();
        assert_eq!(i.text(), "a");
        i.history_next();
        i.history_next();
        assert_eq!(i.text(), "draft");
    }

    #[test]
    fn lays_out_lines() {
        let mut i = Input::default();
        i.insert_str("ab\ncd");
        assert_eq!(lines(&i, 10), ["ab", "cd"]);
        assert_eq!(i.layout(10).1, (1, 2));
    }

    #[test]
    fn wraps_at_words_and_moves_by_rows() {
        let mut i = Input::default();
        i.insert_str("one two three four");
        // The text fills the last row, so the cursor waits on a fresh one.
        assert_eq!(lines(&i, 10), ["one two ", "three four", ""]);
        assert_eq!(i.view(10).1, (2, 0));
        i.left();
        assert_eq!(lines(&i, 10), ["one two ", "three four"]);
        assert!(i.up());
        assert_eq!(i.layout(10).1, (0, 7));
        assert!(!i.up());
        assert!(i.down());
        assert!(!i.down());
        // A word longer than the box is cut.
        i.set("abcdefghijklmno");
        assert_eq!(lines(&i, 10), ["abcdefghij", "klmno"]);
    }

    #[test]
    fn an_attachment_is_one_character() {
        let mut i = Input::default();
        i.insert_str("see");
        let c = i.chips.add_text("1\n2\n3".into()).unwrap();
        i.insert_chip(c);
        assert_eq!(i.chip_before_cursor(), Some(c));
        assert_eq!(i.chips.expand(&i.text()), "see 1\n2\n3 ");
        let (rows, _) = i.layout(60);
        assert!(rows[0].segs[1].chip);
        i.backspace();
        i.backspace();
        assert_eq!(i.text(), "see ");
        i.undo();
        assert_eq!(i.text(), format!("see {c} "));
        i.unfold_chip("1\n2\n3");
        assert_eq!(i.text(), "see 1\n2\n3");
    }

    #[test]
    fn undo_and_redo() {
        let mut i = Input::default();
        for c in "one two".chars() {
            i.insert(c);
        }
        i.undo();
        assert_eq!(i.text(), "one ");
        i.redo();
        assert_eq!(i.text(), "one two");
        i.clear();
        i.undo();
        assert_eq!(i.text(), "one two");
        assert_eq!(i.cursor, 7);
    }

    #[test]
    fn pasted_text_is_cleaned() {
        let mut i = Input::default();
        i.insert_str("a\tb\u{1b}\u{10e000}\nc");
        assert_eq!(i.text(), "a    b\nc");
        i.insert_str("\\");
        assert!(i.continue_line());
        assert_eq!(i.text(), "a    b\nc\n");
        assert!(!i.continue_line());
    }
}
