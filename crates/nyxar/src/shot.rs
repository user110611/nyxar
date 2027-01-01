//! Renders real interface frames to SVG for the README.
//!
//! Run with `NYXAR_SCREENSHOTS=1 cargo test -p nyxar screenshots`; the
//! files go to `assets/`. The frames come from the same drawing code as the
//! app, with staged example content.

use std::fmt::Write;
use std::path::PathBuf;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use serde_json::json;

use crate::app::{App, Entry, Overlay, PermissionPrompt, PickItem, PickKind, Picker};
use crate::i18n::{self, tr};
use crate::pet::{self, Mood};
use nyxar_core::{MateState, PermissionMode, PermissionRequest};

const CW: f32 = 9.0;
const CH: f32 = 19.0;
const PAD: f32 = 22.0;
const BG: &str = "#0c0c0c";
const FG: &str = "#e5e5e5";

fn hex(c: Color, default: &str) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::White => "#ffffff".into(),
        Color::Black => "#000000".into(),
        _ => default.into(),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Turns a terminal buffer into an SVG image. Block characters become
/// rectangles so the logo and bars stay crisp in any font.
pub fn to_svg(buf: &Buffer) -> String {
    let w = buf.area.width as f32 * CW + PAD * 2.0;
    let h = buf.area.height as f32 * CH + PAD * 2.0;
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="'JetBrains Mono','Cascadia Mono','SF Mono',Menlo,Consolas,monospace" font-size="15">"#
    );
    let _ = write!(s, r#"<rect width="{w}" height="{h}" rx="12" fill="{BG}"/>"#);
    let mut text = String::new();
    for y in 0..buf.area.height {
        let py = PAD + y as f32 * CH;
        let mut x = 0;
        while x < buf.area.width {
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            let fg = hex(cell.fg, FG);
            let px = PAD + x as f32 * CW;
            let is_block = matches!(sym, "█" | "▀" | "▄" | "░");
            if cell.bg != Color::Reset && is_block {
                let _ = write!(s, r#"<rect x="{px}" y="{py}" width="{:.1}" height="{CH}" fill="{}"/>"#, CW + 0.3, hex(cell.bg, BG));
            }
            match sym {
                "█" => {
                    let _ = write!(s, r#"<rect x="{px}" y="{py}" width="{:.1}" height="{:.1}" fill="{fg}"/>"#, CW + 0.3, CH + 0.3);
                    x += 1;
                    continue;
                }
                "▀" | "▄" => {
                    let top = if sym == "▀" { py } else { py + CH / 2.0 };
                    let _ = write!(s, r#"<rect x="{px}" y="{top}" width="{:.1}" height="{:.1}" fill="{fg}"/>"#, CW + 0.3, CH / 2.0 + 0.3);
                    x += 1;
                    continue;
                }
                "░" => {
                    let _ = write!(s, r#"<rect x="{px}" y="{:.1}" width="{CW}" height="{:.1}" fill="{fg}" opacity="0.35"/>"#, py + 3.0, CH - 6.0);
                    x += 1;
                    continue;
                }
                _ => {}
            }
            // A run of cells with the same style becomes one text element.
            let mods = cell.modifier;
            let mut run = String::new();
            let start = x;
            while x < buf.area.width {
                let c = &buf[(x, y)];
                if c.fg != cell.fg || c.bg != cell.bg || c.modifier != mods || matches!(c.symbol(), "█" | "▀" | "▄" | "░") {
                    break;
                }
                run.push_str(c.symbol());
                x += 1;
            }
            if cell.bg != Color::Reset {
                let _ = write!(
                    s,
                    r#"<rect x="{px}" y="{py}" width="{:.1}" height="{CH}" fill="{}"/>"#,
                    (x - start) as f32 * CW + 0.3,
                    hex(cell.bg, BG)
                );
            }
            if run.trim().is_empty() {
                continue;
            }
            let mut attrs = format!(r#" fill="{fg}""#);
            if mods.contains(Modifier::BOLD) {
                attrs.push_str(r#" font-weight="700""#);
            }
            if mods.contains(Modifier::ITALIC) {
                attrs.push_str(r#" font-style="italic""#);
            }
            if mods.contains(Modifier::CROSSED_OUT) {
                attrs.push_str(r#" text-decoration="line-through""#);
            }
            let len = (x - start) as f32 * CW;
            let _ = write!(
                text,
                r#"<text x="{:.1}" y="{:.1}" textLength="{len:.1}" lengthAdjust="spacingAndGlyphs" xml:space="preserve"{attrs}>{}</text>"#,
                PAD + start as f32 * CW,
                py + CH * 0.74,
                esc(&run)
            );
        }
    }
    s.push_str(&text);
    s.push_str("</svg>\n");
    s
}

/// Yux in every mood, as one animated picture.
fn yux_svg() -> String {
    // Mood, caption, and how much of it to show, in milliseconds.
    let moods = [
        (Mood::Greet, "прилетает", 0, 2430),
        (Mood::Idle, "ждет", 5000, 7000),
        (Mood::Watch, "читает с вами", 0, 2610),
        (Mood::Think, "думает", 0, 3600),
        (Mood::Read, "ищет в файлах", 0, 3240),
        (Mood::Write, "правит файл", 0, 3240),
        (Mood::Work, "выполняет команду", 0, 2880),
        (Mood::Talk, "отвечает", 0, 1440),
        (Mood::Listen, "слушает", 0, 4320),
        (Mood::Ask, "просит разрешения", 0, 1620),
        (Mood::Done, "готово", 0, 2790),
        (Mood::Limit, "лимит", 0, 3600),
        (Mood::Fail, "ошибка", 0, 3060),
        (Mood::Love, "/yux", 0, 2160),
        (Mood::Loop, "облет", 0, 2880),
        (Mood::Dance, "танцует", 0, 3600),
        (Mood::Party, "праздник", 0, 3960),
        (Mood::Hunt, "ловит светлячка", 0, 5400),
        (Mood::Swing, "качается", 0, 2700),
        (Mood::Sleep, "спит", 0, 3600),
    ];
    const PX: usize = 7;
    let (tw, th) = (pet::W * PX + 42, pet::H * PX + 62);
    let (w, h) = (tw * 4 + 24, th * moods.len().div_ceil(4) + 16);
    let mut s = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="'JetBrains Mono','Cascadia Mono','SF Mono',Menlo,Consolas,monospace" font-size="13" shape-rendering="crispEdges"><rect width="{w}" height="{h}" rx="12" fill="{BG}"/>"#
    );
    let theme = crate::theme::Theme::dark();
    for (i, (mood, caption, from, len)) in moods.into_iter().enumerate() {
        let (x0, y0) = (12 + (i % 4) * tw + 21, 8 + (i / 4) * th + 22);
        let _ = write!(
            s,
            r##"<text x="{}" y="{}" text-anchor="middle" fill="#8a8a8a">{caption}</text>"##,
            x0 + pet::W * PX / 2,
            y0 + pet::H * PX + 24
        );
        // The same picture may come back; it is drawn once and shown again.
        let steps = len / 90;
        let mut frames: Vec<(pet::Frame, Vec<bool>)> = Vec::new();
        for n in 0..steps {
            let f = pet::frame(mood, from + n * 90);
            let at = frames.iter().position(|(g, _)| *g == f).unwrap_or_else(|| {
                frames.push((f, vec![false; steps as usize]));
                frames.len() - 1
            });
            frames[at].1[n as usize] = true;
        }
        for (f, shown) in &frames {
            let _ = write!(s, r#"<g transform="translate({x0} {y0})" visibility="{}">"#, if shown[0] { "visible" } else { "hidden" });
            let (mut values, mut times) = (String::new(), String::new());
            for (n, on) in shown.iter().enumerate().filter(|(n, on)| *n == 0 || shown[n - 1] != **on) {
                let sep = if n == 0 { "" } else { ";" };
                let _ = write!(values, "{sep}{}", if *on { "visible" } else { "hidden" });
                let _ = write!(times, "{sep}{:.4}", n as f32 / steps as f32);
            }
            let _ = write!(
                s,
                r#"<animate attributeName="visibility" calcMode="discrete" dur="{}ms" repeatCount="indefinite" values="{values}" keyTimes="{times}"/>"#,
                steps * 90
            );
            for (row, line) in f.lines(&theme).iter().enumerate() {
                let mut pixels = [[None; pet::W]; 2];
                for (x, cell) in line.spans.iter().enumerate() {
                    let st = cell.style;
                    [pixels[0][x], pixels[1][x]] = match cell.content.as_ref() {
                        " " => [None, None],
                        "▀" => [st.fg, st.bg],
                        "▄" => [None, st.fg],
                        "█" => [st.fg, st.fg],
                        z => {
                            let _ = write!(s, r##"<text x="{}" y="{}" fill="#8a8a8a">{z}</text>"##, x * PX, (row * 2 + 1) * PX + PX / 2);
                            [None, None]
                        }
                    };
                }
                for (half, line) in pixels.iter().enumerate() {
                    let mut x = 0;
                    for run in line.chunk_by(|a, b| a == b) {
                        if let Some(c) = run[0] {
                            let _ = write!(
                                s,
                                r#"<rect x="{}" y="{}" width="{}" height="{PX}" fill="{}"/>"#,
                                x * PX,
                                (row * 2 + half) * PX,
                                run.len() * PX,
                                hex(c, FG)
                            );
                        }
                        x += run.len();
                    }
                }
            }
            s.push_str("</g>");
        }
    }
    s.push_str("</svg>\n");
    s
}

/// Every frame of Yux for the website: the pictures, and for each mood the
/// order in which they follow each other, 90 ms apart.
fn yux_json() -> String {
    let moods = [
        ("greet", Mood::Greet, 2430),
        ("idle", Mood::Idle, 26_010),
        ("watch", Mood::Watch, 2610),
        ("sleep", Mood::Sleep, 3600),
        ("wake", Mood::Wake, 720),
        ("think", Mood::Think, 3600),
        ("work", Mood::Work, 2880),
        ("talk", Mood::Talk, 1440),
        ("listen", Mood::Listen, 4320),
        ("ask", Mood::Ask, 1620),
        ("done", Mood::Done, 2790),
        ("limit", Mood::Limit, 7200),
        ("fail", Mood::Fail, 5040),
        ("startle", Mood::Startle, 1170),
        ("love", Mood::Love, 2160),
        ("read", Mood::Read, 7560),
        ("write", Mood::Write, 3240),
        ("fetch", Mood::Fetch, 2160),
        ("loop", Mood::Loop, 2880),
        ("dance", Mood::Dance, 7200),
        ("party", Mood::Party, 7920),
        ("hunt", Mood::Hunt, 5400),
        ("swing", Mood::Swing, 4320),
        ("hop", Mood::Hop, 1080),
    ];
    let mut frames: Vec<String> = Vec::new();
    let mut number = |f: pet::Frame| {
        let code = f.code();
        frames.iter().position(|g| *g == code).unwrap_or_else(|| {
            frames.push(code);
            frames.len() - 1
        })
    };
    let mut order: serde_json::Map<String, serde_json::Value> = moods
        .into_iter()
        .map(|(name, mood, len)| (name.to_string(), (0..len / 90).map(|n| number(pet::frame(mood, n * 90))).collect()))
        .collect();
    order.insert("look".into(), pet::looks().into_iter().map(number).collect());
    json!({ "w": pet::W, "h": pet::H, "frames": frames, "moods": order }).to_string()
}

fn demo_app() -> App {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let store = nyxar_store::Store::open_in_memory().unwrap();
    let language = i18n::language().to_string();
    let cfg = nyxar_config::Config { providers: nyxar_config::builtin_providers(), language, ..Default::default() };
    let mut app = App::new(cfg, store, PathBuf::from("~/code/tokenizer"), tx);
    app.overlay = Overlay::None;
    app.theme = crate::theme::Theme::dark();
    app.pet.pose(Mood::Idle, 0);
    app.entries.retain(|e| matches!(e, Entry::Banner));
    app.branch = Some("main".into());
    app.title = tr("Fix off-by-one in lexer", "Ошибка на единицу в лексере").into();
    app.status.cost = 0.42;
    app.status.context = 48_300;
    app
}

fn user(text: &str) -> Entry {
    Entry::User { text: text.into(), full: None }
}

fn chat(app: &mut App) {
    app.entries.push(user(tr(
        "the lexer drops the last token when the input has no trailing newline, fix it and add a test",
        "лексер теряет последний токен, если в конце нет перевода строки, исправь и добавь тест",
    )));
    app.entries.push(Entry::Thinking("The loop condition probably stops one character early. Read the lexer first.".into()));
    app.entries.push(Entry::Tool {
        id: "1".into(),
        name: "grep".into(),
        summary: "\"fn next_token\" in src".into(),
        done: Some((true, "2 matches in 1 file".into())),
        diff: None,
    });
    app.entries.push(Entry::Tool {
        id: "2".into(),
        name: "read_file".into(),
        summary: "src/lexer.rs".into(),
        done: Some((true, "Read 184 lines".into())),
        diff: None,
    });
    let old = "    pub fn tokens(mut self) -> Vec<Token> {\n        let mut out = Vec::new();\n        while self.pos < self.src.len() - 1 {\n            out.push(self.next_token());\n        }\n        out\n";
    let new = "    pub fn tokens(mut self) -> Vec<Token> {\n        let mut out = Vec::new();\n        while self.pos < self.src.len() {\n            out.push(self.next_token());\n        }\n        out\n";
    let mut d = nyxar_core::diff::diff(old, new, 2);
    for l in &mut d.lines {
        l.line_no = l.line_no.map(|n| n + 41);
    }
    app.entries.push(Entry::Tool {
        id: "3".into(),
        name: "edit_file".into(),
        summary: "src/lexer.rs".into(),
        done: Some((true, "Updated src/lexer.rs with 1 addition and 1 removal".into())),
        diff: Some(d),
    });
    app.entries.push(Entry::Tool {
        id: "4".into(),
        name: "bash".into(),
        summary: "cargo test lexer".into(),
        done: Some((true, "test result: ok. 12 passed; 0 failed".into())),
        diff: None,
    });
    app.entries.push(Entry::Assistant(
        tr(
            "Fixed. The loop in `tokens()` stopped at `len() - 1`, so the last character never reached `next_token`. \
             Added **`lexes_input_without_newline`** to the tests; all 12 pass.",
            "Исправил. Цикл в `tokens()` останавливался на `len() - 1`, и последний символ не доходил до `next_token`. \
             Добавил тест **`lexes_input_without_newline`**, проходят все 12.",
        )
        .into(),
    ));
}

fn render(app: &mut App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| crate::ui::draw(f, app)).unwrap();
    to_svg(term.backend().buffer())
}

/// A throwaway frame for eyeballing the compact running state. Writes to the
/// scratchpad path in NYXAR_DEMO_OUT.
#[tokio::test]
async fn demo_running() {
    let Some(out) = std::env::var_os("NYXAR_DEMO_OUT") else { return };
    let mut app = demo_app();
    app.entries.push(user("rewrite the stub into a safe mock and add tests"));
    app.entries.push(Entry::Tool {
        id: "1".into(),
        name: "read_file".into(),
        summary: "src/mock.rs".into(),
        done: Some((true, "Read 60 lines".into())),
        diff: None,
    });
    app.entries.push(Entry::Thinking("The last thought should be the only one visible while working.".into()));
    app.todos = serde_json::from_value(json!([
        {"content": "Read the current stub", "status": "completed"},
        {"content": "Write the safe mock", "status": "in_progress"},
        {"content": "Add unit tests", "status": "pending"},
        {"content": "Run cargo test", "status": "pending"}
    ]))
    .unwrap();
    app.running = Some(tokio::spawn(std::future::pending::<()>()));
    app.thinking = true;
    app.input.insert_str("here is the log ");
    let blob = (1..=50).map(|i| format!("[20:57:{i:02}] progress line {i}")).collect::<Vec<_>>().join("\n");
    app.paste(&blob).await;
    app.input.insert_str("what do you make of it?");
    std::fs::write(PathBuf::from(out), render(&mut app, 104, 30)).unwrap();
}

/// Pictures for the README, and Yux for the website.
#[tokio::test]
async fn screenshots() {
    if std::env::var_os("NYXAR_SCREENSHOTS").is_none() {
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::write(root.join("assets/yux.svg"), yux_svg()).unwrap();
    std::fs::write(root.join("site/yux.json"), yux_json()).unwrap();
    pet::wear_hat(true);
    std::fs::write(root.join("site/yux-hat.json"), yux_json()).unwrap();
    pet::wear_hat(false);

    for (name, svg) in shots().await {
        if name != "limit" {
            std::fs::write(root.join(format!("assets/screenshot-{name}.svg")), svg).unwrap();
        }
    }
}

async fn shots() -> Vec<(&'static str, String)> {
    let mut out = Vec::new();

    // 1. A finished turn.
    let mut app = demo_app();
    chat(&mut app);
    out.push(("chat", render(&mut app, 104, 38)));

    // Speaking a prompt.
    let mut app = demo_app();
    app.pet.pose(Mood::Listen, 540);
    app.begin_dictation(std::time::Instant::now() - std::time::Duration::from_millis(4100));
    app.voice.levels.extend([0.2, 0.5, 0.8, 0.6, 0.9, 0.4, 0.7, 0.3]);
    app.input.hear(tr("fix the error in the lexer and add a test", "исправь ошибку в лексере и добавь тест"));
    out.push(("voice", render(&mut app, 104, 16)));

    // 2. The model picker.
    let mut app = demo_app();
    let mut items: Vec<PickItem> = nyxar_providers::anthropic_models("anthropic")
        .into_iter()
        .map(|m| PickItem {
            key: m.id.clone(),
            label: m.id.clone(),
            detail: format!("{:<16}{:<6}{}", m.note, m.context, m.tier),
            group: "anthropic\u{0}Anthropic".into(),
        })
        .collect();
    for (id, note) in [("qwen2.5-coder:32b", "local"), ("llama3.1:8b", "local")] {
        items.push(PickItem { key: id.into(), label: id.into(), detail: format!("{:<16}", tr(note, "локально")), group: "ollama\u{0}Local · Ollama".into() });
    }
    app.overlay = Overlay::Picker(Picker::new(
        PickKind::Model,
        i18n::t("Select model"),
        items,
        tr(
            "↑↓ select · ←→ effort · ctrl+k context · enter apply · esc close",
            "↑↓ выбор · ←→ размышление · ctrl+k контекст · enter применить · esc закрыть",
        ),
    ));
    out.push(("models", render(&mut app, 104, 30)));

    // 3. Attachments in the prompt, and the settings.
    let mut app = demo_app();
    app.input.insert_str(tr("the button overlaps the menu, see", "кнопка перекрывает меню, вот"));
    let image = crate::attach::Image::from_rgba(1280, 720, vec![90; 1280 * 720 * 4]).unwrap();
    let chip = app.input.chips.add_image(image).unwrap();
    app.input.insert_chip(chip);
    app.input.insert_str(tr("and the console log ", "и лог консоли "));
    app.paste(&"GET /menu 200\n".repeat(48)).await;
    app.input.insert_str(tr("what is wrong?", "что не так?"));
    out.push(("attach", render(&mut app, 104, 14)));

    let mut app = demo_app();
    app.config_path = Some("~/.config/nyxar/config.toml".into());
    app.overlay = Overlay::Settings(crate::app::SettingsMenu { sel: 3, ..Default::default() });
    out.push(("settings", render(&mut app, 104, 30)));

    let mut app = demo_app();
    app.overlay = Overlay::SignIn(crate::app::SignInBox {
        id: "openrouter".into(),
        label: "OpenRouter".into(),
        known: false,
        other: false,
        over: false,
        link: "https://openrouter.ai/auth?code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&key_label=nyxar".into(),
        here: true,
        pasted: String::new(),
        message: None,
        send: tokio::sync::mpsc::unbounded_channel().0,
    });
    out.push(("signin", render(&mut app, 104, 24)));

    // 4. A permission prompt while the agent works.
    let mut app = demo_app();
    app.status.mode = PermissionMode::Ask;
    app.entries.push(user(tr("release 0.2: bump the version, update the changelog, tag it", "выпусти 0.2: подними версию, обнови changelog, поставь тег")));
    app.entries.push(Entry::Tool {
        id: "1".into(),
        name: "edit_file".into(),
        summary: "Cargo.toml".into(),
        done: Some((true, "Updated Cargo.toml with 1 addition and 1 removal".into())),
        diff: None,
    });
    app.todos = serde_json::from_value(json!([
        {"content": "Bump version to 0.2.0", "status": "completed"},
        {"content": "Update CHANGELOG.md", "status": "completed"},
        {"content": "Create tag v0.2.0", "status": "in_progress"},
        {"content": "Push the tag", "status": "pending"}
    ]))
    .unwrap();
    app.running = Some(tokio::spawn(std::future::pending::<()>()));
    app.pet.pose(Mood::Ask, 0);
    let (reply, _r) = tokio::sync::oneshot::channel();
    app.overlay = Overlay::Permission(PermissionPrompt {
        req: PermissionRequest {
            who: None,
            tool: "bash".into(),
            summary: "git tag -a v0.2.0 -m \"nyxar 0.2.0\"".into(),
            detail: format!(
                "git tag -a v0.2.0 -m \"nyxar 0.2.0\"\n\n{}",
                tr("Creates an annotated tag on the current commit.", "Создает аннотированный тег на текущем коммите.")
            ),
            outside: None,
            reply,
        },
        sel: 0,
        note: None,
        scroll: 0,
    });
    out.push(("permission", render(&mut app, 104, 30)));

    // 5. A rate limit that nyxar waits out.
    let mut app = demo_app();
    app.entries.push(user(tr("split parser.rs into modules, keep the tests green", "разбей parser.rs на модули, тесты должны проходить")));
    app.entries.push(Entry::Tool {
        id: "1".into(),
        name: "read_file".into(),
        summary: "src/parser.rs".into(),
        done: Some((true, "Read 912 lines".into())),
        diff: None,
    });
    app.entries.push(Entry::Warning(tr("Too many requests, the provider asks to wait.", "Слишком много запросов, провайдер просит подождать.").into()));
    app.running = Some(tokio::spawn(std::future::pending::<()>()));
    app.waiting = Some(std::time::Instant::now() + std::time::Duration::from_millis(41_900));
    app.pet.pose(Mood::Limit, 0);
    out.push(("limit", render(&mut app, 104, 26)));

    // 6. Several models on one task.
    let mut app = demo_app();
    app.title = tr("Export to CSV", "Экспорт в CSV").into();
    team(&mut app);
    out.push(("team", render(&mut app, 104, 26)));

    // 7. A side chat while the work goes on.
    let mut app = demo_app();
    btw(&mut app);
    out.push(("btw", render(&mut app, 124, 30)));
    out
}

fn btw(app: &mut App) {
    chat(app);
    app.entries.pop();
    app.todos = serde_json::from_value(json!([
        {"content": tr("Fix the loop", "Исправить цикл"), "status": "completed"},
        {"content": tr("Check the other lexers", "Проверить остальные лексеры"), "status": "in_progress"}
    ]))
    .unwrap();
    app.running = Some(tokio::spawn(std::future::pending::<()>()));
    app.pet.pose(Mood::Work, 0);
    let read = Entry::Tool { id: "1".into(), name: "read_file".into(), summary: "src/lexer.rs".into(), done: Some((true, "Read 184 lines".into())), diff: None };
    let first = tr(
        "`len()` counts bytes, and the loop stopped one short of the end. With a newline at the end nobody noticed.",
        "`len()` считает байты, и цикл не доходил до конца на один. С переводом строки в конце этого никто не замечал.",
    );
    app.stage_aside(tr("why did it break only without a newline?", "а почему ломалось только без перевода строки?"), vec![read, Entry::Assistant(first.into())]);
    let second = tr("No, `Token` stays as it is. Only **`tokens()`** changes.", "Нет, `Token` остается прежним. Меняется только **`tokens()`**.");
    app.stage_aside(tr("does the public API change?", "публичный API меняется?"), vec![Entry::Assistant(second.into())]);
}

fn team(app: &mut App) {
    app.entries.push(user(tr("/team add an export to CSV with tests and a page in the docs", "/team добавь экспорт в CSV, с тестами и страницей в документации")));
    app.entries.push(Entry::Assistant(
        tr(
            "The work splits into three: I write the export itself, the others take the tests and the docs.",
            "Задача делится на три части: сам экспорт пишу я, тесты и документацию берут остальные.",
        )
        .into(),
    ));
    let mate = |name: &str, task: &str, calls, tokens| MateState { name: name.into(), task: task.into(), calls, tokens, ..Default::default() };
    let mut tests = mate("gpt-5.1", tr("tests for the export", "тесты для экспорта"), 9, 61_000);
    tests.now = Some(("bash".into(), "cargo test export".into()));
    let mut docs = mate("gemini-2.5-pro", tr("page in the docs", "страница в документации"), 6, 38_000);
    docs.done = Some(true);
    docs.edits.push(("docs/export.md".into(), nyxar_core::diff::diff("", &"line\n".repeat(42), 0)));
    let mut review = mate("claude-sonnet-5-5", tr("quotes and commas in the fields", "кавычки и запятые в полях"), 4, 27_000);
    review.now = Some(("read_file".into(), "src/export.rs".into()));
    review.cost = 0.06;
    app.entries.push(Entry::Team { id: "1".into(), mates: vec![tests, docs, review] });
    app.running = Some(tokio::spawn(std::future::pending::<()>()));
    app.pet.pose(Mood::Work, 0);
}
