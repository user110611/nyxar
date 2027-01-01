//! Records the interface for the website, where visitors use it in the browser.
//!
//! A film is a graph: every state is a real frame of the app, and keys or time
//! lead from one to the next. Menus are walked with real key presses until
//! nothing new turns up. Run with `NYXAR_FILMS=1 cargo test -p nyxar films`;
//! the files go to `site/film/`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::style::Color;
use serde_json::{Value, json};

use crate::app::{App, Entry, Overlay, PermissionPrompt, PickItem, PickKind, Picker, SettingsMenu, UiMsg};
use crate::i18n::{self, t, tr};
use nyxar_core::{AgentEvent, Checkpoint, PermissionMode, PermissionRequest};

const TICK: u64 = 90;

struct Film {
    w: u16,
    h: u16,
    rows: Vec<Value>,
    row_ids: HashMap<String, usize>,
    styles: Vec<Value>,
    states: Vec<Value>,
    masks: Vec<String>,
    /// Colors of the app in a theme: background, body, shade, ok, warn, err.
    inks: Vec<Value>,
}

fn color(c: Color) -> Option<String> {
    match c {
        Color::Rgb(r, g, b) => Some(format!("{r:02x}{g:02x}{b:02x}")),
        Color::White => Some("ffffff".into()),
        Color::Black => Some("000000".into()),
        _ => None,
    }
}

impl Film {
    fn new((w, h): (u16, u16)) -> Self {
        Self { w, h, rows: vec![], row_ids: HashMap::new(), styles: vec![], states: vec![], masks: vec![], inks: vec![] }
    }

    fn style(&mut self, c: &Cell) -> usize {
        let s = json!([color(c.fg), color(c.bg), c.modifier.bits()]);
        self.styles.iter().position(|x| *x == s).unwrap_or_else(|| {
            self.styles.push(s);
            self.styles.len() - 1
        })
    }

    fn row(&mut self, buf: &Buffer, y: u16) -> usize {
        let mut runs: Vec<(usize, String)> = Vec::new();
        for x in 0..self.w {
            let c = &buf[(x, y)];
            let s = self.style(c);
            match runs.last_mut() {
                Some((last, text)) if *last == s => text.push_str(c.symbol()),
                _ => runs.push((s, c.symbol().into())),
            }
        }
        let row = Value::from(runs.into_iter().flat_map(|(s, text)| [json!(s), json!(text)]).collect::<Vec<_>>());
        *self.row_ids.entry(row.to_string()).or_insert_with(|| {
            self.rows.push(row);
            self.rows.len() - 1
        })
    }

    fn draw(&self, app: &mut App) -> (Buffer, Option<(u16, u16)>) {
        let mut term = Terminal::new(TestBackend::new(self.w, self.h)).unwrap();
        term.draw(|f| crate::ui::draw(f, app)).unwrap();
        let typing = matches!(app.overlay, Overlay::None).then(|| term.get_cursor_position().unwrap().into());
        (term.backend().buffer().clone(), typing)
    }

    /// Adds what the app shows now. Yux is left out: the page moves him itself
    /// in the cells of the mask.
    fn shoot(&mut self, app: &mut App, mood: &str, note: Option<usize>) -> usize {
        app.pet.fill(true);
        let (full, _) = self.draw(app);
        app.pet.fill(false);
        let (buf, cursor) = self.draw(app);
        let rows: Vec<usize> = (0..self.h).map(|y| self.row(&buf, y)).collect();
        let mut state = json!({ "r": rows });
        let area = app.pet.area;
        let mask: String = area.positions().map(|p| if full[p].symbol() == buf[p].symbol() { '.' } else { '#' }).collect();
        if mask.contains('#') {
            let mask = self.masks.iter().position(|m| *m == mask).unwrap_or_else(|| {
                self.masks.push(mask);
                self.masks.len() - 1
            });
            state["p"] = json!([area.x, area.y, mask, mood]);
        }
        if let Some((x, y)) = cursor {
            state["i"] = json!([x, y]);
        }
        let th = &app.theme;
        let light = app.cfg.theme == "mono_light";
        let ink = json!([if light { "ffffff" } else { "000000" }, color(th.fg), color(th.dim), color(th.ok), color(th.warn), color(th.err)]);
        let ink = self.inks.iter().position(|x| *x == ink).unwrap_or_else(|| {
            self.inks.push(ink);
            self.inks.len() - 1
        });
        if ink > 0 {
            state["n"] = ink.into();
        }
        if let Some(note) = note {
            state["c"] = note.into();
        }
        self.states.push(state);
        self.states.len() - 1
    }

