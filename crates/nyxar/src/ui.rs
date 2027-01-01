//! Drawing the interface.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use nyxar_core::{AGENTS_TOOL, MateState, TEAM_TOOL, context_window};
use nyxar_core::diff::{DiffKind, DiffSummary};

use crate::app::{App, Entry, Overlay, PickKind, Update, display_name, team_id};
use crate::card::Card;
use crate::dictate::{LEVELS, Phase};
use crate::i18n::{msg, plural, t, tr};
use crate::keys::VOICE;
use crate::pet;
use crate::settings::{self, Kind};
use crate::text::{Join, edge, ellipsize, markdown, tokens, wrap_plain};
use crate::theme::{SPINNER, logo};

pub fn draw(f: &mut Frame, app: &mut App) {
    let full = f.area();
    let [body, status_area] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(full);
    let (main, side) = split(app, body);
    app.side.area = side.unwrap_or_default();
    app.pet.visible = false;
    if let Some(area) = main {
        draw_chat(f, app, area);
    }
    if let Some(area) = side {
        draw_side(f, app, area, main);
    }
    f.render_widget(Paragraph::new(status_line(app, full.width as usize)), status_area);

    match &app.overlay {
        Overlay::None => {}
        // The question belongs to the main chat, and typing goes on in the other.
        Overlay::Permission(_) => {
            if let Some(a) = main {
                draw_permission(f, app, Rect { height: a.height + 1, ..a }.intersection(full));
            }
        }
        Overlay::Picker(_) => draw_picker(f, app, full),
        Overlay::Login(_) => draw_login(f, app, full),
        Overlay::SignIn(_) => draw_sign_in(f, app, full),
        Overlay::Text { .. } => draw_text(f, app, full),
        Overlay::Settings(_) => draw_settings(f, app, full),
        Overlay::VoiceOffer(_) => draw_voice_offer(f, app, full),
        Overlay::Rebind(_) => draw_rebind(f, app, full),
    }
}

/// Where the main chat and the side chat go: next to each other, one below the
/// other in a narrow window, and in a tiny one only the one with the keys.
fn split(app: &App, area: Rect) -> (Option<Rect>, Option<Rect>) {
    if !app.side.open {
        return (Some(area), None);
    }
    let parts = if area.width >= 80 {
        let side = (area.width * 2 / 5).clamp(38, 80);
        Layout::horizontal([Constraint::Min(0), Constraint::Length(side)]).split(area)
    } else if area.height >= 24 {
        Layout::vertical([Constraint::Min(0), Constraint::Length(area.height / 2)]).split(area)
    } else if app.side.focus {
        return (None, Some(area));
    } else {
        return (Some(area), None);
    };
    (Some(parts[0]), Some(parts[1]))
}

fn draw_side(f: &mut Frame, app: &mut App, area: Rect, main: Option<Rect>) {
    let th = app.theme;
    let line = th.s(th.border);
    let beside = main.is_some_and(|m| m.x < area.x);
    let block = Block::default().borders(if beside { Borders::LEFT } else { Borders::NONE }).border_style(line);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [head, rest] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);

    let (hint, style) = match app.overlay {
        Overlay::Permission(_) if app.side.focus => (tr("⚠ nyxar has a question · tab", "⚠ nyxar спрашивает · tab"), th.warn()),
        _ if app.side.focus => (tr("tab: main chat · esc: close", "tab: главный чат · esc: закрыть"), th.faint()),
        _ => (tr("tab: over here", "tab: перейти сюда"), th.faint()),
    };
    let hint = ellipsize(hint, (head.width as usize).saturating_sub(8));
    let gap = (head.width as usize).saturating_sub(hint.width() + 7);
    let mut spans = vec![Span::raw(" ")];
    spans.extend(if app.side.focus { th.gradient("btw") } else { vec![Span::styled("btw", th.dim())] });
    spans.extend([Span::styled(format!(" {} ", "─".repeat(gap)), line), Span::styled(hint, style)]);
    f.render_widget(Paragraph::new(Line::from(spans)), head);

    app.swap_side();
    draw_chat(f, app, rest);
    if app.entries.is_empty() {
        let lines = wrap_plain(App::side_hint(), th.faint(), (rest.width as usize).saturating_sub(4), vec![Span::raw("  ")], vec![Span::raw("  ")]);
        let place = Rect { y: rest.y + 1, height: rest.height.saturating_sub(5), ..rest };
        f.render_widget(Paragraph::new(lines), place.intersection(rest));
    }
    app.swap_side();
}

/// One chat: what was said, the busy line and the prompt.
fn draw_chat(f: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let width = area.width as usize;
    let here = app.side.here;
    let focus = app.side.focus == here;

    // Yux sits to the right of the prompt if there is room.
    let min_w = if app.side.open { 60 } else { 76 };
    let with_pet = app.cfg.pet && !here && area.width >= min_w && area.height >= 13;
    if !here {
        app.pet.visible = with_pet;
    }
    let pet_w = if with_pet { pet::W as u16 + 1 } else { 0 };

    // Input box height grows with the text, up to 10 rows.
    let inner_w = width.saturating_sub(6 + pet_w as usize).max(10);
    let (in_lines, cursor) = app.input.view(inner_w);
    let input_h = (in_lines.len().clamp(1, 10) + 2) as u16;
    let suggestions = if focus { app.suggestions() } else { vec![] };
    let sugg_h = suggestions.len().min(8) as u16;
    let todo_h = if !here && app.is_running() && !app.todos.is_empty() {
        if app.expand { app.todos.len().min(8) as u16 } else { 1 }
    } else {
        0
    };
    // Yux is one row taller than the prompt, so the row stays free for the bat.
    let busy_h = if app.is_running() || with_pet { 1 } else { 0 };

    let card_h = lay_out_card(app, width).min((area.height as usize * 2 / 5).clamp(3, 18)) as u16;
    let card_h = if card_h > 0 { card_h + 2 } else { 0 };

    let [chat_area, card_area, todo_area, busy_area, input_area, sugg_area] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(card_h),
        Constraint::Length(todo_h),
        Constraint::Length(busy_h),
        Constraint::Length(input_h),
        Constraint::Length(sugg_h),
    ])
    .areas(area);
    let input_area = Rect { width: input_area.width - pet_w, ..input_area };
    let busy_area = Rect { width: busy_area.width - pet_w, ..busy_area };
    let pet_h = pet::H as u16 / 2;
    let pet_area = Rect { x: input_area.right() + 1, y: input_area.bottom().saturating_sub(pet_h), width: pet_w.saturating_sub(1), height: pet_h };

    // ----- transcript -----
    // Away from the end, the text on screen stays where it is, whatever is
    // added, unfolded or wrapped anew.
    let top = app.cache.locate(app.cache.total().saturating_sub(app.height + app.scroll));
    let had = app.cache.total() > 0;
    let total = lay_out(app, chat_area.width as usize);
    let h = chat_area.height as usize;
    app.height = h;
    app.sel.laid_out(total, chat_area.width as usize, app.expand);
    if had && (app.scroll > 0 || app.sel.is_held()) {
        app.scroll = total.saturating_sub(h + app.cache.position(top));
    }
    app.scroll = app.scroll.min(total.saturating_sub(h));
    let start = total.saturating_sub(h + app.scroll);
    let visible = app.cache.slice(start, h);
    // Anchor to the bottom like a terminal.
    let pad = h.saturating_sub(visible.len());
    let chat_rect = Rect { y: chat_area.y + pad as u16, height: (visible.len() as u16).min(chat_area.height), ..chat_area };
    f.render_widget(Paragraph::new(visible), chat_rect);
    app.sel.placed(chat_rect, start, &app.cache);
    for row in 0..chat_rect.height {
        if let Some((a, b)) = app.sel.columns(start + row as usize, &app.cache) {
            let r = Rect { x: chat_rect.x + a as u16, y: chat_rect.y + row, width: (b - a) as u16, height: 1 };
            f.buffer_mut().set_style(r.intersection(chat_rect), th.selected());
        }
    }
    if app.sel.has_note() {
        let label = Span::styled(tr(" ✓ copied ", " ✓ скопировано "), th.ok());
        let w = label.width() as u16;
        let r = Rect { x: chat_area.right().saturating_sub(w + 1), y: chat_area.bottom().saturating_sub(1), width: w, height: 1 };
        f.render_widget(Clear, r.intersection(area));
        f.render_widget(Paragraph::new(label), r.intersection(area));
    } else if app.scroll > 0 {
        let label = format!(" ↓ {} more · end ", app.scroll);
        let w = label.width() as u16;
        let r = Rect { x: chat_area.right().saturating_sub(w + 1), y: chat_area.bottom().saturating_sub(1), width: w, height: 1 };
        f.render_widget(Paragraph::new(Span::styled(label, th.selected())), r);
    }

    draw_card(f, app, card_area);

    // ----- todos -----
    if todo_h > 0 {
        let done = app.todos.iter().filter(|t| t.status == "completed").count();
        let total = app.todos.len();
        if app.expand {
            let lines: Vec<Line> = app
                .todos
                .iter()
                .take(8)
                .map(|td| {
                    let (mark, style) = match td.status.as_str() {
                        "completed" => ("✓", th.faint().add_modifier(Modifier::CROSSED_OUT)),
                        "in_progress" => ("▶", th.bold()),
                        _ => ("□", th.dim()),
                    };
                    let sign = th.marked(mark).unwrap_or(style);
                    Line::from(vec![Span::styled(format!("  {mark} "), sign), Span::styled(td.content.clone(), style)])
                })
                .collect();
            f.render_widget(Paragraph::new(lines), todo_area);
        } else {
            // One compact line: the task in progress and the count.
            let current = app
                .todos
                .iter()
                .find(|t| t.status == "in_progress")
                .or_else(|| app.todos.iter().find(|t| t.status != "completed"));
            let label = current.map(|t| t.content.clone()).unwrap_or_default();
            let line = Line::from(vec![
                Span::styled("  ▶ ", th.bold()),
                Span::styled(ellipsize(&label, (chat_area.width as usize).saturating_sub(16)), th.text()),
                Span::styled(format!("  {done}/{total}"), if done > 0 { th.ok() } else { th.faint() }),
                Span::styled(app.keys.shown(" · ctrl+t"), th.faint()),
            ]);
            f.render_widget(Paragraph::new(line), todo_area);
        }
    }

    // ----- busy line -----
    if app.is_running() {
        let secs = app.turn_started.elapsed().as_secs();
        let word = match &app.streaming_tool {
            Some(n) => format!("{} {}", t("Working"), display_name(n)),
            None if app.thinking => t("Thinking").to_string(),
            None => t("Working").to_string(),
        };
        let word = match app.wait_left() {
            Some(s) => tr("Limit reached, trying again in {s}s", "Лимит, повтор через {s} с").replace("{s}", &s.to_string()),
            None => word,
        };
        let phase = (app.tick % 30) as f32 / 30.0;
        let mut spans = vec![Span::styled(format!(" {} ", SPINNER[(app.tick as usize) % SPINNER.len()]), th.bold())];
        spans.extend(th.shimmer(&format!("{word}…"), phase));
        let mut extra = format!("  {secs}s · {}", t("esc to interrupt"));
        if !app.queue.is_empty() {
            extra.push_str(&format!(" · {} {}", app.queue.len(), t("queued")));
        }
        spans.push(Span::styled(extra, th.faint()));
        f.render_widget(Paragraph::new(Line::from(spans)), busy_area);
    }

    // ----- input -----
    let border_style = if !focus {
        th.faint()
    } else if app.status.mode == nyxar_core::PermissionMode::Plan { th.s(th.dim) } else { th.s(th.border) };
    let mut block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(border_style);
    // The button to speak and, to the right of it, its key.
    let room = (input_area.width as usize).saturating_sub(3);
    let button = if focus && app.cfg.voice { voice_button(app, room) } else { vec![] };
    let button_w: usize = button.iter().map(|s| s.content.width()).sum();
    if focus {
        app.voice.button = Rect { x: input_area.x + 2, y: input_area.bottom().saturating_sub(1), width: button_w as u16, height: 1 };
    }
    if button_w > 0 {
        block = block.title_bottom(Line::from([vec![Span::styled("─", border_style)], button].concat()));
    }
    let hint = tr(" ▣ ctrl+v: attach the image you copied ", " ▣ ctrl+v: прикрепить скопированную картинку ");
    if app.clip_image && focus && button_w + hint.width() < room {
        block = block.title_bottom(Line::from(Span::styled(hint, th.text())).right_aligned());
    } else if in_lines.len() > 10 {
        block = block.title_bottom(Line::from(Span::styled(format!(" {}/{} ", cursor.0 + 1, in_lines.len()), th.dim())).right_aligned());
    }
    let update = match &app.update {
        Update::None => String::new(),
        Update::Available(v) => format!(" ↑ nyxar {v} · /update "),
        Update::Loading(v, _) if v.is_empty() => tr(" ↑ looking for a new version ", " ↑ ищу новую версию ").into(),
        Update::Loading(v, percent) => format!(" ↑ nyxar {v} · {percent}% "),
        Update::Installed(v) => format!(" ↑ nyxar {v} · /update {} ", tr("restarts", "перезапустит")),
    };
    if !update.is_empty() && !here {
        let style = if matches!(app.update, Update::Loading(..)) { th.text() } else { th.ok() };
        block = block.title_top(Line::from(Span::styled(update, style)).right_aligned());
    }
    let inner = block.inner(input_area);
    f.render_widget(block, input_area);
    let scroll_rows = cursor.0.saturating_sub((inner.height as usize).saturating_sub(1));
    let mut rows: Vec<Line> = Vec::new();
    if app.input.is_empty() {
        let ask = match () {
            _ if here => tr("Ask on the side", "Спросить сбоку"),
            _ if !focus => tr("tab: over here", "tab: перейти сюда"),
            _ => t("Ask nyxar anything · / commands · @ files · ! shell"),
        };
        rows.push(Line::from(vec![Span::styled("› ", if focus { th.bold() } else { th.faint() }), Span::styled(ask, th.faint())]));
    } else {
        let text = app.input.text();
        let shell = text.starts_with('!') && !here;
        for (i, l) in in_lines.iter().enumerate().skip(scroll_rows).take(inner.height as usize) {
            let prefix = if i == 0 { if shell { "! " } else { "› " } } else { "  " };
            let mut spans = vec![Span::styled(prefix, th.bold())];
            spans.extend(l.segs.iter().map(|s| Span::styled(s.text.clone(), if s.chip { th.selected() } else { th.text() })));
            rows.push(Line::from(spans));
        }
    }
    f.render_widget(Paragraph::new(rows), inner);
    if focus && matches!(app.overlay, Overlay::None) {
        f.set_cursor_position(Position {
            x: inner.x + 2 + cursor.1 as u16,
            y: inner.y + (cursor.0 - scroll_rows) as u16,
        });
    }

    if !here {
        app.pet.area = pet_area;
    }
    if with_pet {
        f.render_widget(Paragraph::new(app.pet.frame().lines(&th)), pet_area);
    }

    // ----- suggestions -----
    if sugg_h > 0 {
        let sel = app.suggest_sel.min(suggestions.len() - 1);
        let first = (sel + 1).saturating_sub(sugg_h as usize);
        let lines: Vec<Line> = suggestions
            .iter()
            .enumerate()
            .skip(first)
            .take(sugg_h as usize)
            .map(|(i, (v, d))| {
                let style = if i == sel { th.bold() } else { th.dim() };
                let mark = if i == sel { "  ▸ " } else { "    " };
                Line::from(vec![
                    Span::styled(mark, th.bold()),
                    Span::styled(format!("{:<18}", v), style),
                    Span::styled(d.clone(), th.faint()),
                ])
            })
            .collect();
        f.render_widget(Paragraph::new(lines), sugg_area);
    }

}

