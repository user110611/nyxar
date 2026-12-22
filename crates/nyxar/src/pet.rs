//! Yux, the bat that lives next to the prompt and acts out what nyxar does.
//!
//! Every animation is a pure function of the mood and the time since it
//! began. Two pixels share one character cell, one above the other.

use std::time::{Duration, Instant};

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::theme::Theme;

/// Canvas size in pixels.
pub const W: usize = 19;
pub const H: usize = 8;
/// Without a key press for this long Yux falls asleep.
const SLEEPY: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mood {
    /// Flies in and waves.
    Greet,
    Idle,
    /// Reads along while the user types.
    Watch,
    Sleep,
    Wake,
    Think,
    /// A tool or a command runs.
    Work,
    /// The answer is being written.
    Talk,
    /// nyxar waits for a permission.
    Ask,
    Done,
    Limit,
    Fail,
    Startle,
    Love,
}

impl Mood {
    /// How long a mood that ends by itself lasts.
    fn lasts(self) -> Duration {
        Duration::from_millis(match self {
            Self::Greet => 2400,
            Self::Wake => 700,
            Self::Done => 2800,
            Self::Limit => 6000,
            Self::Fail => 5000,
            Self::Startle => 1200,
            Self::Love => 2700,
            _ => 0,
        })
    }
}

/// What a pixel is; the theme gives it a color.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Px {
    None,
    Body,
    Shade,
    Ok,
    Warn,
    Err,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Frame {
    px: [[Px; W]; H],
    /// Letters over the picture: column, character row, letter.
    letters: Vec<(usize, usize, char)>,
}

#[derive(Clone, Copy)]
enum Wing {
    Spread,
    Up,
    Mid,
    Down,
    Folded,
}

impl Wing {
    /// The left wing; the right one is its mirror image.
    fn rows(self) -> [&'static str; H] {
        match self {
            Self::Spread => ["    ", "    ", "#   ", "## #", "####", "####", "# ##", "    "],
            Self::Up => ["#   ", "##  ", "### ", "####", " ###", "  ##", "    ", "    "],
            Self::Mid => ["    ", "    ", "    ", "####", "####", "# # ", "    ", "    "],
            Self::Down => ["    ", "    ", "    ", "   #", " ###", "####", "####", "## #"],
            Self::Folded => ["    ", "    ", "    ", "   #", "  ##", "  ##", "  ##", "   #"],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Eyes {
    Open,
    Closed,
    Left,
    Right,
    Up,
}

#[derive(Clone, Copy, PartialEq)]
enum Ears {
    Up,
    Twitch,
    Down,
}

struct Pose {
    x: i32,
    y: i32,
    left: Wing,
    right: Wing,
    eyes: Eyes,
    /// `None` leaves the eyes as holes.
    glow: Px,
    ears: Ears,
    mouth: bool,
    feet: bool,
    /// Head down.
    flip: bool,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            x: 2,
            y: 0,
            left: Wing::Spread,
            right: Wing::Spread,
            eyes: Eyes::Open,
            glow: Px::None,
            ears: Ears::Up,
            mouth: false,
            feet: true,
            flip: false,
        }
    }
}

impl Pose {
    fn wings(w: Wing) -> Self {
        Self { left: w, right: w, ..Self::default() }
    }

    fn flying(w: Wing) -> Self {
        // The body sinks while the wings go up.
        let y = if matches!(w, Wing::Up) { 1 } else { 0 };
        Self { y, feet: false, ..Self::wings(w) }
    }

