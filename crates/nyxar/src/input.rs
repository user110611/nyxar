//! The prompt editor: multi-line text, cursor movement and history.

use unicode_width::UnicodeWidthChar;

#[derive(Default)]
pub struct Input {
    /// Text as characters, so the cursor never splits one.
    chars: Vec<char>,
    pub cursor: usize,
    history: Vec<String>,
    /// Position while browsing history; None when editing a new prompt.
    hist_pos: Option<usize>,
    draft: String,
}

impl Input {
    pub fn with_history(history: Vec<String>) -> Self {
        Self { history, ..Default::default() }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn set(&mut self, s: &str) {
        self.chars = s.chars().collect();
        self.cursor = self.chars.len();
    }

    pub fn clear(&mut self) {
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
        t
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    pub fn insert(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    pub fn insert_str(&mut self, s: &str) {
        for c in s.chars() {
            if c != '\r' {
                self.insert(c);
            }
        }
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.chars.len() {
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
        let s = self.line_start();
        self.chars.drain(s..self.cursor);
        self.cursor = s;
    }

    pub fn kill_to_end(&mut self) {
        let e = self.line_end();
        self.chars.drain(self.cursor..e);
    }

    /// Moves up a line; returns false at the first line.
    pub fn up(&mut self) -> bool {
        let start = self.line_start();
        if start == 0 {
            return false;
        }
        let col = self.cursor - start;
        let prev_start = self.chars[..start - 1].iter().rposition(|&c| c == '\n').map_or(0, |p| p + 1);
        self.cursor = (prev_start + col).min(start - 1);
        true
    }

    /// Moves down a line; returns false at the last line.
    pub fn down(&mut self) -> bool {
        let end = self.line_end();
        if end >= self.chars.len() {
            return false;
        }
        let col = self.cursor - self.line_start();
        let next_start = end + 1;
        let next_end = self.chars[next_start..].iter().position(|&c| c == '\n').map_or(self.chars.len(), |p| next_start + p);
        self.cursor = (next_start + col).min(next_end);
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
        let start = self.chars[..self.cursor].iter().rposition(|c| c.is_whitespace()).map_or(0, |p| p + 1);
        (start, self.chars[start..self.cursor].iter().collect())
    }

    /// Replaces the word under the cursor.
    pub fn replace_current_word(&mut self, with: &str) {
        let (start, _) = self.current_word();
        let end = self.chars[self.cursor..].iter().position(|c| c.is_whitespace()).map_or(self.chars.len(), |p| self.cursor + p);
        self.chars.splice(start..end, with.chars());
        self.cursor = start + with.chars().count();
    }

    /// Lines laid out for a box `width` columns wide, and the cursor's
    /// (row, column) in that layout.
    pub fn layout(&self, width: usize) -> (Vec<String>, (usize, usize)) {
        let width = width.max(4);
        let mut lines = vec![String::new()];
        let mut col = 0;
        let mut cur = (0, 0);
        for (i, &c) in self.chars.iter().enumerate() {
            if i == self.cursor {
                cur = (lines.len() - 1, col);
            }
            if c == '\n' {
                lines.push(String::new());
                col = 0;
                continue;
            }
            let w = c.width().unwrap_or(0);
            if col + w > width {
                lines.push(String::new());
                col = 0;
            }
            lines.last_mut().unwrap().push(c);
            col += w;
        }
        if self.cursor == self.chars.len() {
            if col >= width {
                lines.push(String::new());
                col = 0;
            }
            cur = (lines.len() - 1, col);
        }
        (lines, cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut i = Input::with_history(vec!["a".into(), "b".into()]);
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
        let (lines, cur) = i.layout(10);
        assert_eq!(lines, vec!["ab", "cd"]);
        assert_eq!(cur, (1, 2));
    }
}