/// The button that starts and ends voice input, with its key. While someone
/// speaks it shows for how long and how loud.
fn voice_button(app: &App, room: usize) -> Vec<Span<'static>> {
    let th = app.theme;
    let key = app.keys.name(VOICE);
    let word = tr("Voice", "Голос");
    let label = |s: String| Span::styled(s, th.bold());
    let faint = |s: String| Span::styled(s, th.faint());
    // The longest form that fits.
    let forms = match &app.voice.phase {
        Phase::Off => match app.voice.note() {
            Some(n) => vec![vec![label(format!(" ◉ {word}: ")), Span::styled(format!("{n} "), th.warn())]],
            None => vec![vec![label(format!(" ◉ {word} ")), faint(format!(" {key} "))], vec![label(" ◉ ".into()), faint(format!("{key} "))]],
        },
        Phase::Fetching(percent) => vec![vec![label(format!(" ↓ {word} ")), Span::styled(format!(" {percent}% "), th.text())]],
        Phase::Writing => vec![vec![label(format!(" {} {} ", SPINNER[(app.voice_clock() / 90) as usize % SPINNER.len()], tr("Writing it down…", "Записываю…")))]],
        Phase::Listening(h) => {
            let ms = app.voice_clock();
            let dot = if ms % 1000 < 600 { " ● " } else { " ○ " };
            let bars: String = std::iter::repeat_n(0.0, LEVELS - app.voice.levels.len().min(LEVELS)).chain(app.voice.levels.iter().copied()).map(|l| ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][(l * 7.0).round() as usize]).collect();
            let time = format!("{}:{:02} ", ms / 60_000, ms / 1000 % 60);
            let end = if h.is_tapped() { format!("{key}: {}", tr("done", "готово")) } else { format!("{}: {key}", tr("let go when done", "отпустите в конце")) };
            let short = vec![Span::styled(dot, th.err()), Span::styled(time, th.text()), Span::styled(format!("{bars} "), th.ok())];
            let mid = [short.clone(), vec![faint(format!(" {end} "))]].concat();
            let long = [mid.clone(), vec![faint(tr("· enter: send · esc: cancel ", "· enter: отправить · esc: отмена ").into())]].concat();
            vec![long, mid, short]
        }
    };
    forms.into_iter().find(|f| f.iter().map(|s| s.content.width()).sum::<usize>() <= room).unwrap_or_default()
}

/// A price, down to hundredths of a cent if there is room for them.
fn price(usd: f64, width: usize) -> String {
    if width >= 100 { format!("${usd:.4}") } else { format!("${usd:.2}") }
}

fn status_line(app: &App, width: usize) -> Line<'static> {
    let th = app.theme;
    let s = &app.status;
    let cwd = app.cwd.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let effort = Span::styled(format!(" · {}", s.effort), th.faint());
    // What stands beside the model, the least needed last.
    let mut beside = vec![Span::styled(format!("  {cwd}"), th.dim())];
    if let Some(b) = &app.branch {
        beside.push(Span::styled(format!(" ⎇ {b}"), th.faint()));
    }
    if !app.title.is_empty() {
        beside.push(Span::styled(format!("  {}", ellipsize(&app.title, 30)), th.faint()));
    }
    let window = context_window(&s.provider, &s.model);
    let frac = s.context as f64 / window as f64;
    let mut right: Vec<Span<'static>> = Vec::new();
    let mode = match s.mode {
        nyxar_core::PermissionMode::Ask => None,
        m => Some(m.label()),
    };
    if let Some(m) = mode {
        // Nothing asks before it runs in this mode, so it stands out.
        let style = match s.mode {
            nyxar_core::PermissionMode::Bypass if !th.plain => th.selected().bg(th.warn),
            _ => th.selected(),
        };
        right.push(Span::styled(format!(" {m} "), style));
        right.push(Span::raw(" "));
    }
    // At the second mark the conversation is compacted.
    let full = th.limit(frac, 0.7, nyxar_core::full_at(window) as f64 / window as f64);
    let bar = right.len();
    right.extend(th.bar(frac, 8, full));
    let bar = bar..right.len();
    right.push(Span::styled(format!(" {}", tokens(s.context)), full.unwrap_or(th.dim())));
    if width >= 100 {
        right.push(Span::styled(format!("/{}", crate::text::window(window)), th.faint()));
    }
    // The price is for all requests together, each with the whole conversation
    // in it, and not for the context beside it.
    let all = s.tokens_in + s.tokens_out;
    if width >= 100 && all > s.context {
        right.push(Span::styled(format!("  {} {}", tr("total", "всего"), tokens(all)), th.faint()));
    }
    let spent = app.cfg.budget_usd.and_then(|b| th.limit(s.cost / b, 0.8, 1.0));
    let plan = app.cfg.provider_entry(&s.provider).is_some_and(|e| e.kind == nyxar_config::ProviderKind::ChatGpt);
    if plan {
        right.push(Span::styled(format!("  {}", if width >= 100 { tr("Using ChatGPT plan", "Подписка ChatGPT") } else { "ChatGPT" }), th.dim()));
    }
    // What was paid before the plan stays in sight.
    if plan && s.cost == 0.0 {
        right.push(Span::raw(" "));
    } else {
        right.push(Span::styled(format!("  {} ", price(s.cost, width)), spent.unwrap_or(th.text())));
    }
    let wide = |v: &[Span]| v.iter().map(|s| s.content.width()).sum::<usize>();
    // The model stays in sight: everything else on the left makes room for it.
    let mut room = width.saturating_sub(wide(&right) + 1);
    let short = s.model.rsplit('/').next().unwrap_or(&s.model);
    let left_for = |model: &str, room: usize| {
        let mut left = vec![Span::raw(" ")];
        left.extend(th.gradient("nyxar"));
        left.push(Span::styled(format!("  {model}"), th.text()));
        left.push(effort.clone());
        (wide(&left) <= room).then_some(left)
    };
    let mut left = match left_for(&s.model, room).or_else(|| left_for(short, room)) {
        Some(left) => left,
        None => {
            if short.width() + 1 > room {
                room += wide(&right[bar.clone()]);
                right.drain(bar);
            }
            let name = Span::styled(format!(" {}", ellipsize(short, room.saturating_sub(1).max(8))), th.text());
            let mut left = vec![name, effort];
            if wide(&left) > room {
                left.pop();
            }
            left
        }
    };
    for part in beside {
        if wide(&left) + part.content.width() > room {
            break;
        }
        left.push(part);
    }
    left.push(Span::raw(" ".repeat(width.saturating_sub(wide(&left) + wide(&right)))));
    left.extend(right);
    Line::from(left)
}