    fn draw(&self) -> Frame {
        let mut f = Frame { px: [[Px::None; W]; H], letters: Vec::new() };
        let mut put = |x: i32, y: i32, p: Px| {
            let y = if self.flip { H as i32 - 1 - y } else { y } + self.y;
            let x = x + self.x;
            if (0..W as i32).contains(&x) && (0..H as i32).contains(&y) {
                f.px[y as usize][x as usize] = p;
            }
        };
        let mut body = [
            *b"#     #", *b"##   ##", *b"#######", *b"#######", *b"#######", *b"+#####+", *b" ##### ", *b"  # #  ",
        ];
        if !self.feet {
            body[7] = *b"       ";
        }
        match self.ears {
            Ears::Up => {}
            Ears::Twitch => body[0][6] = b' ',
            Ears::Down => (body[0], body[1]) = (*b"       ", *b"#     #"),
        }
        let (row, eyes) = match self.eyes {
            Eyes::Open | Eyes::Closed => (3, [1, 5]),
            Eyes::Left => (3, [0, 4]),
            Eyes::Right => (3, [2, 6]),
            Eyes::Up => (2, [1, 5]),
        };
        for x in eyes {
            body[row][x] = if self.eyes == Eyes::Closed { b'+' } else { b'o' };
        }
        if self.mouth {
            body[4][3] = b' ';
        }
        for (y, line) in body.iter().enumerate() {
            for (x, c) in line.iter().enumerate() {
                let p = match c {
                    b'#' => Px::Body,
                    b'+' => Px::Shade,
                    b'o' => self.glow,
                    _ => continue,
                };
                put(x as i32 + 4, y as i32, p);
            }
        }
        for (wing, right) in [(self.left, false), (self.right, true)] {
            for (y, line) in wing.rows().iter().enumerate() {
                for (x, _) in line.bytes().enumerate().filter(|(_, c)| *c == b'#') {
                    put(if right { 14 - x as i32 } else { x as i32 }, y as i32, Px::Body);
                }
            }
        }
        f
    }
}

impl Frame {
    fn dot(mut self, x: usize, y: usize, p: Px) -> Self {
        if x < W && y < H {
            self.px[y][x] = p;
        }
        self
    }

    fn heart(mut self, x: usize, y: usize) -> Self {
        for (dx, dy) in [(0, 0), (2, 0), (0, 1), (1, 1), (2, 1), (1, 2)] {
            self = self.dot(x + dx, y + dy, Px::Err);
        }
        self
    }

    /// The picture as terminal lines.
    pub fn lines(&self, th: &Theme) -> Vec<Line<'static>> {
        let color = |p: Px| -> Color {
            match p {
                Px::None => Color::Reset,
                Px::Body => th.fg,
                Px::Shade => th.dim,
                Px::Ok => th.ok,
                Px::Warn => th.warn,
                Px::Err => th.err,
            }
        };
        (0..H / 2)
            .map(|row| {
                let cells = (0..W).map(|x| {
                    if let Some((_, _, c)) = self.letters.iter().find(|(lx, ly, _)| (*lx, *ly) == (x, row)) {
                        return Span::styled(c.to_string(), th.dim());
                    }
                    // Without colors, glowing eyes would melt into the body.
                    let see = |p: Px| if th.plain && matches!(p, Px::Ok | Px::Warn | Px::Err) && self.inside(x) { Px::None } else { p };
                    let (top, bottom) = (see(self.px[row * 2][x]), see(self.px[row * 2 + 1][x]));
                    match (top, bottom) {
                        (Px::None, Px::None) => Span::raw(" "),
                        (t, Px::None) => Span::styled("▀", th.s(color(t))),
                        (Px::None, b) => Span::styled("▄", th.s(color(b))),
                        (t, b) if t == b || th.plain => Span::styled("█", th.s(color(t))),
                        (t, b) => Span::styled("▀", Style::default().fg(color(t)).bg(color(b))),
                    }
                });
                Line::from(cells.collect::<Vec<_>>())
            })
            .collect()
    }

    /// Whether a column belongs to the body rather than to what flies around it.
    fn inside(&self, x: usize) -> bool {
        (4..15).contains(&x)
    }
}

