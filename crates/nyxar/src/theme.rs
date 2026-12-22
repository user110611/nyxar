//! Themes, gradients and the logo. The interface is grey; color only marks a
//! state, and always next to a sign or a word that says the same.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

#[derive(Debug, Clone, Copy, PartialEq, Hash)]
pub struct Theme {
    pub fg: Color,
    pub bright: Color,
    pub dim: Color,
    pub faint: Color,
    pub border: Color,
    /// Gradient ends, as grey levels.
    pub grad_from: u8,
    pub grad_to: u8,
    pub add_bg: Color,
    pub del_bg: Color,
    pub add_fg: Color,
    pub del_fg: Color,
    /// Done, needs attention, failed.
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
    pub sel_bg: Color,
    pub sel_fg: Color,
    pub code: Color,
    pub keyword: Color,
    pub string: Color,
    pub number: Color,
    /// The words that differ within a changed line.
    pub add_hi: Color,
    pub del_hi: Color,
    pub plain: bool,
}

/// Name, then the colors for done, attention and failed.
pub const PALETTES: [(&str, u32, u32, u32); 6] = [
    ("traffic", 0x00D84A, 0xFFD000, 0xFF3B30),
    ("neon", 0x00FF66, 0xFFEA00, 0xFF1F44),
    ("acid", 0xA6FF00, 0xFFF200, 0xFF2E88),
    ("amber", 0x1FE07A, 0xFF9F0A, 0xFF3347),
    ("classic", 0x00FF00, 0xFFFF00, 0xFF0000),
    ("soft", 0x6EC87D, 0xE6BE55, 0xF26969),
];