    fn after(&mut self, from: usize, to: usize, ms: u64) {
        self.states[from]["a"] = json!([to, ms]);
    }

    fn key(&mut self, from: usize, key: &str, to: usize) {
        self.states[from]["k"][key] = to.into();
    }

    /// Follows every key from every state, starting over for each path.
    /// `press` returns false when a key leads out of what is to be shown;
    /// `id` tells states apart.
    async fn walk(
        &mut self,
        make: impl AsyncFn() -> App,
        keys: &[&str],
        press: impl AsyncFn(&mut App, &str) -> bool,
        id: impl Fn(&App) -> String,
        mood: impl Fn(&App) -> &'static str,
    ) -> usize {
        let mut app = make().await;
        let feel = mood(&app);
        let first = self.shoot(&mut app, feel, None);
        let mut seen = HashMap::from([(id(&app), first)]);
        let mut open = VecDeque::from([(first, Vec::<&str>::new())]);
        while let Some((from, path)) = open.pop_front() {
            for key in keys {
                let mut app = make().await;
                for k in &path {
                    press(&mut app, k).await;
                }
                let before = id(&app);
                if !press(&mut app, key).await || id(&app) == before {
                    continue;
                }
                let to = match seen.get(&id(&app)) {
                    Some(to) => *to,
                    None => {
                        let feel = mood(&app);
                        let to = self.shoot(&mut app, feel, None);
                        seen.insert(id(&app), to);
                        open.push_back((to, path.iter().copied().chain([*key]).collect()));
                        assert!(seen.len() < 900, "too many states");
                        to
                    }
                };
                self.key(from, key, to);
            }
        }
        first
    }

    fn json(self) -> String {
        json!({ "w": self.w, "h": self.h, "styles": self.styles, "rows": self.rows, "masks": self.masks, "inks": self.inks, "states": self.states }).to_string()
    }
}

/// A run of frames that follow each other by themselves.
struct Reel<'a> {
    film: &'a mut Film,
    last: Option<(usize, u64)>,
    first: Option<usize>,
    mood: &'static str,
    note: Option<usize>,
}

impl<'a> Reel<'a> {
    fn new(film: &'a mut Film) -> Self {
        Self { film, last: None, first: None, mood: "idle", note: None }
    }

    fn cut(&mut self, app: &mut App, ms: u64) -> usize {
        let n = self.film.shoot(app, self.mood, self.note);
        if let Some((last, wait)) = self.last {
            self.film.after(last, n, wait);
        }
        self.first.get_or_insert(n);
        self.last = Some((n, ms));
        n
    }

    /// Time goes by while something moves on the screen.
    fn roll(&mut self, app: &mut App, ms: u64) {
        for _ in 0..ms / (TICK * 2) {
            app.tick += 2;
            self.cut(app, TICK * 2);
        }
    }

    fn typing(&mut self, app: &mut App, text: &str) {
        self.mood = "watch";
        let chars: Vec<char> = text.chars().collect();
        for two in chars.chunks(2) {
            app.input.insert_str(&two.iter().collect::<String>());
            self.cut(app, 60);
        }
        self.cut(app, 500);
    }

    fn send(&mut self, app: &mut App) {
        let text = app.input.chips.labels(&app.input.text());
        app.input.clear();
        app.entries.push(Entry::User { text: text.trim().into(), full: None });
        app.running = Some(tokio::spawn(std::future::pending::<()>()));
        app.turn_started = Instant::now();
        app.thinking = true;
        self.mood = "think";
    }

    fn think(&mut self, app: &mut App, text: &str, ms: u64) {
        self.mood = "think";
        app.on_msg(UiMsg::Agent(AgentEvent::Thinking(text.into())));
        self.roll(app, ms);
    }

    #[allow(clippy::too_many_arguments)]
    fn tool(&mut self, app: &mut App, mood: &'static str, name: &str, summary: &str, result: &str, change: Option<(&str, &str, usize)>, ms: u64) {
        self.mood = mood;
        let id = format!("t{}", self.film.states.len());
        app.on_msg(UiMsg::Agent(AgentEvent::ToolStart { id: id.clone(), name: name.into(), summary: summary.into() }));
        self.roll(app, ms);
        let diff = change.map(|(old, new, line)| {
            let mut d = nyxar_core::diff::diff(old, new, 2);
            for l in &mut d.lines {
                l.line_no = l.line_no.map(|n| n + line);
            }
            d
        });
        app.on_msg(UiMsg::Agent(AgentEvent::ToolEnd { id, name: name.into(), ok: true, summary: result.into(), diff }));
        app.status.cost += 0.02;
        app.status.context += 2_400;
        self.roll(app, 360);
    }