/// Lays out the window of a command. Returns how many lines it has.
fn lay_out_card(app: &mut App, width: usize) -> usize {
    let Some(mut card) = app.card.take() else { return 0 };
    let expand = std::mem::replace(&mut app.expand, true);
    std::mem::swap(&mut app.entries, &mut card.entries);
    std::mem::swap(&mut app.cache, &mut card.cache);
    let total = lay_out(app, width.saturating_sub(2));
    std::mem::swap(&mut app.entries, &mut card.entries);
    std::mem::swap(&mut app.cache, &mut card.cache);
    app.expand = expand;
    let n = total - card_top(&card, total);
    app.card = Some(card);
    n.max(1)
}

/// The lines at the top that the title of the window says already.
fn card_top(card: &Card, total: usize) -> usize {
    let skip = match card.entries.first() {
        Some(Entry::Shell { .. }) if card.title.starts_with('!') => 2,
        Some(Entry::Notice(_) | Entry::Success(_)) => 0,
        _ => 1,
    };
    skip.min(total)
}

fn draw_card(f: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let tick = app.tick;
    let Some(card) = &mut app.card else { return };
    card.area = area;
    let (mark, style) = match card.entries.last() {
        _ if card.is_busy() => (SPINNER[tick as usize % SPINNER.len()], th.bold()),
        Some(Entry::Error(_) | Entry::Shell { output: Some((false, _)), .. }) => ("✗", th.err()),
        Some(Entry::Warning(_)) => ("⚠", th.warn()),
        Some(Entry::Success(_) | Entry::Shell { .. }) => ("✓", th.ok()),
        _ => ("※", th.dim()),
    };
    let title = ellipsize(&card.title.replace(['\n', '\t'], " "), (area.width as usize).saturating_sub(8));
    let title = Line::from(vec![Span::styled(format!(" {mark} "), style), Span::styled(format!("{title} "), th.bold())]);
    let total = card.cache.total();
    let top = card_top(card, total);
    let h = area.height.saturating_sub(2) as usize;
    card.cut = total - top > h;
    card.scroll = card.scroll.min((total - top).saturating_sub(h));
    let mut hint = tr("esc: close", "esc: закрыть").to_string();
    if card.cut {
        let (from, to) = (card.scroll + 1, card.scroll + h);
        hint = format!("{from}–{to} / {} · {} · {hint}", total - top, tr("pgup/pgdn: scroll", "pgup/pgdn: листать"));
    }
    let hint = ellipsize(&hint, (area.width as usize).saturating_sub(6));
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(th.s(th.dim))
        .title(title)
        .title_bottom(Line::from(Span::styled(format!(" {hint} "), th.faint())).right_aligned());
    let inner = block.inner(area);
    f.render_widget(block, area);
    let mut lines = card.cache.slice(top + card.scroll, h);
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(format!("  {}", tr("(no output)", "(вывода нет)")), th.faint())));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// The transcript as lines, entry by entry, each with a key for what it shows.
#[derive(Default)]
pub struct Cache(Vec<(u64, Vec<Line<'static>>)>);

impl Cache {
    /// The entry that holds line `n`, and which line of it that is.
    pub fn locate(&self, mut n: usize) -> (usize, usize) {
        for (i, (_, lines)) in self.0.iter().enumerate() {
            if n < lines.len() {
                return (i, n);
            }
            n -= lines.len();
        }
        (self.0.len(), 0)
    }

    pub fn entry(&self, i: usize) -> &[Line<'static>] {
        self.0.get(i).map_or(&[], |(_, lines)| lines)
    }

    pub fn total(&self) -> usize {
        self.0.iter().map(|(_, lines)| lines.len()).sum()
    }

    /// The line that `locate` found, after entries may have changed.
    fn position(&self, (entry, line): (usize, usize)) -> usize {
        let before: usize = self.0.iter().take(entry).map(|(_, lines)| lines.len()).sum();
        before + self.0.get(entry).map_or(0, |(_, lines)| line.min(lines.len().saturating_sub(1)))
    }

    /// `n` lines from line `start` on.
    fn slice(&self, mut start: usize, n: usize) -> Vec<Line<'static>> {
        let mut out = Vec::with_capacity(n);
        for (_, lines) in &self.0 {
            if start >= lines.len() {
                start -= lines.len();
                continue;
            }
            out.extend(lines[start..].iter().take(n - out.len()).cloned());
            start = 0;
            if out.len() == n {
                break;
            }
        }
        out
    }
}

/// Lays out the entries that changed since the last time. Returns how many
/// lines there are in all.
fn lay_out(app: &mut App, width: usize) -> usize {
    let mut cache = std::mem::take(&mut app.cache);
    cache.0.truncate(app.entries.len());
    let last = app.entries.len().saturating_sub(1);
    for (i, e) in app.entries.iter().enumerate() {
        let key = entry_key(app, e, i == last, width);
        match cache.0.get_mut(i) {
            Some((k, _)) if *k == key => {}
            Some(slot) => *slot = (key, entry_lines(app, e, i == last, width)),
            None => cache.0.push((key, entry_lines(app, e, i == last, width))),
        }
    }
    let total = cache.total();
    app.cache = cache;
    total
}

/// Changes whenever the lines of an entry would.
fn entry_key(app: &App, e: &Entry, is_last: bool, width: usize) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (app.theme, app.expand, width, crate::i18n::language()).hash(&mut h);
    std::mem::discriminant(e).hash(&mut h);
    match e {
        Entry::Banner => (&app.status.model, &app.cwd).hash(&mut h),
        Entry::User { text, full } => (text, full).hash(&mut h),
        Entry::Thinking(s) => (s, is_last).hash(&mut h),
        Entry::Assistant(s) | Entry::Notice(s) | Entry::Success(s) | Entry::Warning(s) | Entry::Error(s) => s.hash(&mut h),
        Entry::Tool { name, summary, done, diff, .. } => {
            (name, summary, done).hash(&mut h);
            // The spinner turns.
            done.is_none().then_some(app.tick).hash(&mut h);
            for l in diff.iter().flat_map(|d| &d.lines) {
                (&l.text, l.line_no).hash(&mut h);
            }
        }
        Entry::Team { mates, .. } => {
            for m in mates {
                (&m.name, &m.task, &m.now, m.paused, m.calls, m.tokens).hash(&mut h);
                (m.edits.len(), m.done, &m.report, m.done.is_none().then_some(app.tick)).hash(&mut h);
            }
        }
        Entry::Shell { command, output } => (command, output).hash(&mut h),
        Entry::Aside { title, body } => (title, body).hash(&mut h),
    }
    h.finish()
}

/// The lines of one entry for the current width.
fn entry_lines(app: &App, e: &Entry, is_last: bool, width: usize) -> Vec<Line<'static>> {
    let th = app.theme;
    let w = width.saturating_sub(2).max(20);
    let mut out: Vec<Line<'static>> = Vec::new();
    {
        match e {
            Entry::Banner => {
                out.push(Line::raw(""));
                out.extend(logo(&th));
                out.push(Line::raw(""));
                let mut l = vec![Span::raw("  ")];
                l.push(Span::styled(format!("v{}", env!("CARGO_PKG_VERSION")), th.dim()));
                l.push(Span::styled(format!("  ·  {}  ·  {}", app.status.model, app.cwd.display()), th.faint()));
                out.push(Line::from(l));
                out.push(Line::from(Span::styled(app.keys.shown(tr("  f1 help · f2 settings · /login sign in · /model switch model", "  f1 справка · f2 настройки · /login вход · /model сменить модель")), th.faint())));
                out.push(Line::raw(""));
            }
            Entry::User { text, full } => {
                out.push(Line::raw(""));
                let style = th.bold();
                let text = match full {
                    Some(f) if app.expand => f,
                    _ => text,
                };
                let text = &text.replace('\t', "    ");
                let total = text.lines().count();
                let limit = if app.expand { usize::MAX } else { 8 };
                if total > limit {
                    let head = text.lines().take(limit).collect::<Vec<_>>().join("\n");
                    out.extend(wrap_plain(&head, style, w, vec![Span::styled("› ", th.dim())], vec![Span::raw("  ")]));
                    out.push(Line::from(Span::styled(format!("  … {} · {}", more_lines(total - limit), app.keys.shown("ctrl+o")), th.faint())));
                } else {
                    out.extend(wrap_plain(text, style, w, vec![Span::styled("› ", th.dim())], vec![Span::raw("  ")]));
                }
            }
            Entry::Assistant(text) => {
                out.push(Line::raw(""));
                out.extend(markdown(text.trim_end(), &th, w, vec![Span::styled("● ", th.bold())], vec![Span::raw("  ")]));
            }
            Entry::Thinking(text) => {
                if app.expand {
                    out.push(Line::raw(""));
                    let st = th.faint().add_modifier(Modifier::ITALIC);
                    out.extend(wrap_plain(text.trim(), st, w, vec![Span::styled("∴ ", th.faint())], vec![Span::raw("  ")]));
                } else if is_last {
                    // Only the current, still-streaming thought is shown; once
                    // the reply or a tool follows, it collapses away.
                    out.push(Line::raw(""));
                    let first = text.trim().lines().next_back().unwrap_or("").to_string();
                    out.push(Line::from(vec![
                        Span::styled("∴ ", th.faint()),
                        edge(Join::New),
                        Span::styled(ellipsize(&first, w.saturating_sub(16)), th.faint().add_modifier(Modifier::ITALIC)),
                        Span::styled(app.keys.shown("  ctrl+o"), th.faint()),
                    ]));
                }
            }
            Entry::Tool { name, summary, done, diff, .. } => {
                out.push(Line::raw(""));
                // A call the user turned down did not fail.
                let (sign, state) = match done {
                    None => ("", th.bold()),
                    Some((true, _)) => ("", th.ok()),
                    Some((false, r)) if r.starts_with("The user declined") => ("⚠ ", th.warn()),
                    Some((false, _)) => ("✗ ", th.err()),
                };
                let dot = if done.is_none() { SPINNER[(app.tick as usize) % SPINNER.len()] } else { "●" };
                let mut head = vec![Span::styled(format!("{dot} "), state), edge(Join::New), Span::styled(display_name(name), th.bold())];
                if !summary.is_empty() {
                    head.push(Span::styled(format!("({})", ellipsize(summary, w.saturating_sub(display_name(name).width() + 6))), th.dim()));
                }
                out.push(Line::from(head));
                if let Some((ok, result)) = done {
                    let style = if *ok { th.dim() } else { state };
                    out.push(Line::from(vec![Span::styled("  ⎿  ", th.faint()), edge(Join::New), Span::styled(ellipsize(&format!("{sign}{}", msg(result)), w.saturating_sub(6)), style)]));
                }
                if let Some(d) = diff {
                    diff_lines(app, d, if app.expand { usize::MAX } else { 14 }, w, &mut out);
                }
            }
            Entry::Team { mates, .. } => team_lines(app, mates, w, &mut out),
            Entry::Notice(n) => {
                out.extend(wrap_plain(&msg(n), th.dim(), w, vec![Span::styled("  ※ ", th.faint())], vec![Span::raw("    ")]));
            }
            Entry::Success(s) => {
                out.extend(wrap_plain(&msg(s), th.dim(), w, vec![Span::styled("  ✓ ", th.ok())], vec![Span::raw("    ")]));
            }
            Entry::Warning(m) => {
                out.push(Line::raw(""));
                out.extend(wrap_plain(&msg(m), th.warn(), w, vec![Span::styled("⚠ ", th.warn())], vec![Span::raw("  ")]));
            }
            Entry::Error(e) => {
                out.push(Line::raw(""));
                out.extend(wrap_plain(&msg(e), th.err(), w, vec![Span::styled("✗ ", th.err())], vec![Span::raw("  ")]));
            }
            Entry::Shell { command, output } => {
                out.push(Line::raw(""));
                let (end, state) = match output {
                    None => ("", th.bold()),
                    Some((true, _)) => ("  ✓", th.ok()),
                    Some((false, _)) => ("  ✗", th.err()),
                };
                out.push(Line::from(vec![Span::styled("! ", state), edge(Join::New), Span::styled(command.clone(), th.bold()), Span::styled(end, state)]));
                match output {
                    None => out.push(Line::from(Span::styled(format!("  ⎿  {}", tr("running…", "выполняется…")), th.faint()))),
                    Some((_, text)) => {
                        let all: Vec<&str> = text.lines().collect();
                        let limit = if app.expand { all.len() } else { 12 };
                        for l in all.iter().take(limit) {
                            out.push(Line::from(vec![Span::styled("  │ ", th.faint()), edge(Join::New), Span::styled(ellipsize(&l.replace('\t', "    "), w - 4), th.dim())]));
                        }
                        if all.len() > limit {
                            out.push(Line::from(Span::styled(format!("  … {} · {}", more_lines(all.len() - limit), app.keys.shown("ctrl+o")), th.faint())));
                        }
                    }
                }
            }
            Entry::Aside { title, body } => {
                out.push(Line::raw(""));
                let mut head = vec![Span::raw("  ")];
                head.extend(th.gradient(&format!("── {title} ")));
                head.push(Span::styled("─".repeat(w.saturating_sub(title.width() + 6)), th.faint()));
                out.push(Line::from(head));
                out.extend(markdown(body.trim(), &th, w, vec![Span::raw("  ")], vec![Span::raw("  ")]));
            }
        }
    }
    out
}