/// Relative luminance as WCAG defines it, 0 to 1.
fn luminance(c: [f32; 3]) -> f32 {
    let [r, g, b] = c.map(|v| {
        let v = v / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

const fn grey(v: u8) -> Color {
    Color::Rgb(v, v, v)
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            fg: grey(229),
            bright: grey(255),
            dim: grey(120),
            faint: grey(74),
            border: grey(74),
            grad_from: 255,
            grad_to: 85,
            add_bg: Color::Rgb(0, 54, 26),
            del_bg: Color::Rgb(74, 15, 12),
            add_fg: Color::Rgb(214, 255, 224),
            del_fg: Color::Rgb(255, 190, 185),
            ok: Color::Rgb(0, 216, 74),
            warn: Color::Rgb(255, 208, 0),
            err: Color::Rgb(255, 59, 48),
            sel_bg: grey(229),
            sel_fg: grey(10),
            code: grey(200),
            keyword: Color::Rgb(97, 175, 255),
            string: Color::Rgb(198, 160, 255),
            number: Color::Rgb(86, 214, 214),
            add_hi: Color::Reset,
            del_hi: Color::Reset,
            plain: false,
        }
        .palette(PALETTES[0].0)
    }

    pub fn light() -> Self {
        Self {
            fg: grey(30),
            bright: grey(0),
            dim: grey(110),
            faint: grey(170),
            border: grey(175),
            grad_from: 10,
            grad_to: 160,
            add_bg: Color::Rgb(214, 240, 219),
            del_bg: Color::Rgb(252, 226, 226),
            add_fg: Color::Rgb(16, 70, 32),
            del_fg: Color::Rgb(140, 50, 50),
            ok: Color::Rgb(0, 122, 42),
            warn: Color::Rgb(148, 92, 0),
            err: Color::Rgb(204, 20, 12),
            sel_bg: grey(25),
            sel_fg: grey(245),
            code: grey(60),
            keyword: Color::Rgb(0, 82, 180),
            string: Color::Rgb(116, 44, 176),
            number: Color::Rgb(0, 112, 120),
            add_hi: Color::Reset,
            del_hi: Color::Reset,
            plain: false,
        }
        .palette(PALETTES[0].0)
    }

    /// No colors at all, for NO_COLOR.
    pub fn plain() -> Self {
        Self {
            fg: Color::Reset,
            bright: Color::Reset,
            dim: Color::Reset,
            faint: Color::Reset,
            border: Color::Reset,
            grad_from: 0,
            grad_to: 0,
            add_bg: Color::Reset,
            del_bg: Color::Reset,
            add_fg: Color::Reset,
            del_fg: Color::Reset,
            ok: Color::Reset,
            warn: Color::Reset,
            err: Color::Reset,
            sel_bg: Color::Reset,
            sel_fg: Color::Reset,
            code: Color::Reset,
            keyword: Color::Reset,
            string: Color::Reset,
            number: Color::Reset,
            add_hi: Color::Reset,
            del_hi: Color::Reset,
            plain: true,
        }
    }

    pub fn of(cfg: &nyxar_config::Config) -> Self {
        Self::by_name(&cfg.theme).palette(&cfg.palette)
    }

    /// The same theme with other status colors.
    pub fn palette(mut self, name: &str) -> Self {
        if self.plain {
            return self;
        }
        let (_, ok, warn, err) = *PALETTES.iter().find(|p| p.0 == name).unwrap_or(&PALETTES[0]);
        let rgb = |c: [f32; 3]| Color::Rgb(c[0].round() as u8, c[1].round() as u8, c[2].round() as u8);
        let of = |c: u32| [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32];
        let light = self.grad_from < self.grad_to;
        // Bright colors cannot be read on white, so they get darker there.
        let readable = |c: u32| {
            let mut c = of(c);
            while light && 1.05 / (luminance(c) + 0.05) < 4.8 {
                c = c.map(|v| v * 0.96);
            }
            rgb(c)
        };
        let base = if light { 255.0 } else { 10.0 };
        let tint = |c: u32, part: f32| rgb(of(c).map(|v| base + (v - base) * part));
        (self.ok, self.warn, self.err) = (readable(ok), readable(warn), readable(err));
        let (weak, strong) = if light { (0.15, 0.36) } else { (0.22, 0.42) };
        (self.add_bg, self.add_hi) = (tint(ok, weak), tint(ok, strong));
        (self.del_bg, self.del_hi) = (tint(err, weak), tint(err, strong));
        self
    }

    pub fn by_name(name: &str) -> Self {
        if std::env::var_os("NO_COLOR").is_some() {
            return Self::plain();
        }
        match name {
            "mono_light" | "light" => Self::light(),
            _ => Self::dark(),
        }
    }

    pub fn s(&self, c: Color) -> Style {
        if self.plain { Style::default() } else { Style::default().fg(c) }
    }
    pub fn text(&self) -> Style {
        self.s(self.fg)
    }
    pub fn dim(&self) -> Style {
        self.s(self.dim)
    }
    pub fn faint(&self) -> Style {
        self.s(self.faint)
    }
    pub fn ok(&self) -> Style {
        self.s(self.ok)
    }
    pub fn warn(&self) -> Style {
        self.s(self.warn)
    }
    pub fn err(&self) -> Style {
        self.s(self.err)
    }
    /// The color of the sign a line starts with, if it has one.
    pub fn marked(&self, line: &str) -> Option<Style> {
        match line.trim_start().chars().next()? {
            '✓' => Some(self.ok()),
            '⚠' => Some(self.warn()),
            '✗' => Some(self.err()),
            _ => None,
        }
    }
    pub fn bold(&self) -> Style {
        self.s(self.bright).add_modifier(Modifier::BOLD)
    }
    pub fn selected(&self) -> Style {
        if self.plain {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default().fg(self.sel_fg).bg(self.sel_bg)
        }
    }

    fn level(&self, t: f32) -> Color {
        let a = self.grad_from as f32;
        let b = self.grad_to as f32;
        grey((a + (b - a) * t.clamp(0.0, 1.0)).round() as u8)
    }

    /// Text with a left-to-right grey gradient, one color per character.
    pub fn gradient(&self, text: &str) -> Vec<Span<'static>> {
        self.gradient_shift(text, 0.0)
    }

    /// A gradient whose bright spot moves with `phase` (0..1), for a shimmer.
    pub fn shimmer(&self, text: &str, phase: f32) -> Vec<Span<'static>> {
        if self.plain {
            return vec![Span::raw(text.to_string())];
        }
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len().max(1) as f32;
        chars
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let x = i as f32 / n;
                let d = ((x - phase).abs()).min(1.0 - (x - phase).abs());
                let t = (d * 2.5).min(1.0);
                Span::styled(c.to_string(), Style::default().fg(self.level(t)))
            })
            .collect()
    }

    pub fn gradient_shift(&self, text: &str, _shift: f32) -> Vec<Span<'static>> {
        if self.plain {
            return vec![Span::raw(text.to_string())];
        }
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        chars
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let t = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 };
                Span::styled(c.to_string(), Style::default().fg(self.level(t)))
            })
            .collect()
    }

    /// How close something is to its limit: `near` turns it yellow, `full` red.
    pub fn limit(&self, fraction: f64, near: f64, full: f64) -> Option<Style> {
        match fraction {
            f if f >= full => Some(self.err()),
            f if f >= near => Some(self.warn()),
            _ => None,
        }
    }

    /// A bar like `████░░░░` whose filled part has a gradient, or `style`.
    pub fn bar(&self, fraction: f64, width: usize, style: Option<Style>) -> Vec<Span<'static>> {
        let filled = ((fraction.clamp(0.0, 1.0) * width as f64).round()) as usize;
        let mut v = Vec::new();
        for i in 0..width {
            if i < filled {
                let t = if width > 1 { i as f32 / (width - 1) as f32 } else { 0.0 };
                v.push(Span::styled("█", style.unwrap_or_else(|| self.s(self.level(t)))));
            } else {
                v.push(Span::styled("░", self.faint()));
            }
        }
        v
    }
}