    fn answer(&mut self, app: &mut App, text: &str) {
        self.mood = "talk";
        let words: Vec<&str> = text.split_inclusive(' ').collect();
        for part in words.chunks(2) {
            app.tick += 1;
            app.on_msg(UiMsg::Agent(AgentEvent::Text(part.concat())));
            self.cut(app, TICK);
        }
        app.status.cost += 0.03;
    }

    fn end(&mut self, app: &mut App, mood: &'static str) -> usize {
        app.running = None;
        app.thinking = false;
        app.text_open = false;
        app.waiting = None;
        self.mood = mood;
        self.cut(app, 0)
    }
}

fn app() -> App {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let store = nyxar_store::Store::open_in_memory().unwrap();
    let cfg = nyxar_config::Config {
        providers: nyxar_config::builtin_providers(),
        language: i18n::language().into(),
        notify: false,
        ..Default::default()
    };
    let mut app = App::new(cfg, store, PathBuf::from("~/code/parser"), tx);
    app.config_path = None;
    app.overlay = Overlay::None;
    app.theme = crate::theme::Theme::dark();
    app.entries.retain(|e| matches!(e, Entry::Banner));
    app.branch = Some("main".into());
    app.status.context = 21_000;
    app
}

async fn press(app: &mut App, key: &str) {
    let code = match key {
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "enter" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "back" => KeyCode::Backspace,
        "f1" => KeyCode::F(1),
        c => KeyCode::Char(c.chars().next().unwrap()),
    };
    app.on_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE))).await;
}

const OLD: &str = "fn parse_line(s: &str) -> Option<Line> {\n    let s = s.trim();\n    let first = s.chars().next().unwrap();\n    match first {\n        '#' => None,\n";
const NEW: &str = "fn parse_line(s: &str) -> Option<Line> {\n    let s = s.trim();\n    let first = s.chars().next()?;\n    match first {\n        '#' => None,\n";

fn done_text() -> &'static str {
    tr(
        "Done. `parse_line` took the first character without checking that the line has one. An empty line now returns `None`, and **all 9 tests pass**.",
        "Готово. `parse_line` брал первый символ, не проверив, что строка не пустая. Теперь для пустой строки возвращается `None`, **все 9 тестов проходят**.",
    )
}

fn permission(command: &str, why: &str) -> Overlay {
    let (reply, _r) = tokio::sync::oneshot::channel();
    Overlay::Permission(PermissionPrompt {
        req: PermissionRequest { who: None, tool: "bash".into(), summary: command.into(), detail: format!("{command}\n\n{why}"), outside: None, reply },
        sel: 0,
        note: None,
        scroll: 0,
    })
}