fn diff_lines(app: &App, d: &DiffSummary, limit: usize, w: usize, out: &mut Vec<Line<'static>>) {
    let changed = changed_words(&d.lines);
    out.extend(d.lines.iter().take(limit).enumerate().map(|(i, l)| diff_line(app, l, changed.get(i).cloned().flatten(), w)));
    if d.lines.len() > limit {
        out.push(Line::from(Span::styled(format!("       … {} · {}", more_lines(d.lines.len() - limit), app.keys.shown("ctrl+o")), app.theme.faint())));
    }
}

/// Everybody in a team with what they do: two rows each, and with ctrl+o
/// their changes and reports.
fn team_lines(app: &App, mates: &[MateState], w: usize, out: &mut Vec<Line<'static>>) {
    let th = app.theme;
    let spinner = SPINNER[(app.tick as usize) % SPINNER.len()];
    let working = mates.iter().any(|m| m.done.is_none());
    let all_failed = mates.iter().all(|m| m.done == Some(false));
    let (dot, state) = if working { (spinner, th.bold()) } else { ("●", if all_failed { th.err() } else { th.ok() }) };
    let title = display_name(if mates.iter().any(|m| m.sub) { AGENTS_TOOL } else { TEAM_TOOL });
    out.push(Line::raw(""));
    out.push(Line::from(vec![Span::styled(format!("{dot} "), state), edge(Join::New), Span::styled(title, th.bold())]));
    let name_w = mates.iter().map(|m| m.name.width()).max().unwrap_or(0).min(w / 2);
    for m in mates {
        let (mark, style) = match m.done {
            _ if m.paused => ("⚠", th.warn()),
            None => (spinner, th.bold()),
            Some(true) => ("✓", th.ok()),
            Some(false) => ("✗", th.err()),
        };
        let name = ellipsize(&m.name, name_w);
        let pad = " ".repeat(name_w.saturating_sub(name.width()) + 2);
        out.push(Line::from(vec![
            Span::styled(format!("  {mark} "), style),
            edge(Join::New),
            Span::styled(name, th.bold()),
            Span::styled(format!("{pad}{}", ellipsize(&m.task, w.saturating_sub(name_w + 6))), th.dim()),
        ]));

        let files = m.files();
        let mut stats = Vec::new();
        if m.calls > 0 {
            stats.push(format!("{} {}", m.calls, plural(m.calls, ["call", "calls"], ["вызов", "вызова", "вызовов"])));
        }
        if m.tokens > 0 {
            stats.push(tr("{n} tokens", "токенов: {n}").replace("{n}", &tokens(m.tokens)));
        }
        if m.cost > 0.0 {
            stats.push(price(m.cost, w));
        }
        let mut row = vec![Span::styled("    ⎿  ", th.faint()), edge(Join::New)];
        let mut room = w.saturating_sub(8);
        let mut put = |text: String, style: Style| {
            let text = ellipsize(&text, room);
            room = room.saturating_sub(text.width());
            row.push(Span::styled(text, style));
        };
        match (&m.now, m.done) {
            _ if m.paused => put(tr("waits for the limit to pass", "ждёт, пока пройдёт лимит").into(), th.warn()),
            (_, Some(false)) => put(msg(m.report.lines().next().unwrap_or_default()), th.err()),
            (Some((tool, on)), _) if on.is_empty() => put(display_name(tool), th.text()),
            // The numbers behind it stay in sight.
            (Some((tool, on)), _) => put(ellipsize(&format!("{}({})", display_name(tool), on.lines().next().unwrap_or_default()), w * 3 / 5), th.text()),
            (None, None) => put(format!("{}…", t("Thinking")), th.dim()),
            (None, Some(true)) if files.is_empty() => put(tr("report ready", "отчёт готов").into(), th.dim()),
            (None, Some(true)) => {
                put(format!("+{}", files.iter().map(|f| f.1).sum::<usize>()), th.ok());
                put(format!(" −{}", files.iter().map(|f| f.2).sum::<usize>()), th.err());
                put(format!(" · {} {}", files.len(), plural(files.len(), ["file", "files"], ["файл", "файла", "файлов"])), th.dim());
            }
        }
        if !working && !app.expand && m.done == Some(true) {
            stats.push(app.keys.shown("ctrl+o"));
        }
        // Half a number says nothing: what does not fit is left out.
        for s in stats.into_iter().map(|s| format!(" · {s}")) {
            if s.width() <= room {
                room -= s.width();
                row.push(Span::styled(s, th.faint()));
            }
        }
        out.push(Line::from(row));

        if app.expand {
            for (path, d) in &m.edits {
                out.push(Line::from(vec![Span::raw("       "), edge(Join::New), Span::styled(ellipsize(path, w.saturating_sub(8)), th.bold())]));
                diff_lines(app, d, usize::MAX, w, out);
            }
            if m.done.is_some() && !m.report.is_empty() {
                out.extend(markdown(m.report.trim(), &th, w, vec![Span::raw("    ")], vec![Span::raw("    ")]));
            }
        }
    }
}

fn more_lines(n: usize) -> String {
    tr("{n} more {lines}", "ещё {n} {lines}")
        .replace("{n}", &n.to_string())
        .replace("{lines}", plural(n, ["line", "lines"], ["строка", "строки", "строк"]))
}

/// For lines that were rewritten, the part that differs, in characters.
fn changed_words(lines: &[nyxar_core::diff::DiffLine]) -> Vec<Option<std::ops::Range<usize>>> {
    let mut out = vec![None; lines.len()];
    let run = |from: usize, kind: DiffKind| lines[from..].iter().take_while(|l| l.kind == kind).count();
    let mut i = 0;
    while i < lines.len() {
        let old = run(i, DiffKind::Removed);
        let new = run(i + old, DiffKind::Added);
        // Only lines that pair up one to one are the same line, rewritten.
        for k in (0..old).filter(|_| old == new) {
            let a: Vec<char> = lines[i + k].text.chars().collect();
            let b: Vec<char> = lines[i + old + k].text.chars().collect();
            let short = a.len().min(b.len());
            let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
            let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count().min(short - head);
            // With little in common, marking it all says nothing.
            let common = a[..head].iter().chain(&a[a.len() - tail..]).filter(|c| !c.is_whitespace()).count();
            if common * 3 >= a.len().max(b.len()) {
                out[i + k] = Some(head..a.len() - tail);
                out[i + old + k] = Some(head..b.len() - tail);
            }
        }
        i += (old + new).max(1);
    }
    out
}

fn diff_line(app: &App, dl: &nyxar_core::diff::DiffLine, changed: Option<std::ops::Range<usize>>, w: usize) -> Line<'static> {
    let th = app.theme;
    let num = dl.line_no.map(|n| format!("{n:>5} ")).unwrap_or_else(|| "      ".into());
    let (sign, fg, bg, hi) = match dl.kind {
        DiffKind::Added => ("+ ", th.add_fg, th.add_bg, th.add_hi),
        DiffKind::Removed => ("- ", th.del_fg, th.del_bg, th.del_hi),
        DiffKind::Context => {
            let text = ellipsize(&dl.text.replace('\t', "    "), w.saturating_sub(10));
            return Line::from(vec![Span::raw("   "), Span::styled(num, th.faint()), Span::raw("  "), edge(Join::New), Span::styled(text, th.dim())]);
        }
        DiffKind::Gap => return Line::from(Span::styled("         ⋯", th.faint())),
    };
    let on = |c| if th.plain { Style::default() } else { Style::default().fg(fg).bg(c) };
    let mut spans = vec![Span::raw("   "), Span::styled(num.clone(), th.faint()), Span::styled(sign, on(bg)), edge(Join::New)];
    let changed = changed.unwrap_or(0..0);
    let mut room = w.saturating_sub(10);
    for (range, style) in [(0..changed.start, on(bg)), (changed.clone(), on(hi)), (changed.end..usize::MAX, on(bg))] {
        let part: String = dl.text.chars().skip(range.start).take(range.end - range.start).collect();
        let part = ellipsize(&part.replace('\t', "    "), room);
        room = room.saturating_sub(part.width());
        spans.push(Span::styled(part, style));
        if room == 0 {
            break;
        }
    }
    spans.push(Span::styled(" ".repeat((w.saturating_sub(8 + num.len())).saturating_sub(w.saturating_sub(10) - room)), on(bg)));
    Line::from(spans)
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2));
    let h = h.min(area.height.saturating_sub(2));
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h }
}

fn panel<'a>(app: &App, title: &str) -> Block<'a> {
    let th = app.theme;
    let mut t = vec![Span::raw(" ")];
    t.extend(th.gradient(&msg(title)));
    t.push(Span::raw(" "));
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(th.s(th.dim))
        .title(Line::from(t))
}

