//! Wrapping styled text and a light Markdown renderer.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::code::Highlighter;
use crate::theme::Theme;

/// How a line on screen goes on from the one above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// A line of its own.
    New,
    /// The line above was too long and was broken at a space.
    Space,
    /// The same, in the middle of a long word.
    Word,
    /// Not text at all, such as the language above a block of code.
    Label,
}

const EDGE: Modifier = Modifier::SLOW_BLINK;

/// An empty span put where the text of a line begins. What is to its left was
/// added for looks and is left out when the text is copied.
pub fn edge(join: Join) -> Span<'static> {
    let how = match join {
        Join::New => Modifier::empty(),
        Join::Space => Modifier::RAPID_BLINK,
        Join::Word => Modifier::HIDDEN,
        Join::Label => Modifier::CROSSED_OUT,
    };
    Span::styled("", Style::default().add_modifier(EDGE | how))
}

fn is_edge(s: &Span) -> bool {
    s.content.is_empty() && s.style.add_modifier.contains(EDGE)
}

/// The column where the text of a line begins, and how it goes on.
pub fn text_start(line: &Line) -> (usize, Join) {
    let Some(i) = line.spans.iter().position(is_edge) else { return (0, Join::New) };
    let join = match line.spans[i].style.add_modifier {
        m if m.contains(Modifier::RAPID_BLINK) => Join::Space,
        m if m.contains(Modifier::HIDDEN) => Join::Word,
        m if m.contains(Modifier::CROSSED_OUT) => Join::Label,
        _ => Join::New,
    };
    (line.spans[..i].iter().map(|s| s.content.width()).sum(), join)
}

/// Packs styled words into lines no wider than `width`. The first line starts
/// with `first`, the others with `rest`.
pub fn wrap(
    pieces: &[(String, Style)],
    width: usize,
    first: Vec<Span<'static>>,
    rest: Vec<Span<'static>>,
) -> Vec<Line<'static>> {
    let pw = |p: &Vec<Span<'static>>| p.iter().map(|s| s.content.width()).sum::<usize>();
    let mut lines = Vec::new();
    let mut cur: Vec<Span<'static>> = first.clone();
    if !cur.iter().any(is_edge) {
        cur.push(edge(Join::New));
    }
    let next = |join| rest.iter().cloned().chain([edge(join)]).collect::<Vec<_>>();
    let mut cur_w = pw(&first);
    let rest_w = pw(&rest);
    let max = width.max(rest_w + 10);
    let mut line_has_text = false;

    // Words, keeping the spaces with them. One may change its style on the way.
    let mut tokens: Vec<(&str, Style)> = Vec::new();
    for (text, style) in pieces {
        tokens.extend(text.split_inclusive(' ').map(|t| (t, *style)));
    }
    for (i, (tok, style)) in tokens.iter().enumerate() {
        let w = tok.width();
        let starts = i == 0 || tokens[i - 1].0.ends_with(' ');
        let mut need = tok.trim_end().width();
        if starts {
            // What follows without a space, such as a full stop, stays with it.
            let end = tokens[i..].iter().position(|t| t.0.ends_with(' ')).map_or(tokens.len(), |n| i + n + 1);
            let whole = tokens[i..end].iter().map(|t| t.0.trim_end().width()).sum::<usize>();
            if whole <= max - rest_w {
                need = whole;
            }
        }
        if line_has_text && cur_w + need > max {
            if let Some(last) = cur.last_mut() {
                let trimmed = last.content.trim_end().to_string();
                last.content = trimmed.into();
            }
            lines.push(Line::from(std::mem::take(&mut cur)));
            cur = next(if starts { Join::Space } else { Join::Word });
            cur_w = rest_w;
            line_has_text = false;
            if tok.trim().is_empty() {
                continue;
            }
        }
        // A single word longer than the line: hard-break it.
        if cur_w + w > max && w > max - rest_w {
            let mut chunk = String::new();
            for ch in tok.chars() {
                let cw = UnicodeWidthStr::width(ch.to_string().as_str());
                if cur_w + chunk.width() + cw > max {
                    cur.push(Span::styled(std::mem::take(&mut chunk), *style));
                    lines.push(Line::from(std::mem::take(&mut cur)));
                    cur = next(Join::Word);
                    cur_w = rest_w;
                }
                chunk.push(ch);
            }
            cur_w += chunk.width();
            cur.push(Span::styled(chunk, *style));
            line_has_text = true;
            continue;
        }
        cur_w += w;
        cur.push(Span::styled(tok.to_string(), *style));
        line_has_text = true;
    }
    lines.push(Line::from(cur));
    lines
}

/// Wraps plain text, keeping its own line breaks.
pub fn wrap_plain(text: &str, style: Style, width: usize, first: Vec<Span<'static>>, rest: Vec<Span<'static>>) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for (i, l) in text.split('\n').enumerate() {
        let f = if i == 0 { first.clone() } else { rest.clone() };
        out.extend(wrap(&[(l.to_string(), style)], width, f, rest.clone()));
    }
    out
}