/// The picture for a mood, `t` milliseconds after it began.
pub fn frame(mood: Mood, t: u64) -> Frame {
    use Wing::*;
    let step = |ms: u64, n: u64| (t / ms) % n;
    let flap = |ms: u64| [Up, Mid, Down, Mid][step(ms, 4) as usize];
    let within = |t: u64, spans: &[(u64, u64)]| spans.iter().any(|(at, len)| (*at..at + len).contains(&t));
    match mood {
        Mood::Greet if t < 1000 => Pose { x: 19 - (17 * t / 1000) as i32, ..Pose::flying(flap(90)) }.draw(),
        Mood::Greet => Pose { right: if step(180, 2) == 0 { Up } else { Spread }, ..Pose::default() }.draw(),
        Mood::Idle => {
            let c = t % 26_000;
            let mut p = Pose::default();
            if within(c, &[(2000, 150), (5500, 150), (5800, 150), (12_500, 150), (18_000, 150), (24_500, 150)]) {
                p.eyes = Eyes::Closed;
            } else if within(c, &[(7000, 1200)]) {
                p.eyes = Eyes::Left;
            } else if within(c, &[(8200, 1200)]) {
                p.eyes = Eyes::Right;
            } else if within(c, &[(10_800, 180), (11_160, 180)]) {
                p.ears = Ears::Twitch;
            } else if within(c, &[(15_000, 1100)]) {
                (p.left, p.right) = (Up, Up);
            } else if within(c, &[(20_000, 1200)]) {
                (p.eyes, p.mouth) = (Eyes::Closed, true);
            } else if within(c, &[(22_000, 1440)]) {
                p.x += [-1, -2, -1, 0, 1, 2, 1, 0][((c - 22_000) / 180) as usize % 8];
            }
            p.draw()
        }
        Mood::Watch => Pose { eyes: if t % 2600 > 2450 { Eyes::Closed } else { Eyes::Left }, ..Pose::default() }.draw(),
        Mood::Sleep => {
            let mut f = Pose { eyes: Eyes::Closed, flip: true, ..Pose::wings(Folded) }.draw();
            let all = [(15, 2, 'z'), (16, 1, 'z'), (17, 0, 'Z')];
            f.letters.extend(&all[..step(900, 4) as usize]);
            f
        }
        Mood::Wake if t < 350 => Pose { ears: Ears::Down, ..Pose::wings(Folded) }.draw(),
        Mood::Wake => Pose::wings(Up).draw(),
        Mood::Think => {
            let w = if step(360, 2) == 0 { Mid } else { Down };
            let f = Pose { eyes: Eyes::Up, ..Pose::flying(w) }.draw();
            (0..step(450, 4) as usize).fold(f, |f, i| f.dot(14 + i * 2, 0, Px::Shade))
        }
        Mood::Work => Pose { x: [2, 3, 4, 3, 2, 1, 0, 1][step(360, 8) as usize], ..Pose::flying(flap(90)) }.draw(),
        Mood::Talk => Pose { mouth: step(180, 2) == 0, ..Pose::wings(if step(720, 2) == 0 { Spread } else { Mid }) }.draw(),
        Mood::Ask => {
            let right = if step(270, 2) == 0 { Up } else { Spread };
            let f = Pose { left: Folded, right, glow: Px::Warn, ..Pose::default() }.draw();
            if step(540, 3) == 2 { f } else { [0, 1, 2, 4].into_iter().fold(f, |f, y| f.dot(1, y, Px::Warn)) }
        }
        Mood::Done if t < 1440 => {
            let (wing, flip) = [(Up, false), (Mid, true), (Down, true), (Mid, false)][step(180, 4) as usize];
            Pose { flip, glow: Px::Ok, ..Pose::flying(wing) }.draw()
        }
        Mood::Done => {
            let f = Pose { glow: Px::Ok, ..Pose::default() }.draw();
            let at = if step(270, 2) == 0 { [(1, 0), (4, 1), (16, 0)] } else { [(3, 0), (15, 1), (18, 1)] };
            at.into_iter().fold(f, |f, (x, y)| f.dot(x, y, Px::Ok))
        }
        Mood::Limit => {
            let eyes = if t % 1800 > 1300 { Eyes::Closed } else { Eyes::Open };
            let f = Pose { ears: Ears::Down, eyes, glow: Px::Warn, ..Pose::wings(Folded) }.draw();
            let y = step(180, 8) as usize;
            f.dot(15, y, Px::Shade).dot(15, y + 1, Px::Shade)
        }
        Mood::Fail if t < 720 => Pose { x: 2 + [-1, 1][step(90, 2) as usize], glow: Px::Err, ..Pose::default() }.draw(),
        Mood::Fail => {
            let eyes = if t % 1500 > 1300 { Eyes::Closed } else { Eyes::Open };
            Pose { ears: Ears::Down, eyes, glow: Px::Err, ..Pose::wings(Down) }.draw()
        }
        Mood::Startle => Pose::wings(if t < 450 { Up } else { Spread }).draw(),
        Mood::Love => {
            let f = Pose { eyes: Eyes::Closed, ..Pose::wings(Folded) }.draw();
            let y = |shift: u64| 5 - ((t / 180 + shift) % 6) as usize;
            f.heart(16, y(0)).heart(0, y(3))
        }
    }
}