const GLYPHS: [(char, [&str; 5]); 5] = [
    ('N', ["█   █", "██  █", "█ █ █", "█  ██", "█   █"]),
    ('Y', ["█   █", " █ █ ", "  █  ", "  █  ", "  █  "]),
    ('X', ["█   █", " █ █ ", "  █  ", " █ █ ", "█   █"]),
    ('A', [" ███ ", "█   █", "█████", "█   █", "█   █"]),
    ('R', ["████ ", "█   █", "████ ", "█  █ ", "█   █"]),
];

/// The NYXAR logo: a 5-pixel-high font drawn with half blocks, so it takes
/// three rows and keeps square pixels.
pub fn logo(theme: &Theme) -> Vec<Line<'static>> {
    let rows: Vec<String> = (0..5)
        .map(|r| GLYPHS.iter().map(|(_, g)| g[r]).collect::<Vec<_>>().join("  "))
        .collect();
    let width = rows[0].chars().count();
    let px = |r: usize, c: usize| rows.get(r).and_then(|row| row.chars().nth(c)).is_some_and(|ch| ch == '█');
    let mut lines = Vec::new();
    for pair in 0..3 {
        let (top, bottom) = (pair * 2, pair * 2 + 1);
        let mut spans = vec![Span::raw("  ")];
        for c in 0..width {
            let ch = match (px(top, c), px(bottom, c)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                _ => ' ',
            };
            let t = c as f32 / (width - 1) as f32;
            let style = if theme.plain { Style::default() } else { Style::default().fg(theme.level(t)) };
            spans.push(Span::styled(ch.to_string(), style));
        }
        lines.push(Line::from(spans));
    }
    lines
}

pub const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_are_readable() {
        let lum = |c: Color| match c {
            Color::Rgb(r, g, b) => luminance([r, g, b].map(f32::from)),
            _ => panic!("not rgb"),
        };
        for (name, ..) in PALETTES {
            for (th, bg) in [(Theme::dark(), Color::Rgb(10, 10, 10)), (Theme::light(), Color::Rgb(255, 255, 255))] {
                let th = th.palette(name);
                for (what, fg, bg) in [("ok", th.ok, bg), ("warn", th.warn, bg), ("err", th.err, bg), ("add", th.add_fg, th.add_hi), ("del", th.del_fg, th.del_hi)] {
                    let (a, b) = (lum(fg).max(lum(bg)), lum(fg).min(lum(bg)));
                    let contrast = (a + 0.05) / (b + 0.05);
                    assert!(contrast >= 4.0, "{name} {what}: {contrast:.1}");
                }
            }
        }
    }
}