/// A whole task with a question to the visitor in the middle.
async fn fix(film: &mut Film) {
    let before = || {
        let mut app = app();
        app.title = tr("Test fails on an empty line", "Тест падает на пустой строке").into();
        app
    };
    let mut app = before();
    let mut reel = Reel::new(film);
    reel.note = Some(0);
    reel.cut(&mut app, 900);
    reel.typing(&mut app, tr("the test fails on an empty line, fix it", "тест падает на пустой строке, исправь"));
    reel.send(&mut app);
    reel.note = Some(1);
    reel.think(&mut app, tr("Look at how a line is parsed first.", "Сначала посмотрю, как разбирается строка."), 1300);
    reel.tool(&mut app, "read", "grep", "\"fn parse_line\" in src", "1 match in 1 file", None, 700);
    reel.tool(&mut app, "read", "read_file", "src/parse.rs", "Read 64 lines", None, 800);
    reel.note = Some(2);
    reel.tool(&mut app, "write", "edit_file", "src/parse.rs", "Updated src/parse.rs with 1 addition and 1 removal", Some((OLD, NEW, 11)), 1100);
    reel.roll(&mut app, 1000);
    reel.note = Some(3);
    reel.mood = "ask";
    let mut asks = Vec::new();
    app.overlay = permission("cargo test", tr("Runs the tests of the project.", "Запускает тесты проекта."));
    for sel in 0..3 {
        if let Overlay::Permission(p) = &mut app.overlay {
            p.sel = sel;
        }
        // Only the first one follows from what came before.
        let n = if sel == 0 { reel.cut(&mut app, 0) } else { reel.film.shoot(&mut app, "ask", Some(3)) };
        asks.push(n);
    }
    let film = reel.film;
    let mut ends = Vec::new();
    for choice in 0..3 {
        // The same screen again, then the branch.
        let mut app = before();
        app.entries.push(Entry::User { text: tr("the test fails on an empty line, fix it", "тест падает на пустой строке, исправь").into(), full: None });
        let mut scrap = Film::new((film.w, film.h));
        let mut past = Reel::new(&mut scrap);
        past.tool(&mut app, "read", "grep", "\"fn parse_line\" in src", "1 match in 1 file", None, 0);
        past.tool(&mut app, "read", "read_file", "src/parse.rs", "Read 64 lines", None, 0);
        past.tool(&mut app, "write", "edit_file", "src/parse.rs", "Updated src/parse.rs with 1 addition and 1 removal", Some((OLD, NEW, 11)), 0);
        app.running = Some(tokio::spawn(std::future::pending::<()>()));
        app.turn_started = Instant::now() - Duration::from_secs(6);
        app.thinking = true;
        let mut reel = Reel::new(film);
        reel.note = Some(4);
        if choice == 2 {
            app.overlay = permission("cargo test", tr("Runs the tests of the project.", "Запускает тесты проекта."));
            press(&mut app, "3").await;
            reel.mood = "ask";
            reel.note = Some(5);
            reel.cut(&mut app, 500);
            for c in tr("not now, I will run them", "не сейчас, запущу сам").chars() {
                if let Overlay::Permission(p) = &mut app.overlay {
                    p.note.get_or_insert_default().push(c);
                }
                reel.cut(&mut app, 45);
            }
            reel.cut(&mut app, 600);
            app.overlay = Overlay::None;
            reel.think(&mut app, "", 700);
            reel.answer(
                &mut app,
                tr(
                    "All right, I will not run the tests. The edit is in `src/parse.rs`: an empty line now returns `None`.",
                    "Хорошо, тесты не запускаю. Правка уже в `src/parse.rs`: для пустой строки возвращается `None`.",
                ),
            );
            ends.push((reel.first.unwrap(), reel.end(&mut app, "done")));
        } else {
            reel.tool(&mut app, "work", "bash", "cargo test", "test result: ok. 9 passed; 0 failed", None, 1800);
            reel.answer(&mut app, done_text());
            ends.push((reel.first.unwrap(), reel.end(&mut app, "dance")));
        }
    }
    for (i, &ask) in asks.iter().enumerate() {
        film.key(ask, "up", asks[i.saturating_sub(1)]);
        film.key(ask, "down", asks[(i + 1).min(2)]);
        film.key(ask, "enter", ends[i].0);
        film.key(ask, "esc", ends[2].0);
        for (n, key) in ["1", "2", "3"].iter().enumerate() {
            film.key(ask, key, ends[n].0);
        }
    }
    for (_, end) in ends {
        film.key(end, "enter", 0);
    }
}

fn models(app: &mut App) {
    let item = |id: &str, note: &str, context: &str, tier: &str, group: &str| PickItem {
        key: id.into(),
        label: id.into(),
        detail: format!("{note:<16}{context:<6}{tier}"),
        group: group.into(),
    };
    let mut items: Vec<PickItem> =
        nyxar_providers::anthropic_models("anthropic").iter().map(|m| item(&m.id, &m.note, &m.context, &m.tier, "anthropic\u{0}Anthropic")).collect();
    items.push(item("gpt-5.1", "", "", "", "openai\u{0}OpenAI"));
    items.push(item("gemini-2.5-pro", "", "1M", "", "gemini\u{0}Google Gemini"));
    items.push(item("qwen2.5-coder:32b", "local", "", "free", "ollama\u{0}Ollama"));
    items.push(item("llama3.1:8b", "local", "", "free", "ollama\u{0}Ollama"));
    app.overlay =
        Overlay::Picker(Picker::new(PickKind::Model, t("Select model"), items, "↑↓ select · ←→ effort · ctrl+k context · enter apply · esc close"));
}