/// Breaks text into rows of at most `width` columns, leaving out nothing.
fn hard_wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.replace('\t', "    ").lines() {
        let (mut row, mut used) = (String::new(), 0);
        // Control characters would hide what follows them.
        for c in line.chars().map(|c| if c.is_control() { '�' } else { c }) {
            let cw = c.to_string().width();
            if used + cw > width {
                out.push(std::mem::take(&mut row));
                used = 0;
            }
            row.push(c);
            used += cw;
        }
        out.push(row);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn draw_permission(f: &mut Frame, full: &mut App, area: Rect) {
    let app = &*full;
    let Overlay::Permission(p) = &app.overlay else { return };
    let th = app.theme;
    // Leaves Yux in sight where the command still has room.
    let pet_w = if app.pet.visible && area.width >= 100 { pet::W as u16 } else { 0 };
    let w = area.width.saturating_sub(4 + pet_w).min(100);
    // Every character of what is about to run can be seen: long lines wrap,
    // many lines scroll.
    let detail = hard_wrap(&p.req.detail, (w as usize).saturating_sub(4).max(10));
    // Where a link or `..` leads is shown whole too.
    let outside = p.req.outside.as_ref().map(|p| format!("{}: {p}", tr("Outside the project", "Вне проекта")));
    let outside = outside.map(|o| hard_wrap(&o, (w as usize).saturating_sub(4).max(10))).unwrap_or_default();
    let shown = detail.len().min((area.height as usize).saturating_sub(13).clamp(3, 16));
    let scroll = p.scroll.min(detail.len() - shown);
    let h = (shown + 10 + outside.len()) as u16;
    let r = Rect { x: area.x + 2, y: area.bottom().saturating_sub(h + 1), width: w, height: h };
    f.render_widget(Clear, r);
    // nyxar waits for the user here.
    let title = match &p.req.who {
        Some(who) => format!("{} · {who}", t("Permission")),
        None => t("Permission").to_string(),
    };
    let block = panel(app, &title).border_style(th.warn());
    let inner = block.inner(r);
    f.render_widget(block, r);
    let iw = inner.width as usize;
    let mut lines = vec![Line::from(vec![
        Span::styled(display_name(&p.req.tool), th.bold()),
        Span::styled(format!("  {}", ellipsize(&p.req.summary, iw.saturating_sub(20))), th.text()),
    ])];
    lines.push(Line::raw(""));
    for l in &detail[scroll..scroll + shown] {
        lines.push(Line::from(vec![Span::styled("│ ", th.faint()), Span::styled(l.clone(), th.text())]));
    }
    if detail.len() > shown {
        let pos = format!("{}–{} / {}", scroll + 1, scroll + shown, detail.len());
        let left = scroll + shown < detail.len();
        lines.push(Line::from(vec![
            Span::styled(format!("  {pos}"), if left { th.warn() } else { th.dim() }),
            Span::styled(tr(" · pgup/pgdn: the whole command", " · pgup/pgdn: вся команда"), th.faint()),
        ]));
    }
    lines.extend(outside.into_iter().map(|o| Line::from(Span::styled(o, th.warn()))));
    lines.push(Line::raw(""));
    let opts = [t("Allow once"), t("Allow for this session"), t("Deny and tell nyxar what to do instead")];
    for (i, o) in opts.iter().enumerate() {
        let sel = i == p.sel && !app.side.focus;
        let style = if sel { th.selected() } else { th.text() };
        lines.push(Line::from(vec![Span::styled(if sel { " ▸ " } else { "   " }, th.bold()), Span::styled(format!(" {}. {o} ", i + 1), style)]));
    }
    if let Some(note) = &p.note {
        lines.push(Line::from(vec![Span::styled("   › ", th.bold()), Span::styled(format!("{note}▏"), th.text())]));
    } else {
        let hint = if app.side.focus { tr("tab: answer the question", "tab: ответить на вопрос") } else { t("↑↓ select · enter confirm · esc deny") };
        lines.push(Line::from(Span::styled(format!("   {hint}"), th.faint())));
    }
    f.render_widget(Paragraph::new(lines), inner);
    if let Overlay::Permission(p) = &mut full.overlay {
        p.scroll = scroll;
    }
}

fn draw_picker(f: &mut Frame, app: &App, area: Rect) {
    let Overlay::Picker(p) = &app.overlay else { return };
    let th = app.theme;
    let r = centered(area, 96, area.height.saturating_sub(4).min(30));
    f.render_widget(Clear, r);
    let block = panel(app, &p.title);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let iw = inner.width as usize;

    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled("⌕ ", th.dim()),
        if p.filter.is_empty() { Span::styled(t("search"), th.faint()) } else { Span::styled(format!("{}▏", p.filter), th.text()) },
    ]));
    if p.kind == PickKind::Model {
        let mut e = vec![Span::styled(format!("{}  ", t("Effort")), th.dim())];
        for l in settings::EFFORTS {
            if l == app.status.effort {
                e.push(Span::styled(format!(" {l} "), th.selected()));
            } else {
                e.push(Span::styled(format!(" {l} "), th.faint()));
            }
        }
        e.push(Span::styled("  ←→", th.faint()));
        lines.push(Line::from(e));
    }
    lines.push(Line::raw(""));

    let visible = p.visible();
    let list_h = (inner.height as usize).saturating_sub(lines.len() + 2);
    let top = p.sel.saturating_sub(list_h.saturating_sub(1));
    let mut last_group = String::new();
    let mut used = 0;
    if visible.is_empty() {
        let msg = if p.loading > 0 { t("Loading models…") } else if p.kind == PickKind::Resume { t("No sessions yet") } else { "—" };
        lines.push(Line::from(Span::styled(format!("  {msg}"), th.faint())));
    }
    for (row, &idx) in visible.iter().enumerate().skip(top) {
        if used >= list_h {
            break;
        }
        let it = &p.items[idx];
        if matches!(p.kind, PickKind::Model | PickKind::Team) {
            let label = it.group.split('\u{0}').nth(1).unwrap_or(&it.group).to_string();
            if label != last_group {
                if used + 2 > list_h {
                    break;
                }
                lines.push(Line::from(Span::styled(label.to_uppercase(), th.faint().add_modifier(Modifier::BOLD))));
                last_group = label;
                used += 1;
            }
        }
        let sel = row == p.sel;
        let speaks = p.kind == PickKind::Voice && it.key == crate::voice::language(&app.cfg).code;
        let current = speaks || matches!(p.kind, PickKind::Model | PickKind::Team) && it.key == app.status.model && it.group.starts_with(&app.status.provider);
        let mark = if sel { "▸ " } else if current { "● " } else { "  " };
        let lw = (iw * 55 / 100).max(20);
        let label = match p.kind {
            PickKind::Team if app.cfg.team.contains(&team_id(it)) => format!("✓ {}", it.label),
            PickKind::Team => format!("  {}", it.label),
            _ => it.label.clone(),
        };
        let label = ellipsize(&label, lw.saturating_sub(4));
        let pad = lw.saturating_sub(label.width() + 2);
        let ls = if sel { th.selected() } else { th.text() };
        let mut spans = vec![Span::styled(mark, th.bold()), Span::styled(format!("{label}{}", " ".repeat(pad)), ls)];
        let own = (p.kind == PickKind::Model).then(|| nyxar_core::for_model(&app.cfg.context_windows, &it.key)).flatten();
        let own = own.map(|n| format!("{} {} ", tr("context", "контекст"), crate::text::window(n))).unwrap_or_default();
        spans.push(Span::styled(ellipsize(it.detail.trim_end(), iw.saturating_sub(lw + 2 + own.width())), th.dim()));
        if !own.is_empty() {
            let gap = iw.saturating_sub(spans.iter().map(|s| s.content.width()).sum::<usize>() + own.width());
            spans.push(Span::styled(format!("{}{own}", " ".repeat(gap)), th.text()));
        }
        lines.push(Line::from(spans));
        used += 1;
    }
    if p.loading > 0 && !visible.is_empty() {
        lines.push(Line::from(Span::styled(format!("  {}", t("Loading models…")), th.faint())));
    }
    f.render_widget(Paragraph::new(lines), inner);
    let hint = Rect { y: inner.bottom().saturating_sub(1), height: 1, ..inner };
    let line = match &p.window {
        Some(w) => {
            let typed = &w.typed;
            let ask = format!("{} {}: ", tr("Context of", "Контекст"), ellipsize(&w.model, iw / 3));
            let help = format!("   {}", tr("32k, 1M · empty: automatic · enter save · esc back", "32k, 1M · пусто: автоматически · enter сохранить · esc назад"));
            Line::from(vec![Span::styled(ask, th.text()), Span::styled(format!("{typed}▏"), th.bold()), Span::styled(help, th.faint())])
        }
        None => Line::from(Span::styled(ellipsize(&msg(&p.hint), iw), th.faint())),
    };
    f.render_widget(Paragraph::new(line), hint);
}

fn draw_login(f: &mut Frame, app: &App, area: Rect) {
    let Overlay::Login(form) = &app.overlay else { return };
    let th = app.theme;
    let iw = area.width.min(76).saturating_sub(4) as usize;
    let mut lines = Vec::new();
    let mut help = Vec::new();
    if let Some(page) = form.page {
        let what = match (form.watching, crate::clip::change_count().is_some()) {
            (true, true) => tr("The page with your keys is open in the browser. Create a key there and copy it. nyxar notices it, checks it and connects by itself.", "Страница с ключами открыта в браузере. Создай там ключ и скопируй его. nyxar сам заметит ключ, проверит и подключится."),
            (true, false) => tr("The page with your keys is open in the browser. Create a key there, copy it and paste it here. nyxar checks it and connects.", "Страница с ключами открыта в браузере. Создай там ключ, скопируй и вставь сюда. nyxar проверит его и подключится."),
            _ => tr("Create a key on this page and paste it here. nyxar checks it and connects.", "Создай ключ на этой странице и вставь сюда. nyxar проверит его и подключится."),
        };
        let mut about = wrap_plain(what, th.text(), iw, vec![], vec![]);
        about.extend([Line::from(Span::styled(page, th.dim())), Line::raw("")]);
        help.push(about);
        if form.provider != crate::signin::PROVIDER {
            let mut other = wrap_plain(tr("Rather not deal with keys? Press esc and choose OpenRouter: you sign in with an account, and it has Claude, GPT and Gemini.", "Не хочешь возиться с ключами? Нажми esc и выбери OpenRouter: там вход по аккаунту, и есть Claude, GPT и Gemini."), th.dim(), iw, vec![], vec![]);
            other.push(Line::raw(""));
            help.push(other);
        }
    }
    for (i, fld) in form.fields.iter().enumerate() {
        let focus = i == form.focus;
        lines.push(Line::from(Span::styled(fld.label.clone(), if focus { th.bold() } else { th.dim() })));
        let shown = if fld.masked && !fld.value.is_empty() {
            let n = fld.value.chars().count();
            let tail: String = fld.value.chars().skip(n.saturating_sub(4)).collect();
            format!("{}{}", "•".repeat(n.saturating_sub(4).min(iw.saturating_sub(10))), tail)
        } else {
            fld.value.clone()
        };
        let caret = if focus { "▏" } else { "" };
        let style = if focus { th.text() } else { th.dim() };
        lines.push(Line::from(vec![Span::styled("› ", th.bold()), Span::styled(format!("{}{caret}", ellipsize(&shown, iw - 4)), style)]));
        lines.push(Line::raw(""));
    }
    if let Some(m) = &form.message {
        lines.extend(wrap_plain(&msg(m), th.marked(m).unwrap_or(th.dim()), iw, vec![], vec![]));
    }
    lines.push(Line::from(Span::styled(t("Stored in the system keychain, never in plain text"), th.faint())));
    let keys = if form.page.is_some() {
        tr("ctrl+o open the page · enter save · ctrl+t test · esc back", "ctrl+o открыть страницу · enter сохранить · ctrl+t проверить · esc назад")
    } else {
        tr("enter save · ctrl+t test · tab next field · esc back", "enter сохранить · ctrl+t проверить · tab следующее поле · esc назад")
    };
    lines.extend(wrap_plain(keys, th.faint(), iw, vec![], vec![]));
    // In a low terminal the field and what became of the key matter more.
    let room = (area.height as usize).saturating_sub(5);
    while lines.len() + help.iter().map(Vec::len).sum::<usize>() > room && help.pop().is_some() {}
    let lines = std::iter::once(Line::raw("")).chain(help.into_iter().flatten()).chain(lines).collect();
    draw_window(f, app, area, &form.title, 76, lines);
}

