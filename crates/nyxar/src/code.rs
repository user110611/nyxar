//! Colors for code: keywords, strings, numbers and comments, in one pass and
//! without a grammar per language.

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::theme::Theme;

const KEYWORDS: &[&str] = &[
    "abstract", "and", "as", "assert", "async", "await", "auto", "bool", "break", "case", "catch", "char", "class", "const", "continue",
    "crate", "def", "default", "defer", "del", "do", "done", "double", "dyn", "echo", "elif", "else", "enum", "esac", "except", "export",
    "extends", "extern", "false", "False", "fi", "finally", "float", "fn", "for", "foreach", "from", "func", "function", "global", "go",
    "if", "impl", "implements", "import", "in", "instanceof", "int", "interface", "is", "lambda", "let", "local", "long", "loop", "match",
    "mod", "move", "mut", "namespace", "new", "nil", "None", "not", "null", "or", "package", "pass", "private", "protected", "pub",
    "public", "raise", "ref", "return", "self", "Self", "static", "string", "struct", "super", "switch", "then", "this", "throw", "trait",
    "true", "True", "try", "type", "typeof", "undefined", "union", "unsafe", "use", "using", "var", "void", "where", "while", "with",
    "yield", "SELECT", "FROM", "WHERE", "INSERT", "INTO", "UPDATE", "DELETE", "CREATE", "TABLE", "JOIN", "ON", "AND", "OR", "NOT", "NULL",
    "ORDER", "GROUP", "BY", "LIMIT", "VALUES", "SET",
];

pub struct Highlighter {
    line_comments: &'static [&'static str],
    /// Inside `/* … */`.
    in_block: bool,
    blocks: bool,
    off: bool,
}

impl Highlighter {
    pub fn new(lang: &str) -> Self {
        let lang = lang.split([' ', ',', '{']).next().unwrap_or_default().to_lowercase();
        let line_comments: &[&str] = match lang.as_str() {
            "py" | "python" | "sh" | "bash" | "shell" | "zsh" | "fish" | "powershell" | "ps1" | "pwsh" | "yaml" | "yml" | "toml" | "rb" | "ruby"
            | "perl" | "r" | "make" | "makefile" | "dockerfile" | "nix" | "elixir" => &["#"],
            "sql" | "lua" | "haskell" | "hs" | "elm" => &["--"],
            "ini" | "lisp" | "clojure" | "asm" => &[";"],
            "php" => &["//", "#"],
            "html" | "xml" | "css" | "json" | "svg" => &[],
            _ => &["//"],
        };
        let off = matches!(lang.as_str(), "" | "text" | "txt" | "plain" | "plaintext" | "md" | "markdown" | "diff" | "console" | "output" | "log");
        Self { line_comments, in_block: false, blocks: line_comments != ["#"] && line_comments != [";"], off }
    }

    pub fn line(&mut self, line: &str, th: &Theme) -> Vec<Span<'static>> {
        let base = th.s(th.code);
        if self.off || th.plain {
            return vec![Span::styled(line.to_string(), base)];
        }
        let comment = th.dim().add_modifier(Modifier::ITALIC);
        let mut out: Vec<(String, Style)> = Vec::new();
        let mut push = |text: &str, style: Style| match out.last_mut() {
            Some((t, s)) if *s == style => t.push_str(text),
            _ if !text.is_empty() => out.push((text.to_string(), style)),
            _ => {}
        };
        let mut rest = line;
        let mut before = ' ';
        while let Some(c) = rest.chars().next() {
            let (len, style) = if self.in_block {
                match rest.find("*/") {
                    Some(i) => {
                        self.in_block = false;
                        (i + 2, comment)
                    }
                    None => (rest.len(), comment),
                }
            } else if self.blocks && rest.starts_with("/*") {
                self.in_block = true;
                (2, comment)
            } else if self.line_comments.iter().any(|m| rest.starts_with(m)) && (before.is_whitespace() || !self.line_comments.contains(&"#")) {
                (rest.len(), comment)
            } else if matches!(c, '"' | '\'' | '`') && !before.is_alphanumeric() {
                match string_end(rest, c) {
                    Some(n) => (n, th.s(th.string)),
                    None => (c.len_utf8(), base),
                }
            } else if c.is_alphabetic() || c == '_' {
                let n = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
                (n, if KEYWORDS.contains(&&rest[..n]) { th.s(th.keyword) } else { base })
            } else if c.is_ascii_digit() {
                let n = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.').unwrap_or(rest.len());
                (n, th.s(th.number))
            } else {
                (c.len_utf8(), base)
            };
            push(&rest[..len], style);
            before = rest[..len].chars().next_back().unwrap_or(' ');
            rest = &rest[len..];
        }
        out.into_iter().map(|(t, s)| Span::styled(t, s)).collect()
    }
}

/// Where a string that begins with `quote` ends. None when it does not end on
/// this line, as with a Rust lifetime or an apostrophe.
fn string_end(s: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in s.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote => return Some(i + c.len_utf8()),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styles(lang: &str, line: &str) -> Vec<(String, Style)> {
        let th = Theme::dark();
        Highlighter::new(lang).line(line, &th).into_iter().map(|s| (s.content.to_string(), s.style)).collect()
    }

    #[test]
    fn colors_code_and_keeps_every_character() {
        let th = Theme::dark();
        let s = styles("rust", r#"let x = "a // b"; // 42 мир"#);
        assert_eq!(s[0], ("let".into(), th.s(th.keyword)));
        assert!(s.contains(&(r#""a // b""#.into(), th.s(th.string))));
        assert_eq!(s.last().unwrap().0, "// 42 мир");
        for (lang, line) in [("rust", "fn f<'a>(s: &'a str) -> 'x' {"), ("python", "x = 'не конец # 1"), ("bash", "echo $# \"a\\\"b\" # c"), ("", "it's")] {
            assert_eq!(styles(lang, line).into_iter().map(|s| s.0).collect::<String>(), line);
        }
    }

    #[test]
    fn block_comments_go_on() {
        let th = Theme::dark();
        let mut h = Highlighter::new("c");
        h.line("int a; /* one", &th);
        let s = h.line("two */ return 1;", &th);
        assert_eq!(s[0].content, "two */");
        assert_eq!(s[0].style.fg, Some(th.dim));
        assert!(s.iter().any(|s| s.content == "return" && s.style == th.s(th.keyword)));
    }
}