async fn model(film: &mut Film) {
    film.walk(
        async || {
            let mut app = app();
            models(&mut app);
            app
        },
        &["up", "down", "left", "right", "enter", "esc"],
        async |app, key| {
            let chosen = match &app.overlay {
                Overlay::Picker(p) => p.selected().map(|i| (i.key.clone(), i.group.clone())),
                // Any key opens the menu again.
                _ => {
                    if key != "enter" {
                        return false;
                    }
                    app.entries.truncate(1);
                    let (model, effort) = (app.status.model.clone(), app.status.effort.clone());
                    models(app);
                    if let Overlay::Picker(p) = &mut app.overlay {
                        p.sel = p.items.iter().position(|i| i.key == model).unwrap_or(0);
                    }
                    app.status.effort = effort;
                    return true;
                }
            };
            if key == "enter" {
                // Without going to the provider, which may need a key.
                app.overlay = Overlay::None;
                app.status.model = chosen.unwrap().0;
                app.entries.push(Entry::Notice(format!("Model: {}", app.status.model)));
            } else if key == "esc" {
                return false;
            } else {
                press(app, key).await;
            }
            true
        },
        |app| {
            let sel = if let Overlay::Picker(p) = &app.overlay { p.sel as i32 } else { -1 };
            // Which model is in use does not matter while another one is chosen.
            let model = if sel < 0 { app.status.model.as_str() } else { "" };
            format!("{sel} {} {model}", app.status.effort)
        },
        |app| if matches!(app.overlay, Overlay::None) { "hop" } else { "watch" },
    )
    .await;
}

/// The menu of commands, filtered by what the visitor types.
async fn command(film: &mut Film) {
    let names: Vec<String> = app().commands.iter().map(|c| format!("/{}", c.name)).collect();
    let leaf = ["/help", "/cost", "/yux", "/permissions", "/todos"];
    let letters: HashSet<String> = names.iter().flat_map(|n| n.chars().skip(1).map(|c| c.to_string())).collect();
    let mut letters: Vec<&str> = letters.iter().map(String::as_str).collect();
    letters.sort_unstable();
    let keys: Vec<&str> = ["up", "down", "back", "enter", "esc", "tab"].into_iter().chain(letters).collect();
    film.walk(
        async || {
            let mut app = app();
            app.status.cost = 0.42;
            app.input.insert_str("/");
            app
        },
        &keys,
        async |app, key| {
            let text = app.input.text();
            let open = text.starts_with('/') && matches!(app.overlay, Overlay::None);
            match key {
                _ if !open => {
                    if !matches!(key, "enter" | "esc") {
                        return false;
                    }
                    app.overlay = Overlay::None;
                    app.entries.truncate(1);
                    app.input.set("/");
                    app.suggest_sel = 0;
                }
                "esc" => return false,
                "tab" => {
                    let Some((name, _)) = app.suggestions().get(app.suggest_sel).cloned() else { return false };
                    app.input.set(&name);
                    app.suggest_sel = 0;
                }
                "enter" => {
                    let Some((name, _)) = app.suggestions().get(app.suggest_sel).cloned() else { return false };
                    if !leaf.contains(&name.as_str()) {
                        return false;
                    }
                    app.input.set(&name);
                    press(app, "enter").await;
                }
                "up" | "down" => {
                    if text.len() > 2 {
                        return false;
                    }
                    press(app, key).await;
                }
                "back" => {
                    if text.len() < 2 {
                        return false;
                    }
                    app.input.backspace();
                    app.suggest_sel = 0;
                }
                letter => {
                    let next = format!("{text}{letter}");
                    if !names.iter().any(|n| n.starts_with(&next)) {
                        return false;
                    }
                    press(app, letter).await;
                }
            }
            true
        },
        |app| {
            let over = if let Overlay::Text { title, .. } = &app.overlay { title.as_str() } else { "" };
            format!("{} {} {over} {}", app.input.text(), app.suggest_sel, app.entries.len())
        },
        |app| if app.input.is_empty() && matches!(app.overlay, Overlay::None) { "love" } else { "watch" },
    )
    .await;
}

/// The settings, where themes and palettes change for real.
async fn settings(film: &mut Film) {
    film.walk(
        async || {
            let mut app = app();
            chat(&mut app);
            app.overlay = Overlay::Settings(SettingsMenu { sel: 2, ..Default::default() });
            app
        },
        &["up", "down", "left", "right"],
        async |app, key| {
            let Overlay::Settings(m) = &app.overlay else { return false };
            if matches!(key, "left" | "right") && !matches!(m.sel, 1 | 2) {
                return false;
            }
            press(app, key).await;
            true
        },
        |app| {
            let sel = if let Overlay::Settings(m) = &app.overlay { m.sel } else { 0 };
            format!("{sel} {} {}", app.cfg.theme, app.cfg.palette)
        },
        |_| "idle",
    )
    .await;
}

