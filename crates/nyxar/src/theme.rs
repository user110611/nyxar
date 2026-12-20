//! Monochrome themes, gradients and the logo.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

#[derive(Debug, Clone, Copy)]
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
    pub del_fg: Color,
    pub sel_bg: Color,
    pub sel_fg: Color,
    pub code: Color,
    pub plain: bool,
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
            add_bg: grey(48),
            del_bg: grey(24),
            del_fg: grey(125),
            sel_bg: grey(229),
            sel_fg: grey(10),
            code: grey(200),
            plain: false,
        }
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
            add_bg: grey(222),
            del_bg: grey(240),
            del_fg: grey(140),
            sel_bg: grey(25),
            sel_fg: grey(245),
            code: grey(60),
            plain: false,
        }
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
            del_fg: Color::Reset,
            sel_bg: Color::Reset,
            sel_fg: Color::Reset,
            code: Color::Reset,
            plain: true,
        }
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

    /// A bar like `████░░░░` whose filled part has a gradient.
    pub fn bar(&self, fraction: f64, width: usize) -> Vec<Span<'static>> {
        let filled = ((fraction.clamp(0.0, 1.0) * width as f64).round()) as usize;
        let mut v = Vec::new();
        for i in 0..width {
            if i < filled {
                let t = if width > 1 { i as f32 / (width - 1) as f32 } else { 0.0 };
                v.push(Span::styled("█", if self.plain { Style::default() } else { Style::default().fg(self.level(t)) }));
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