fn draw_sign_in(f: &mut Frame, app: &App, area: Rect) {
    let Overlay::SignIn(form) = &app.overlay else { return };
    let th = app.theme;
    let iw = area.width.min(80).saturating_sub(4) as usize;
    let mut blocks: Vec<Vec<Line<'static>>> = Vec::new();
    let mut say = |text: &str, style| {
        let mut block = wrap_plain(text, style, iw, vec![], vec![]);
        block.push(Line::raw(""));
        blocks.push(block);
    };
    let chatgpt = form.id == crate::signin::CHATGPT;
    say(
        if form.here {
            tr("Sign in or create an account in the browser. nyxar gets access by itself, there is no key to copy.", "Войди в аккаунт или создай его в браузере. Доступ nyxar получит сам, ключ копировать не нужно.")
        } else if chatgpt {
            tr("Open this link in a browser and sign in. The last page will not open: paste its address here.", "Открой ссылку в браузере и войди. Последняя страница не откроется: вставь сюда её адрес.")
        } else {
            tr("Open this link in a browser, sign in and paste the code from that page here.", "Открой ссылку в браузере, войди и вставь сюда код с той страницы.")
        },
        th.text(),
    );
    // In pieces as wide as the window, so that all of it can be selected.
    let link: Vec<char> = form.link.chars().collect();
    let link = link.chunks(iw.max(1)).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("\n");
    say(&link, th.dim());
    say(
        if chatgpt {
            tr("Requests use your ChatGPT plan, Plus or Pro. nyxar itself takes no money.", "Запросы идут по твоей подписке ChatGPT, Plus или Pro. Сам nyxar денег не берёт.")
        } else {
            tr("One account opens Claude, GPT, Gemini and models that cost nothing.", "Один аккаунт открывает Claude, GPT, Gemini и бесплатные модели.")
        },
        th.dim(),
    );
    if form.here {
        say(tr("Browser on another computer? Paste the address it ended up at.", "Браузер на другом компьютере? Вставь адрес, на котором он остановился."), th.faint());
    }
    let mut lines = Vec::new();
    // The end of it, where the caret is.
    let skip = (form.pasted.chars().count() + 3).saturating_sub(iw);
    let shown = format!("{}▏", form.pasted.chars().skip(skip).collect::<String>());
    lines.extend([Line::from(vec![Span::styled("› ", th.bold()), Span::styled(shown, th.text())]), Line::raw("")]);
    let m = form.message.clone().unwrap_or_else(|| tr("Waiting for you to sign in…", "Жду, пока ты войдёшь…").into());
    lines.extend(wrap_plain(&msg(&m), th.marked(&m).unwrap_or(th.dim()), iw, vec![], vec![]));
    let keys = tr("enter open again · ctrl+y copy link · ctrl+k use a key · esc back", "enter открыть ещё раз · ctrl+y скопировать ссылку · ctrl+k ввести ключ · esc назад");
    let other = if form.known && !form.other { tr("ctrl+n another account · ", "ctrl+n другой аккаунт · ") } else { "" };
    lines.extend(wrap_plain(&format!("{other}{keys}"), th.faint(), iw, vec![], vec![]));
    // In a low terminal the explanations go first, and the link last of all:
    // after the end of an attempt it leads nowhere.
    let room = (area.height as usize).saturating_sub(4);
    let height = |blocks: &[Vec<Line>]| blocks.iter().map(Vec::len).sum::<usize>() + lines.len();
    while height(&blocks) > room && blocks.len() > 2 {
        blocks.pop();
    }
    if height(&blocks) > room {
        blocks.remove(0);
    }
    if height(&blocks) > room && form.over {
        blocks.clear();
    }
    let lines: Vec<Line> = blocks.into_iter().flatten().chain(lines).collect();

    let r = centered(area, 80, lines.len() as u16 + 2);
    f.render_widget(Clear, r);
    let block = panel(app, if chatgpt { "Continue with ChatGPT" } else { &form.label });
    let inner = block.inner(r);
    f.render_widget(block, r);
    f.render_widget(Paragraph::new(lines), inner);
}

/// What the first use of a language downloads, and from where.
fn draw_voice_offer(f: &mut Frame, app: &App, area: Rect) {
    let Overlay::VoiceOffer(offer) = &app.overlay else { return };
    let th = app.theme;
    let iw = area.width.min(74).saturating_sub(4) as usize;
    let l = offer.language;
    let what = tr("Voice input needs the speech model TinyASR by Telegram, {n} MB from huggingface.co. It downloads once.", "Для голосового ввода нужна модель речи TinyASR от Telegram: {n} МБ с huggingface.co. Скачается один раз.");
    let mut lines = wrap_plain(&what.replace("{n}", &crate::voice::megabytes(l).to_string()), th.text(), iw, vec![], vec![]);
    lines.push(Line::raw(""));
    let name = if l.name == l.english { l.name.to_string() } else { format!("{} · {}", l.name, l.english) };
    lines.push(Line::from(vec![Span::styled(format!("{}: ", tr("Language to speak", "Язык голосового ввода")), th.dim()), Span::styled(name, th.bold())]));
    lines.push(Line::raw(""));
    lines.extend(wrap_plain(tr("Speech is recognized on this computer and is not sent anywhere.", "Речь распознаётся на этом компьютере и никуда не отправляется."), th.dim(), iw, vec![], vec![]));
    lines.push(Line::raw(""));
    lines.extend(wrap_plain(tr("enter download · tab other language · esc not now", "enter скачать · tab другой язык · esc не сейчас"), th.faint(), iw, vec![], vec![]));
    draw_window(f, app, area, tr("Voice input", "Голосовой ввод"), 74, lines);
}

fn draw_rebind(f: &mut Frame, app: &App, area: Rect) {
    let Overlay::Rebind(r) = &app.overlay else { return };
    let th = app.theme;
    let iw = area.width.min(64).saturating_sub(4) as usize;
    let mut lines = vec![
        Line::from(vec![Span::styled(crate::keys::about(r.shortcut), th.bold()), Span::styled(format!("  {}", app.keys.name(r.shortcut)), th.dim())]),
        Line::raw(""),
    ];
    lines.extend(wrap_plain(tr("Press the new key.", "Нажмите новую клавишу."), th.text(), iw, vec![], vec![]));
    if let Some(p) = &r.problem {
        lines.extend(wrap_plain(&format!("✗ {p}"), th.err(), iw, vec![], vec![]));
    }
    lines.push(Line::raw(""));
    lines.extend(wrap_plain(tr("backspace the usual key · esc cancel", "backspace обычная клавиша · esc отмена"), th.faint(), iw, vec![], vec![]));
    draw_window(f, app, area, tr("Shortcuts", "Горячие клавиши"), 64, lines);
}