fn chat(app: &mut App) {
    app.title = tr("Test fails on an empty line", "Тест падает на пустой строке").into();
    app.status.cost = 0.42;
    app.status.context = 48_300;
    app.entries.push(Entry::User { text: tr("the test fails on an empty line, fix it", "тест падает на пустой строке, исправь").into(), full: None });
    let mut d = nyxar_core::diff::diff(OLD, NEW, 2);
    for l in &mut d.lines {
        l.line_no = l.line_no.map(|n| n + 11);
    }
    for (name, summary, result, diff) in [
        ("edit_file", "src/parse.rs", "Updated src/parse.rs with 1 addition and 1 removal", Some(d)),
        ("bash", "cargo test", "test result: ok. 9 passed; 0 failed", None),
    ] {
        app.entries.push(Entry::Tool { id: name.into(), name: name.into(), summary: summary.into(), done: Some((true, result.into())), diff });
    }
    app.entries.push(Entry::Warning(tr("The budget is 80% used.", "Израсходовано 80% бюджета.").into()));
    app.entries.push(Entry::Assistant(done_text().into()));
}

/// One finished chat in every theme and palette; the "keys" are their names.
fn themes(film: &mut Film) {
    let mut all = Vec::new();
    for theme in ["mono_dark", "mono_light"] {
        for (palette, ..) in crate::theme::PALETTES {
            let mut app = app();
            chat(&mut app);
            app.cfg.theme = theme.into();
            app.cfg.palette = palette.into();
            app.theme = crate::theme::Theme::of(&app.cfg);
            all.push((format!("{}:{palette}", theme.trim_start_matches("mono_")), film.shoot(&mut app, "idle", None)));
        }
    }
    for &(_, from) in &all {
        for (name, to) in &all {
            film.key(from, name, *to);
        }
    }
}

fn limit(film: &mut Film) {
    let mut app = app();
    app.title = tr("Split the parser", "Разбить парсер").into();
    let mut reel = Reel::new(film);
    reel.note = Some(0);
    reel.typing(&mut app, tr("split parse.rs into modules", "разбей parse.rs на модули"));
    reel.send(&mut app);
    reel.think(&mut app, "", 700);
    reel.tool(&mut app, "read", "read_file", "src/parse.rs", "Read 912 lines", None, 700);
    reel.tool(&mut app, "write", "write_file", "src/parse/line.rs", "Wrote 310 lines", None, 800);
    app.on_msg(UiMsg::Agent(AgentEvent::Warning(
        tr("Too many requests, the provider asks to wait.", "Слишком много запросов, провайдер просит подождать.").into(),
    )));
    reel.mood = "limit";
    reel.note = Some(1);
    for left in (1..=8).rev() {
        for _ in 0..5 {
            app.waiting = Some(Instant::now() + Duration::from_millis(left * 1000 - 100));
            app.tick += 2;
            reel.cut(&mut app, 200);
        }
    }
    app.waiting = None;
    reel.note = Some(2);
    reel.tool(&mut app, "write", "write_file", "src/parse/block.rs", "Wrote 402 lines", None, 900);
    reel.tool(&mut app, "write", "write_file", "src/parse/error.rs", "Wrote 96 lines", None, 700);
    reel.answer(&mut app, tr("Split into three modules: `line`, `block` and `error`. The tests pass.", "Разбил на три модуля: `line`, `block` и `error`. Тесты проходят."));
    let end = reel.end(&mut app, "loop");
    film.key(end, "enter", 0);
}

/// Messages as they are kept in a session.
fn history() -> Vec<Value> {
    let turn = |ask: &str, id: &str, file: &str, result: &str, answer: &str| {
        vec![
            json!({ "role": "user", "content": [{ "type": "text", "text": ask }] }),
            json!({ "role": "assistant", "content": [{ "type": "tool_use", "id": id, "name": "edit_file", "input": { "path": file, "old_string": "a", "new_string": "b" } }] }),
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": result }] }),
            json!({ "role": "assistant", "content": [{ "type": "text", "text": answer }] }),
        ]
    };
    [
        turn(
            tr("add a --json flag", "добавь флаг --json"),
            "a",
            "src/main.rs",
            "Updated src/main.rs with 14 additions",
            tr("Added `--json`: the result is printed as one object.", "Добавил `--json`: результат печатается одним объектом."),
        ),
        turn(
            tr("cover it with tests", "покрой тестами"),
            "b",
            "tests/json.rs",
            "Updated tests/json.rs with 31 additions",
            tr("Three new tests, all pass.", "Три новых теста, все проходят."),
        ),
        turn(
            tr("now rewrite everything with macros", "теперь перепиши все на макросы"),
            "c",
            "src/lib.rs",
            "Updated src/lib.rs with 208 additions and 340 removals",
            tr("Rewrote the parser with macros. It got shorter, but harder to read.", "Переписал парсер на макросы. Стало короче, но читать труднее."),
        ),
    ]
    .concat()
}