/// Splits one line of Markdown into styled pieces: **bold**, `code`, *italic*.
fn inline(line: &str, theme: &Theme, base: Style) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut bold = false;
    let mut code = false;
    let mut italic = false;
    let style_for = |bold: bool, code: bool, italic: bool| {
        let mut s = if code { theme.s(theme.code) } else { base };
        if bold {
            s = s.add_modifier(Modifier::BOLD).fg(theme.bright);
            if theme.plain {
                s = Style::default().add_modifier(Modifier::BOLD);
            }
        }
        if italic {
            s = s.add_modifier(Modifier::ITALIC);
        }
        s
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            out.push((std::mem::take(&mut buf), style_for(bold, code, italic)));
            code = !code;
            i += 1;
            continue;
        }
        if !code && c == '*' && i + 1 < chars.len() && chars[i + 1] == '*' {
            out.push((std::mem::take(&mut buf), style_for(bold, code, italic)));
            bold = !bold;
            i += 2;
            continue;
        }
        if !code && c == '*' && (italic || (i + 1 < chars.len() && chars[i + 1] != ' ')) && (i == 0 || chars[i - 1] == ' ' || italic) {
            out.push((std::mem::take(&mut buf), style_for(bold, code, italic)));
            italic = !italic;
            i += 1;
            continue;
        }
        buf.push(c);
        i += 1;
    }
    out.push((buf, style_for(bold, code, italic)));
    out.retain(|(t, _)| !t.is_empty());
    out
}

/// Renders Markdown as terminal lines.
pub fn markdown(text: &str, theme: &Theme, width: usize, first: Vec<Span<'static>>, rest: Vec<Span<'static>>) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut in_code = false;
    let mut colors = Highlighter::new("");
    let mut first_prefix = Some(first);
    let mut take_prefix = |rest: &Vec<Span<'static>>| first_prefix.take().unwrap_or_else(|| rest.clone());
    for raw in text.split('\n') {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            let lang = trimmed.trim_start_matches('`').trim();
            colors = Highlighter::new(lang);
            if in_code && !lang.is_empty() {
                let mut p = take_prefix(&rest);
                p.push(Span::styled(format!("  {lang}"), theme.faint()));
                p.push(edge(Join::Label));
                out.push(Line::from(p));
            } else if !in_code {
                // closing fence: nothing
            } else {
                let _ = take_prefix(&rest);
            }
            continue;
        }
        if in_code {
            let mut p = take_prefix(&rest);
            p.push(Span::styled("  │ ", theme.faint()));
            p.push(edge(Join::New));
            p.extend(colors.line(&raw.replace('\t', "    "), theme));
            out.push(Line::from(p));
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("#") {
            let h = h.trim_start_matches('#').trim();
            let p = take_prefix(&rest);
            let mut spans = p;
            spans.push(edge(Join::New));
            spans.extend(theme.gradient(h).into_iter().map(|s| {
                let st = s.style.add_modifier(Modifier::BOLD);
                Span::styled(s.content, st)
            }));
            out.push(Line::from(spans));
            continue;
        }
        let indent = raw.len() - trimmed.len();
        if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let mut p = take_prefix(&rest);
            let pad = " ".repeat(indent);
            p.push(edge(Join::New));
            p.push(Span::raw(format!("{pad}• ")));
            let mut r = rest.clone();
            r.push(Span::raw(format!("{pad}  ")));
            out.extend(wrap(&inline(item, theme, theme.text()), width, p, r));
            continue;
        }
        if trimmed.starts_with("|") && trimmed.ends_with('|') {
            let mut p = take_prefix(&rest);
            p.push(edge(Join::New));
            let is_rule = trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
            if is_rule {
                p.push(Span::styled("─".repeat(trimmed.chars().count().min(width)), theme.faint()));
            } else {
                p.push(Span::styled(raw.to_string(), theme.text()));
            }
            out.push(Line::from(p));
            continue;
        }
        let p = take_prefix(&rest);
        if raw.trim().is_empty() {
            out.push(Line::from(p));
            continue;
        }
        out.extend(wrap(&inline(raw, theme, theme.text()), width, p, rest.clone()));
    }
    out
}

/// Shortens text to `max` display columns with an ellipsis.
pub fn ellipsize(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    for ch in s.chars() {
        if out.width() + 2 > max {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

/// Formats a token count as 950, 12.3k or 1.2M.
/// The size of a context window: 32k, 1M.
pub fn window(n: u64) -> String {
    tokens(n).replace(".0", "")
}

pub fn tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_to_width() {
        let lines = wrap(&[("one two three four five".into(), Style::default())], 10, vec![], vec![]);
        assert!(lines.len() >= 2);
        for l in &lines {
            assert!(l.width() <= 10, "{l:?}");
        }
    }

    #[test]
    fn a_full_stop_stays_with_its_word() {
        let t = Theme::dark();
        let shown = |text: &str, w| markdown(text, &t, w, vec![], vec![]).iter().map(|l| l.to_string().trim_end().to_string()).collect::<Vec<_>>();
        assert_eq!(shown("checks `block` and `error`. Tests pass.", 26), ["checks block and error.", "Tests pass."]);
        assert_eq!(shown("ab **bold**-ish `x`", 10), ["ab", "bold-ish x"]);
        // A word with no room at all still breaks.
        assert_eq!(shown("`aaaaaaaa`bbbb cc", 10), ["aaaaaaaa", "bbbb cc"]);
    }

    #[test]
    fn parses_inline_markdown() {
        let t = Theme::dark();
        let p = inline("a **b** `c`", &t, t.text());
        let texts: Vec<_> = p.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(texts, vec!["a ", "b", " ", "c"]);
    }

    #[test]
    fn formats_tokens() {
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(12_300), "12.3k");
    }
}