pub struct Pet {
    mood: Mood,
    since: Instant,
    /// A mood that runs its course over whatever nyxar does.
    act: Option<(Mood, Instant)>,
    /// The last sign of life from the user or from nyxar.
    active: Instant,
    frame: Frame,
    /// Set while drawing: a small window has no room.
    pub visible: bool,
}

impl Pet {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            mood: Mood::Greet,
            since: now,
            act: Some((Mood::Greet, now)),
            active: now,
            frame: frame(Mood::Greet, 0),
            visible: false,
        }
    }

    /// Starts a mood that ends by itself.
    pub fn play(&mut self, mood: Mood) {
        self.act = Some((mood, Instant::now()));
    }

    /// Something new begins; what came before is forgotten.
    pub fn calm(&mut self) {
        self.act = None;
    }

    /// The user pressed a key.
    pub fn touch(&mut self) {
        if self.mood == Mood::Sleep {
            self.play(Mood::Wake);
        }
        self.active = Instant::now();
    }

    pub fn touched_within(&self, d: Duration) -> bool {
        self.active.elapsed() < d
    }

    /// Whether bad news is still on show.
    pub fn is_sad(&self) -> bool {
        self.act.is_some_and(|(m, at)| matches!(m, Mood::Fail | Mood::Limit | Mood::Startle) && at.elapsed() < m.lasts())
    }

    /// Moves on to the picture for `now`; `base` is what nyxar does.
    /// Returns true when it differs from the one before.
    pub fn update(&mut self, base: Mood, now: Instant) -> bool {
        if !matches!(base, Mood::Idle | Mood::Watch) {
            self.active = now;
        }
        self.act = self.act.filter(|(m, at)| now.duration_since(*at) < m.lasts());
        let (mood, since) = match self.act {
            // A question to the user comes first.
            Some((m, at)) if base != Mood::Ask => (m, Some(at)),
            _ if base == Mood::Idle && now.duration_since(self.active) >= SLEEPY => (Mood::Sleep, None),
            _ => (base, None),
        };
        if mood != self.mood || since.is_some_and(|at| at != self.since) {
            self.mood = mood;
            self.since = since.unwrap_or(now);
        }
        let next = frame(mood, now.duration_since(self.since).as_millis() as u64);
        let changed = next != self.frame;
        self.frame = next;
        changed && self.visible
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    #[cfg(test)]
    pub fn pose(&mut self, mood: Mood, t: u64) {
        self.frame = frame(mood, t);
    }

    #[cfg(test)]
    pub fn mood(&self) -> Mood {
        self.mood
    }
}

#[cfg(test)]
pub const MOODS: [Mood; 14] = [
    Mood::Greet, Mood::Idle, Mood::Watch, Mood::Sleep, Mood::Wake, Mood::Think, Mood::Work, Mood::Talk, Mood::Ask, Mood::Done,
    Mood::Limit, Mood::Fail, Mood::Startle, Mood::Love,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mood_moves_and_fits() {
        for m in MOODS {
            let mut seen: Vec<Frame> = Vec::new();
            for t in (0..30_000).step_by(90) {
                let f = frame(m, t);
                for th in [Theme::dark(), Theme::light(), Theme::plain()] {
                    let lines = f.lines(&th);
                    assert_eq!(lines.len(), H / 2);
                    assert!(lines.iter().all(|l| l.width() == W), "{m:?}");
                }
                if !seen.contains(&f) {
                    seen.push(f);
                }
            }
            assert!(seen.len() >= 2, "{m:?} stands still");
        }
    }

    #[test]
    fn moods_follow_what_happens() {
        let mut p = Pet::new();
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        p.update(Mood::Idle, at(0));
        assert_eq!(p.mood(), Mood::Greet);
        p.update(Mood::Idle, at(4));
        assert_eq!(p.mood(), Mood::Idle);
        p.update(Mood::Idle, at(200));
        assert_eq!(p.mood(), Mood::Sleep);
        p.touch();
        p.update(Mood::Idle, Instant::now());
        assert_eq!(p.mood(), Mood::Wake);
        p.play(Mood::Fail);
        assert!(p.is_sad());
        p.update(Mood::Work, Instant::now());
        assert_eq!(p.mood(), Mood::Fail);
        // A question does not wait for the show to end.
        p.update(Mood::Ask, Instant::now());
        assert_eq!(p.mood(), Mood::Ask);
        p.calm();
        p.update(Mood::Work, Instant::now());
        assert_eq!(p.mood(), Mood::Work);
    }
}