async fn rewind(film: &mut Film) {
    film.walk(
        async || {
            let mut app = app();
            app.title = tr("The --json flag", "Флаг --json").into();
            let messages = history();
            app.rebuild_entries(&messages);
            let mut agent = app.agent.try_lock().unwrap();
            agent.checkpoints = [0, 4, 8]
                .iter()
                .map(|&i| Checkpoint {
                    message_index: i,
                    prompt: messages[i]["content"][0]["text"].as_str().unwrap().into(),
                    files: std::sync::Arc::new(vec![(PathBuf::from("a"), None); 3 - i / 4].into()),
                    before: None,
                })
                .collect();
            agent.messages = messages;
            drop(agent);
            app
        },
        &["esc", "up", "down", "enter"],
        async |app, key| {
            let picking = matches!(app.overlay, Overlay::Picker(_));
            let rewound = matches!(app.entries.last(), Some(Entry::Success(_)));
            if rewound || (!picking && key != "esc") {
                return false;
            }
            if key == "enter" {
                // Nothing on this disk is to be restored.
                for c in &mut app.agent.try_lock().unwrap().checkpoints {
                    c.files.lock().unwrap().clear();
                }
            }
            press(app, key).await;
            true
        },
        |app| {
            let sel = if let Overlay::Picker(p) = &app.overlay { p.sel as i32 } else { -1 };
            format!("{sel} {}", app.entries.len())
        },
        |app| match app.entries.last() {
            Some(Entry::Success(_)) => "done",
            _ => "idle",
        },
    )
    .await;
    // From every end back to the start.
    for n in 0..film.states.len() {
        if film.states[n].get("k").is_none() {
            film.key(n, "esc", 0);
        }
    }
}