/// A window as tall as its lines.
fn draw_window(f: &mut Frame, app: &App, area: Rect, title: &str, width: u16, lines: Vec<Line<'static>>) {
    let r = centered(area, width, lines.len() as u16 + 2);
    f.render_widget(Clear, r);
    let block = panel(app, title);
    let inner = block.inner(r);
    f.render_widget(block, r);
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_text(f: &mut Frame, full: &mut App, area: Rect) {
    let app = &*full;
    let Overlay::Text { title, body, scroll } = &app.overlay else { return };
    let th = app.theme;
    let r = centered(area, 100, area.height.saturating_sub(4));
    f.render_widget(Clear, r);
    let block = panel(app, title);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let iw = inner.width as usize;
    let mut lines: Vec<Line> = Vec::new();
    for l in body.lines() {
        // Columns stay as they are; what is too long goes on below.
        let mut rows = if l.width() <= iw { vec![l.to_string()] } else { hard_wrap(l, iw.max(2)) }.into_iter();
        let first = rows.next().unwrap_or_default();
        lines.push(match (th.marked(&first), first.char_indices().nth(1)) {
            (Some(sign), Some((i, _))) => Line::from(vec![Span::styled(first[..i].to_string(), sign), Span::styled(first[i..].to_string(), th.text())]),
            _ => Line::from(Span::styled(first, th.text())),
        });
        lines.extend(rows.map(|r| Line::from(Span::styled(r, th.text()))));
    }
    let h = inner.height.saturating_sub(1) as usize;
    let s = (*scroll).min(lines.len().saturating_sub(h));
    let pos = if lines.len() > h { format!("{}–{} / {} · ", s + 1, s + h, lines.len()) } else { String::new() };
    let visible: Vec<Line> = lines.into_iter().skip(s).take(h).collect();
    f.render_widget(Paragraph::new(visible), inner);
    let hint = Rect { y: inner.bottom().saturating_sub(1), height: 1, ..inner };
    f.render_widget(Paragraph::new(Span::styled(format!("{pos}{}", tr("↑↓ scroll · esc close", "↑↓ листать · esc закрыть")), th.faint())), hint);
    // Scrolling back then starts from what is seen, not from beyond the end.
    if let Overlay::Text { scroll, .. } = &mut full.overlay {
        *scroll = s;
    }
}

fn draw_settings(f: &mut Frame, app: &App, area: Rect) {
    let Overlay::Settings(m) = &app.overlay else { return };
    let th = app.theme;
    // Settings, a title and a gap per section, then help and the key hints.
    let rows = settings::all().len() + settings::SECTIONS.len() * 2;
    let r = centered(area, 88, rows as u16 + 8);
    f.render_widget(Clear, r);
    let block = panel(app, tr("Settings", "Настройки"));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let iw = inner.width as usize;

    let mut lines: Vec<Line> = Vec::new();
    let mut selected = None;
    let mut selected_row = 0;
    let mut n = 0;
    for (s, ids) in settings::SECTIONS.iter().enumerate() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(format!(" {}", settings::section_title(s).to_uppercase()), th.faint().add_modifier(Modifier::BOLD))));
        for id in ids.iter() {
            let sel = n == m.sel;
            let label = format!("{:<26}", id.label());
            let room = iw.saturating_sub(label.width() + 7);
            let value = match (&m.edit, sel) {
                // Keep the end of a long value in sight while it is typed.
                (Some(v), true) => {
                    let skip = (v.chars().count() + 1).saturating_sub(room);
                    format!("{}▏", v.chars().skip(skip).collect::<String>())
                }
                (_, true) if matches!(id.kind(), Kind::Choice(_)) => format!("‹ {} ›", id.show(&app.cfg)),
                _ => id.show(&app.cfg),
            };
            lines.push(Line::from(vec![
                Span::styled(if sel { " ▸ " } else { "   " }, th.bold()),
                Span::styled(label, if sel { th.bold() } else { th.text() }),
                Span::styled(format!(" {} ", ellipsize(&value, room)), if sel { th.selected() } else { th.dim() }),
            ]));
            if sel {
                selected = Some(*id);
                selected_row = lines.len();
            }
            n += 1;
        }
    }
    let foot_h = 5.min(inner.height);
    let list = Rect { height: inner.height - foot_h, ..inner };
    // A short terminal shows the part around the selection.
    let skip = selected_row.saturating_sub(list.height as usize);
    f.render_widget(Paragraph::new(lines.into_iter().skip(skip).collect::<Vec<_>>()), list);

    let mut foot = vec![Line::raw("")];
    match (&m.error, selected) {
        (Some(e), _) => foot.extend(wrap_plain(&format!("✗ {e}"), th.err(), iw, vec![Span::raw(" ")], vec![Span::raw(" ")])),
        (None, Some(id)) => foot.extend(wrap_plain(id.help(), th.dim(), iw, vec![Span::raw(" ")], vec![Span::raw(" ")])),
        _ => {}
    }
    let text_h = (foot_h as usize).saturating_sub(2);
    foot.truncate(text_h);
    foot.resize(text_h, Line::raw(""));
    // A price or a limit belongs to one model, so that one is named.
    let path = match selected {
        Some(id) if id.is_per_model() => format!("{}: {}", settings::Id::Model.label(), app.cfg.model),
        _ => app.config_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
    };
    foot.push(Line::from(Span::styled(format!(" {}", ellipsize(&path, iw.saturating_sub(2))), th.faint())));
    let keys = match (&m.edit, selected.map(|id| id.kind())) {
        (Some(_), _) => tr("enter save · esc cancel", "enter сохранить · esc отменить"),
        (None, Some(Kind::Text)) => tr("↑↓ select · enter edit · esc close", "↑↓ выбор · enter изменить · esc закрыть"),
        (None, Some(Kind::Open)) => tr("↑↓ select · enter open · esc close", "↑↓ выбор · enter открыть · esc закрыть"),
        _ => tr("↑↓ select · ←→ change, saved at once · esc close", "↑↓ выбор · ←→ изменить, сохраняется сразу · esc закрыть"),
    };
    foot.push(Line::from(Span::styled(format!(" {keys}"), th.faint())));
    f.render_widget(Paragraph::new(foot), Rect { y: inner.bottom() - foot_h, height: foot_h, ..inner });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, Entry};
    use crate::theme::Theme;
    use crossterm::event::{Event, KeyCode};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn dump(term: &Terminal<TestBackend>) -> String {
        let buf = term.backend().buffer();
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push_str(buf[(x, y)].symbol());
            }
            s.push('\n');
        }
        s
    }

    #[test]
    fn permission_text_loses_nothing() {
        let cmd = format!("echo {} && rm -rf важное\nпривет\u{1b}[8m", "х".repeat(300));
        let rows = hard_wrap(&cmd, 40);
        assert!(rows.iter().all(|r| r.width() <= 40));
        assert_eq!(rows.concat(), cmd.replace('\n', "").replace('\u{1b}', "�"));
    }

    #[tokio::test]
    async fn the_question_names_a_file_outside_the_project() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        let (reply, _answer) = tokio::sync::oneshot::channel();
        let far = format!("/{}/secret.txt", "far/".repeat(30));
        app.overlay = Overlay::Permission(crate::app::PermissionPrompt {
            req: nyxar_core::PermissionRequest { who: Some("gemini-2.5-pro".into()), tool: "read_file".into(), summary: "link/secret.txt".into(), detail: "link/secret.txt".into(), outside: Some(far.clone()), reply },
            sel: 0,
            note: None,
            scroll: 0,
        });
        let mut term = Terminal::new(TestBackend::new(80, 30)).unwrap();
        term.draw(|f| draw(f, &mut app)).unwrap();
        let screen: String = dump(&term).chars().filter(|c| !c.is_whitespace() && *c != '│' && *c != '┃').collect();
        assert!(screen.contains(&far), "{screen}");
        assert!(screen.contains("3."), "{screen}");
        assert!(screen.contains("gemini-2.5-pro"), "{screen}");
    }

    #[tokio::test]
    async fn cached_lines_equal_fresh_ones() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        let same = |app: &mut App| {
            let n = lay_out(app, 80);
            let cached = app.cache.slice(0, n);
            app.cache = Cache::default();
            assert_eq!(lay_out(app, 80), n);
            assert_eq!(cached, app.cache.slice(0, n));
            assert_eq!(app.cache.slice(2, 3), cached[2..5]);
        };
        app.entries.push(Entry::Assistant("one".into()));
        same(&mut app);
        let Some(Entry::Assistant(s)) = app.entries.last_mut() else { panic!() };
        s.push_str("\n```rust\nlet x = 1;\n```");
        same(&mut app);
        app.entries.push(Entry::Tool { id: "1".into(), name: "bash".into(), summary: "ls".into(), done: None, diff: None });
        same(&mut app);
        app.tick += 1;
        same(&mut app);
        let Some(Entry::Tool { done, .. }) = app.entries.last_mut() else { panic!() };
        *done = Some((true, "ok".into()));
        same(&mut app);
        let mut mate = MateState { name: "one".into(), task: "part".into(), ..Default::default() };
        app.entries.push(Entry::Team { id: "2".into(), mates: vec![mate.clone()] });
        same(&mut app);
        mate.edits.push(("a.rs".into(), nyxar_core::diff::diff("a\n", "b\n", 1)));
        (mate.done, mate.report) = (Some(true), "**fine**".into());
        app.entries.pop();
        app.entries.push(Entry::Team { id: "2".into(), mates: vec![mate] });
        same(&mut app);
        app.expand = true;
        app.theme = Theme::light();
        same(&mut app);
        app.entries.truncate(1);
        same(&mut app);
    }

    #[tokio::test]
    async fn scrolling_up_holds_still_while_more_is_written() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        app.entries.push(Entry::Assistant((0..60).map(|i| format!("line{i:02}\n\n")).collect()));
        let long: String = (0..40).map(|i| format!("{i}\n")).collect();
        app.entries.push(Entry::Tool { id: "1".into(), name: "write_file".into(), summary: "a.rs".into(), done: Some((true, "ok".into())), diff: Some(nyxar_core::diff::diff("", &long, 1)) });
        let top = |app: &mut App, w: u16, h: u16| {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| draw(f, app)).unwrap();
            dump(&term).lines().find(|l| l.contains("line")).map(|l| l.trim().to_string())
        };
        top(&mut app, 100, 30);
        app.scroll = 50;
        let seen = top(&mut app, 100, 30);
        assert!(seen.is_some());
        // New text, unfolded changes, another size: the same line stays on top.
        for i in 0..20 {
            app.entries.push(Entry::Assistant(format!("more {i}\n\nand more")));
            assert_eq!(top(&mut app, 100, 30), seen);
        }
        app.expand = true;
        assert_eq!(top(&mut app, 100, 30), seen);
        app.expand = false;
        assert_eq!(top(&mut app, 70, 24), seen);
        // At the end it follows.
        app.scroll = 0;
        app.entries.push(Entry::Assistant("the last".into()));
        top(&mut app, 100, 30);
        assert_eq!(app.scroll, 0);
    }

    #[tokio::test]
    async fn the_task_list_scrolls_back_at_once_and_stays_current() {
        use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        let list = |n: usize| (0..n).map(|i| nyxar_core::tools::Todo { content: format!("task{i:02} {}", "long ".repeat(30)), status: "pending".into() }).collect::<Vec<_>>();
        app.todos = list(30);
        let screen = |app: &mut App| {
            let mut term = Terminal::new(TestBackend::new(80, 20)).unwrap();
            term.draw(|f| draw(f, app)).unwrap();
            dump(&term)
        };
        let key = |code, m| Event::Key(KeyEvent::new(code, m));
        app.on_event(key(KeyCode::Char('t'), KeyModifiers::CONTROL)).await;
        assert!(screen(&mut app).contains("task00"));
        for _ in 0..30 {
            app.on_event(key(KeyCode::PageDown, KeyModifiers::NONE)).await;
            screen(&mut app);
        }
        let end = screen(&mut app);
        assert!(end.contains("task29"), "{end}");
        app.on_event(key(KeyCode::Up, KeyModifiers::NONE)).await;
        assert_ne!(screen(&mut app), end);
        app.on_event(key(KeyCode::End, KeyModifiers::NONE)).await;
        app.on_agent(nyxar_core::AgentEvent::Todos(list(31)));
        app.on_event(key(KeyCode::End, KeyModifiers::NONE)).await;
        assert!(screen(&mut app).contains("task30"));
        app.on_event(key(KeyCode::Char('t'), KeyModifiers::CONTROL)).await;
        assert!(matches!(app.overlay, Overlay::None));
    }

    #[tokio::test]
    async fn a_team_fits_any_window() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        app.entries.clear();
        let mate = |name: &str, done, report: &str| MateState { name: name.into(), task: "a part of the work".into(), calls: 12, tokens: 48_000, done, report: report.into(), ..Default::default() };
        let mut busy = mate("gemini-2.5-pro", None, "");
        busy.now = Some(("edit_file".into(), "src/a/very/long/path/that/does/not/fit/anywhere.rs".into()));
        let mut done = mate("gpt-5.1", Some(true), "All **good**.");
        done.edits.push(("src/b.rs".into(), nyxar_core::diff::diff("a\nb\n", "a\nc\nd\n", 1)));
        let mut limited = mate("qwen", None, "");
        limited.paused = true;
        app.entries.push(Entry::Team { id: "1".into(), mates: vec![busy, done, limited, mate("llama", Some(false), "returned 500")] });
        for (w, expand) in [(100, false), (100, true), (46, false), (24, true)] {
            app.expand = expand;
            let n = lay_out(&mut app, w);
            let rows: Vec<String> = app.cache.slice(0, n).iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
            let text = rows.join("\n");
            println!("{text}\n");
            assert!(rows.iter().all(|r| r.width() <= w), "{text}");
            if w == 100 {
                for part in ["Update(src/a", "12 calls · 48", "+2 −1 · 1 file", "waits for the limit", "returned 500"] {
                    assert!(text.contains(part), "{part} in {text}");
                }
                assert_eq!(text.contains("All good."), expand, "{text}");
            }
            assert!(!text.contains("……") && !text.contains("k…"), "{text}");
        }
    }

    #[test]
    fn marks_only_the_words_that_changed() {
        let of = |old: &str, new: &str| {
            let d = nyxar_core::diff::diff(old, new, 3);
            changed_words(&d.lines).into_iter().flatten().collect::<Vec<_>>()
        };
        assert_eq!(of("let a = 10;\n", "let a = 25;\n"), [8..10, 8..10]);
        assert_eq!(of("while x < n - 1 {\n", "while x < n {\n"), [12..16, 12..12]);
        assert!(of("one\n", "другое совсем\n").is_empty());
        assert!(of("a = 1\nb = 2\n", "a = 3\n").is_empty());
    }

    fn plain_app() -> App {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        App::new(cfg, store, std::env::temp_dir(), tx)
    }

    #[tokio::test]
    async fn the_model_stays_in_the_status_line() {
        let mut app = plain_app();
        app.status.model = "koboldcpp/Cydonia-24B-v4.3-heretic-v2.Q4_K_M".into();
        app.status.mode = nyxar_core::PermissionMode::Bypass;
        (app.status.context, app.status.cost) = (123_456, 12.34567);
        (app.title, app.branch) = ("A long talk about everything".into(), Some("main".into()));
        for w in [40, 50, 60, 80, 100, 120, 160, 200] {
            let line = status_line(&app, w);
            let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            println!("{text}|");
            assert_eq!(text.width(), w, "{text}");
            assert!(text.contains("Cydonia") && text.trim_end().ends_with(if w >= 100 { "$12.3457" } else { "$12.35" }), "{text}");
            assert_eq!(text.contains("Cydonia-24B-v4.3-heretic-v2.Q4_K_M"), w >= 80, "{text}");
            assert_eq!(text.contains("A long talk"), w >= 160, "{text}");
        }
        app.status.tokens_in = 32_426_764;
        for (w, there) in [(80, false), (120, true)] {
            let text: String = status_line(&app, w).spans.iter().map(|s| s.content.to_string()).collect();
            println!("{text}|");
            assert!(text.width() == w && text.contains("total 32.4M  $12.3457") == there, "{text}");
        }
        app.status.model = "gpt-5".into();
        let text: String = status_line(&app, 80).spans.iter().map(|s| s.content.to_string()).collect();
        assert!(text.contains("nyxar  gpt-5 · high") && text.contains("⎇ main"), "{text}");
    }

    #[tokio::test]
    async fn the_list_of_models_shows_own_contexts() {
        let mut app = plain_app();
        app.cfg.context_windows.insert("big-model".into(), 200_000);
        let item = |id: &str| crate::app::PickItem { key: id.into(), label: id.into(), detail: "1M context · $3 / $15 and more words".into(), group: "acme\u{0}Acme".into() };
        for (w, window) in [(100, None), (60, None), (100, Some("64k")), (60, Some("64k"))] {
            let mut p = crate::app::Picker::new(PickKind::Model, "Models", vec![item("big-model"), item("other")], "ctrl+k context");
            p.window = window.map(|w| crate::app::WindowField { provider: "acme".into(), model: "big-model".into(), typed: w.into() });
            app.overlay = Overlay::Picker(p);
            let mut term = Terminal::new(TestBackend::new(w, 20)).unwrap();
            term.draw(|f| draw(f, &mut app)).unwrap();
            let s = dump(&term);
            println!("{s}");
            assert!(s.contains("context 200k") && s.matches("context 200k").count() == 1, "{s}");
            assert_eq!(s.contains("Context of big-model: 64k▏"), window.is_some(), "{s}");
        }
    }

    #[tokio::test]
    async fn the_button_shows_its_key_and_the_sound() {
        let mut app = plain_app();
        let screen = |app: &mut App, w: u16| {
            let mut term = Terminal::new(TestBackend::new(w, 20)).unwrap();
            term.draw(|f| draw(f, app)).unwrap();
            let s = dump(&term);
            println!("{s}");
            s
        };
        assert!(screen(&mut app, 100).contains("◉ Voice  f4"));
        let b = app.voice.button;
        assert_eq!((b.x, b.y, b.height), (2, 18, 1));
        app.cfg.keys.insert("voice".into(), "ctrl+space".into());
        app.read_keys();
        assert!(screen(&mut app, 100).contains("◉ Voice  ctrl+space"));
        app.cfg.keys.clear();
        app.read_keys();
        app.begin_dictation(std::time::Instant::now());
        app.voice.levels.extend([0.1, 0.5, 1.0]);
        let s = screen(&mut app, 100);
        assert!(s.contains("0:00 ▁▁▁▁▁▂▅█") && s.contains("let go when done: f4 · enter: send · esc: cancel"), "{s}");
        for w in [60, 40, 20, 8] {
            screen(&mut app, w);
        }
        app.voice.phase = Phase::Fetching(42);
        assert!(screen(&mut app, 60).contains("↓ Voice  42%"));
        app.cfg.voice = false;
        assert!(!screen(&mut app, 60).contains("Voice"));
        app.overlay = Overlay::VoiceOffer(crate::dictate::VoiceOffer { language: crate::voice::find("ru").unwrap() });
        let s = screen(&mut app, 90);
        assert!(s.contains("Русский · Russian") && s.contains("enter download"), "{s}");
        screen(&mut app, 12);
        app.rebind(VOICE, None);
        assert!(screen(&mut app, 60).contains("Hold and speak  f4"));
    }

    #[tokio::test]
    async fn yux_sits_next_to_the_prompt() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        app.overlay = Overlay::None;
        app.pet.pose(pet::Mood::Idle, 0);
        app.input.insert_str(&"long words ".repeat(30));
        for (w, h, on, seen) in [(90, 30, true, true), (76, 14, true, true), (75, 30, true, false), (90, 13, true, false), (90, 30, false, false)] {
            app.cfg.pet = on;
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| draw(f, &mut app)).unwrap();
            assert_eq!(app.pet.visible, seen, "{w}x{h}");
            let screen = dump(&term);
            // The bottom row of the prompt ends where the bat's place begins.
            let prompt = screen.lines().find(|l| l.contains('╰')).unwrap();
            assert_eq!(prompt.trim_end().chars().count() == w as usize, !seen, "{screen}");
            assert_eq!(prompt.split('╯').nth(1).unwrap().contains('▀'), seen, "{screen}");
        }
    }

    #[tokio::test]
    async fn color_marks_the_state() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { providers: nyxar_config::builtin_providers(), budget_usd: Some(1.0), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        app.overlay = Overlay::None;
        app.entries.clear();
        let tool = |summary: &str, ok: bool, result: &str| Entry::Tool {
            id: summary.into(),
            name: "bash".into(),
            summary: summary.into(),
            done: Some((ok, result.into())),
            diff: None,
        };
        app.entries.push(tool("one", true, "fine"));
        app.entries.push(tool("two", false, "exit code 1"));
        app.entries.push(tool("three", false, "The user declined this call."));
        app.entries.push(Entry::Success("Copied.".into()));
        app.entries.push(Entry::Warning("returned 429".into()));
        app.entries.push(Entry::Error("no such host".into()));
        app.entries.push(Entry::Shell { command: "false".into(), output: Some((false, String::new())) });
        app.status.cost = 0.9;

        for theme in [Theme::dark(), Theme::light(), Theme::plain()] {
            app.theme = theme;
            let mut term = Terminal::new(TestBackend::new(90, 40)).unwrap();
            term.draw(|f| draw(f, &mut app)).unwrap();
            let screen = dump(&term);
            let buf = term.backend().buffer();
            // The color of `sign` in the row that holds `text`.
            let color = |text: &str, sign: &str| {
                let y = screen.lines().position(|l| l.contains(text)).unwrap_or_else(|| panic!("no {text} in {screen}")) as u16;
                (0..90).map(|x| &buf[(x, y)]).find(|c| c.symbol() == sign).unwrap_or_else(|| panic!("no {sign} at {text}")).fg
            };
            assert_eq!(color("(one)", "●"), theme.ok);
            assert_eq!(color("(two)", "●"), theme.err);
            assert_eq!(color("exit code 1", "✗"), theme.err);
            assert_eq!(color("(three)", "●"), theme.warn);
            assert_eq!(color("Copied.", "✓"), theme.ok);
            assert_eq!(color("returned 429", "⚠"), theme.warn);
            assert_eq!(color("no such host", "✗"), theme.err);
            assert_eq!(color("! false", "✗"), theme.err);
            assert_eq!(color("$0.90", "$"), theme.warn);
        }
    }

    #[tokio::test]
    async fn renders_chat_and_overlays() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let store = nyxar_store::Store::open_in_memory().unwrap();
        let cfg = nyxar_config::Config { providers: nyxar_config::builtin_providers(), ..Default::default() };
        let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
        app.overlay = Overlay::None;
        app.entries.push(Entry::User { text: "fix the parser bug".into(), full: None });
        app.entries.push(Entry::Assistant("Found it. The **lexer** drops the last `token`.".into()));
        let d = nyxar_core::diff::diff("a\nb\nc\n", "a\nB\nc\n", 1);
        app.entries.push(Entry::Tool {
            id: "1".into(),
            name: "edit_file".into(),
            summary: "src/lexer.rs".into(),
            done: Some((true, "Updated src/lexer.rs with 1 addition and 1 removal".into())),
            diff: Some(d),
        });
        let mut term = Terminal::new(TestBackend::new(90, 30)).unwrap();
        term.draw(|f| draw(f, &mut app)).unwrap();
        let screen = dump(&term);
        println!("{screen}");
        assert!(screen.contains("fix the parser bug"));
        assert!(screen.contains("Update"));
        assert!(screen.contains("claude-opus-5-5"));

        app.open_login();
        term.draw(|f| draw(f, &mut app)).unwrap();
        let screen = dump(&term);
        println!("{screen}");
        assert!(screen.contains("Custom endpoint"));

        // The whole link is on the screen, and the keys below it too.
        app.on_event(Event::Key(KeyCode::Enter.into())).await;
        let Overlay::SignIn(form) = &app.overlay else { panic!("no sign-in") };
        let link = form.link.clone();
        for (w, h) in [(90, 30), (60, 24), (30, 8), (6, 3)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| draw(f, &mut app)).unwrap();
            if w >= 60 {
                let screen = dump(&term);
                println!("{screen}");
                let inside: String = screen.lines().filter_map(|l| l.split('│').nth(1)).map(str::trim).collect();
                assert!(inside.contains(&link) && screen.contains("esc back"), "{screen}");
            }
        }

        app.overlay = Overlay::None;
        app.paste(&"some line\n".repeat(30)).await;
        term.draw(|f| draw(f, &mut app)).unwrap();
        assert!(dump(&term).contains("[⇲ paste #1 · 30 lines]"));

        // The menu fits any window, and the selected row stays in sight.
        let last = settings::all().len() - 1;
        for (w, h) in [(90, 30), (60, 14), (30, 8), (12, 5)] {
            for sel in 0..=last {
                app.overlay = Overlay::Settings(crate::app::SettingsMenu { sel, ..Default::default() });
                let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
                term.draw(|f| draw(f, &mut app)).unwrap();
                if w >= 60 {
                    let screen = dump(&term);
                    assert!(screen.contains(&format!("▸ {}", settings::all()[sel].label())), "{screen}");
                }
            }
        }
    }
}