async fn sessions(film: &mut Film) {
    let list = [
        (tr("The --json flag", "Флаг --json"), "~/code/parser", "main"),
        (tr("Dark theme for the site", "Темная тема для сайта"), "~/code/site", "theme"),
        (tr("Why is the build slow", "Почему сборка медленная"), "~/code/parser", "main"),
        (tr("Move to SQLite", "Переезд на SQLite"), "~/code/shop", "db"),
        (tr("Tests for payments", "Тесты для оплаты"), "~/code/shop", "main"),
        (tr("Flaky test in CI", "Нестабильный тест в CI"), "~/code/parser", "ci"),
        (tr("README in English", "README на английском"), "~/code/site", "main"),
    ];
    let make = async || {
        let app = app();
        // The newest one is listed first.
        for (i, (title, cwd, branch)) in list.iter().enumerate().rev() {
            let id = app.store.create_session(cwd, branch, "", "").unwrap();
            app.store.set_title(&id, title).unwrap();
            let messages = history();
            app.store.replace_messages(&id, &messages[..(4 * (1 + i % 3))]).unwrap();
            app.store.add_usage(&id, "", nyxar_store::Used { input: 21_000, output: 3_000, ..Default::default() }, 0.18 + i as f64 * 0.07).unwrap();
            // Times are kept to the millisecond.
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut app = app;
        app.input.set("/resume");
        press(&mut app, "enter").await;
        app
    };
    film.walk(
        make,
        &["up", "down", "enter", "esc"],
        async |app, key| {
            let picking = matches!(app.overlay, Overlay::Picker(_));
            match key {
                "enter" if !picking => return false,
                "esc" if picking => return false,
                "esc" => {
                    app.entries.truncate(1);
                    app.title.clear();
                    app.status.cost = 0.0;
                    app.input.set("/resume");
                    press(app, "enter").await;
                }
                _ if !picking => return false,
                _ => press(app, key).await,
            }
            true
        },
        |app| {
            if let Overlay::Picker(p) = &app.overlay { p.sel.to_string() } else { app.title.clone() }
        },
        |app| if matches!(app.overlay, Overlay::None) { "greet" } else { "watch" },
    )
    .await;
}

async fn attach(film: &mut Film) {
    let mut app = app();
    let mut reel = Reel::new(film);
    reel.note = Some(0);
    reel.typing(&mut app, tr("the button overlaps the menu ", "кнопка перекрывает меню "));
    reel.note = Some(1);
    let image = crate::attach::Image::from_rgba(1280, 720, vec![90; 1280 * 720 * 4]).unwrap();
    let chip = app.input.chips.add_image(image).unwrap();
    app.input.insert_chip(chip);
    reel.cut(&mut app, 1600);
    reel.typing(&mut app, tr("and the log ", "и лог "));
    reel.note = Some(2);
    app.paste(&"GET /menu 200\n".repeat(48)).await;
    reel.cut(&mut app, 1800);
    reel.send(&mut app);
    reel.note = Some(3);
    reel.think(&mut app, tr("The menu has no z-index of its own.", "У меню нет своего z-index."), 1100);
    reel.tool(
        &mut app,
        "write",
        "edit_file",
        "src/menu.css",
        "Updated src/menu.css with 1 addition and 1 removal",
        Some((".menu {\n  position: static;\n  padding: 8px;\n", ".menu {\n  position: relative; z-index: 10;\n  padding: 8px;\n", 6)),
        900,
    );
    reel.answer(
        &mut app,
        tr(
            "On the picture the button lies above the open menu. The menu now has a layer of its own, and the button stays below it.",
            "На снимке кнопка лежит поверх открытого меню. Теперь у меню свой слой, и кнопка остается под ним.",
        ),
    );
    let end = reel.end(&mut app, "done");
    film.key(end, "enter", 0);
}

fn plan(film: &mut Film) {
    let mut app = app();
    app.title = tr("Release 0.2", "Релиз 0.2").into();
    app.status.mode = PermissionMode::AcceptEdits;
    let steps = [
        (tr("Bump the version", "Поднять версию"), "write", "edit_file", "Cargo.toml", "Updated Cargo.toml with 1 addition and 1 removal"),
        (tr("Update the changelog", "Обновить список изменений"), "write", "edit_file", "CHANGELOG.md", "Updated CHANGELOG.md with 9 additions"),
        (tr("Run the tests", "Запустить тесты"), "work", "bash", "cargo test", "test result: ok. 12 passed; 0 failed"),
        (tr("Build the release", "Собрать релиз"), "work", "bash", "cargo build --release", "Finished in 41s"),
    ];
    let todos = |done: usize| {
        let list = steps.iter().enumerate().map(|(i, s)| {
            json!({ "content": s.0, "status": if i < done { "completed" } else if i == done { "in_progress" } else { "pending" } })
        });
        serde_json::from_value(Value::from(list.collect::<Vec<_>>())).unwrap()
    };
    let mut reel = Reel::new(film);
    reel.note = Some(0);
    reel.typing(&mut app, tr("prepare release 0.2", "подготовь релиз 0.2"));
    reel.send(&mut app);
    reel.think(&mut app, "", 800);
    reel.note = Some(1);
    for (i, (_, mood, tool, arg, result)) in steps.into_iter().enumerate() {
        app.on_msg(UiMsg::Agent(AgentEvent::Todos(todos(i))));
        reel.tool(&mut app, mood, tool, arg, result, None, 1300);
    }
    app.on_msg(UiMsg::Agent(AgentEvent::Todos(todos(steps.len()))));
    reel.note = Some(2);
    reel.answer(&mut app, tr("Release 0.2 is ready: the version is raised, the changelog is filled in, the build is in `target/release`.", "Релиз 0.2 готов: версия поднята, список изменений заполнен, сборка лежит в `target/release`."));
    let end = reel.end(&mut app, "party");
    film.key(end, "enter", 0);
}

#[tokio::test]
async fn films() {
    let Ok(only) = std::env::var("NYXAR_FILMS") else { return };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../site");
    for lang in ["ru", "en", "it"] {
        i18n::set_language(lang);
        for (size, name) in [((108, 30), "wide"), ((46, 32), "narrow")] {
            // "ru-wide" records only that part, so all four can run side by side.
            let part = format!("{lang}-{name}");
            if only != "1" && only != part {
                continue;
            }
            let dir = root.join("film").join(part);
            std::fs::create_dir_all(&dir).unwrap();
            for scene in ["fix", "model", "command", "settings", "themes", "limit", "rewind", "sessions", "attach", "plan"] {
                let mut film = Film::new(size);
                match scene {
                    "fix" => fix(&mut film).await,
                    "model" => model(&mut film).await,
                    "command" => command(&mut film).await,
                    "settings" => settings(&mut film).await,
                    "themes" => themes(&mut film),
                    "limit" => limit(&mut film),
                    "rewind" => rewind(&mut film).await,
                    "sessions" => sessions(&mut film).await,
                    "attach" => attach(&mut film).await,
                    _ => plan(&mut film),
                }
                println!("{lang} {name} {scene}: {} states, {} rows", film.states.len(), film.rows.len());
                std::fs::write(dir.join(format!("{scene}.json")), film.json()).unwrap();
            }
        }
    }
    i18n::set_language("en");
}
