//! What a chat used, and its price counted again with the prices of today.

use std::collections::BTreeMap;

use nyxar_core::{cost_usd, price_per_mtok, set_prices};
use nyxar_providers::Usage;
use nyxar_store::{Older, Store, Used};

use crate::app::App;
use crate::i18n::tr;
use crate::text::tokens;

pub fn noted(u: &Usage) -> Used {
    Used { input: u.input_tokens, cache_read: u.cache_read_tokens, cache_write: u.cache_write_tokens, output: u.output_tokens }
}

/// The tokens of one chat and what they cost, main and side chat and all
/// helpers together.
#[derive(Default, Clone, Debug)]
pub struct Ledger {
    used: BTreeMap<String, (Usage, f64)>,
    old: Option<Older>,
}

/// What the tokens from before the notes cost with a share from the cache.
fn cost_of_old(old: &Older, cached: f64) -> f64 {
    let read = ((old.input as f64 * cached).round() as u64).min(old.input);
    cost_usd(&old.model, &Usage { input_tokens: old.input - read, output_tokens: old.output, cache_read_tokens: read, cache_write_tokens: 0 })
}

impl Ledger {
    pub fn load(store: &Store, id: &str) -> Self {
        let _ = store.note_older();
        let usage = |u: Used| Usage { input_tokens: u.input, output_tokens: u.output, cache_read_tokens: u.cache_read, cache_write_tokens: u.cache_write };
        let used = store.usage(id).unwrap_or_default().into_iter().map(|(model, u, cost)| (model, (usage(u), cost))).collect();
        Self { used, old: store.older_usage(id).ok().flatten() }
    }

    pub fn add(&mut self, model: &str, u: &Usage, cost: f64) {
        let (used, sum) = self.used.entry(model.to_string()).or_default();
        used.add(u);
        *sum += cost;
    }

    fn total(&self) -> f64 {
        self.used.values().map(|(_, cost)| cost).sum::<f64>() + self.old.as_ref().map_or(0.0, |o| o.cost)
    }

    /// Counts the noted tokens at the prices of now. Those of a model without
    /// a price keep their cost.
    fn reprice(&mut self) {
        for (model, (used, cost)) in &mut self.used {
            if price_per_mtok(model).is_some() {
                *cost = cost_usd(model, used);
            }
        }
    }

    /// The same for the tokens from before the notes, see `App::recount`.
    fn reprice_old(&mut self, named: Option<f64>, back: bool, measured: Option<f64>) {
        let Some(old) = &mut self.old else { return };
        if back || named.is_some() {
            old.keep = back;
            old.cached = named;
        }
        let known = price_per_mtok(&old.model).is_some() && !old.keep;
        old.cost = if known { cost_of_old(old, old.cached.or(measured).unwrap_or(0.0)) } else { old.recorded };
    }

    fn save(&self, store: &Store, id: &str) {
        let _ = store.set_costs(id, self.used.iter().map(|(m, (_, cost))| (m.as_str(), *cost)), self.old.as_ref());
    }

    /// Input tokens from the cache, when that is known for all of the chat.
    pub fn cached(&self) -> Option<u64> {
        self.old.is_none().then(|| self.used.values().map(|(u, _)| u.cache_read_tokens).sum())
    }

    fn models(&self) -> impl Iterator<Item = &str> {
        let used = self.used.iter().filter(|(_, (u, _))| u.context_tokens() > 0).map(|(m, _)| m.as_str());
        used.chain(self.old.iter().map(|o| o.model.as_str()))
    }
}

/// Reads `90` or `90%` as a share from 0 to 1.
fn share(typed: &str) -> Option<f64> {
    let n = typed.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>().ok()?;
    (0.0..=100.0).contains(&n).then_some(n / 100.0)
}

fn percent(share: f64) -> String {
    format!("{}%", (share * 1000.0).round() / 10.0)
}

/// Whether two names stand for one model. Providers may add their own name in
/// front, or answer with the date of the version at the end.
fn same_model(a: &str, b: &str) -> bool {
    let short = |m: &str| m.rsplit('/').next().unwrap_or_default().to_lowercase();
    let (a, b) = (short(a), short(b));
    let (long, start) = if a.len() > b.len() { (a, b) } else { (b, a) };
    let Some(rest) = long.strip_prefix(&start).filter(|_| !start.is_empty()) else { return false };
    let date = |d: &str| d.chars().filter(char::is_ascii_digit).count() >= 4 && d.chars().all(|c| c.is_ascii_digit() || c == '-');
    rest.is_empty() || rest.strip_prefix(['-', '@']).is_some_and(|r| r == "latest" || date(r))
}

/// How much of the input of a model came from the cache in the chats that have
/// it noted. None until there is enough to tell.
fn measured(store: &Store, model: &str) -> Option<f64> {
    const ENOUGH: u64 = 500_000;
    let rows = store.cached_input().unwrap_or_default();
    let (cached, all) = rows.iter().filter(|(m, ..)| same_model(m, model)).fold((0, 0), |(c, a), (_, cached, all)| (c + cached, a + all));
    (all >= ENOUGH).then(|| cached as f64 / all as f64)
}

impl App {
    /// Changes the costs in this chat, in its stored copy and for the budget.
    /// False while a turn runs: what it used is not all here yet.
    fn count_again(&mut self, change: impl Fn(&mut Ledger)) -> bool {
        let agent = self.agent.clone();
        let Some(mut agent) = agent.try_lock().ok().filter(|_| !self.is_running()) else { return false };
        change(&mut self.ledger);
        self.status.cost = self.ledger.total();
        agent.total_cost = self.status.cost;
        // It is a part of the sum above from here on.
        self.side.cost = 0.0;
        // A copy of a session holds only what was used since it was made.
        if let Some(id) = &self.session_id {
            let mut stored = Ledger::load(&self.store, id);
            change(&mut stored);
            stored.save(&self.store, id);
        }
        true
    }

    /// Applies the prices, also to what this chat has used so far.
    pub fn reprice(&mut self) {
        set_prices(&self.cfg.prices, &self.cfg.cache_prices);
        if !self.count_again(Ledger::reprice) {
            self.notice(tr("The new price counts from the next turn.", "Новая цена действует со следующего запроса."));
        }
    }

    /// `/recount`, `/recount 90` with the share of the cache in percent, or
    /// `/recount back` for the cost as it was recorded.
    pub fn recount(&mut self, typed: &str) {
        let named = share(typed);
        let back = matches!(typed.trim().to_lowercase().as_str(), "back" | "назад" | "indietro");
        if named.is_none() && !back && !typed.trim().is_empty() {
            return self.warn(tr("Enter the share of input from the cache in percent: /recount 90", "Введите долю входа из кэша в процентах: /recount 90"));
        }
        let models: Vec<&str> = self.ledger.models().collect();
        if models.is_empty() {
            return self.notice(tr("Nothing to count yet.", "Считать пока нечего."));
        }
        let unknown: Vec<&str> = models.iter().filter(|m| price_per_mtok(m).is_none()).copied().collect();
        let no_price = (!unknown.is_empty()).then(|| format!("{}: {}", tr("No price is set for this model, enter it in f2", "Не задана цена модели, введите её в f2"), unknown.join(", ")));
        if let Some(why) = no_price.clone().filter(|_| unknown.len() == models.len() && !back) {
            return self.warn(why);
        }
        let measured = self.ledger.old.as_ref().and_then(|o| measured(&self.store, &o.model));
        let was = self.status.cost;
        let change = |ledger: &mut Ledger| {
            ledger.reprice();
            ledger.reprice_old(named, back, measured);
        };
        if !self.count_again(change) {
            return self.warn("Wait until the current turn ends.");
        }

        let mut lines = vec![];
        if let Some(old) = &self.ledger.old {
            lines.push(format!(
                "{}: {} · {}",
                tr("Input tokens without a record of the cache", "Токены на входе, для которых доля кэша не записана"),
                tokens(old.input),
                old.model
            ));
            if old.keep || price_per_mtok(&old.model).is_none() {
                lines.push(format!("{}: ${:.4}", tr("Their cost is left as it was recorded", "Их цена оставлена такой, какой была записана"), old.recorded));
            } else {
                lines.push(match (old.cached, measured) {
                    (Some(share), _) => format!("{}: {}", tr("Counted as read from the cache, as you set it", "Посчитано как взятое из кэша, по вашему значению"), percent(share)),
                    (None, Some(share)) => format!(
                        "{}: {}. {}",
                        tr("Counted as read from the cache, as in your newer chats with this model", "Посчитано как взятое из кэша, как в новых чатах с этой моделью"),
                        percent(share),
                        tr("Another share: /recount 90", "Другая доля: /recount 90")
                    ),
                    (None, None) => format!(
                        "{} ${:.4}. {}",
                        tr("Counted at the full price. If all of it came from the cache, it was", "Посчитано по полной цене. Если всё было из кэша, вышло"),
                        cost_of_old(old, 1.0),
                        tr("Look up the share at your provider and enter it: /recount 90", "Посмотрите долю у провайдера и введите её: /recount 90")
                    ),
                });
                if (old.cost - old.recorded).abs() >= 0.00005 {
                    lines.push(format!(
                        "{} ${:.4}. {}",
                        tr("Recorded at the time:", "Тогда было записано:"),
                        old.recorded,
                        tr("If another model did the work, bring it back: /recount back", "Если работала другая модель, верните эту сумму: /recount back")
                    ));
                }
            }
        } else if named.is_some() || back {
            lines.push(tr("This chat is counted exactly, there is nothing to set by hand.", "Этот чат посчитан точно, вручную задавать нечего.").into());
        }
        if let Some(n) = self.ledger.cached() {
            let (all, out) = self.ledger.used.values().fold((0, 0), |(i, o), (u, _)| (i + noted(u).all_input(), o + u.output_tokens));
            lines.push(format!("{}: {} · {}: {} · {}: {}", tr("Input", "Вход"), tokens(all), tr("from the cache", "из кэша"), tokens(n), tr("output", "выход"), tokens(out)));
        }

        self.success(format!("{}: ${was:.4} → ${:.4}", tr("Counted again", "Цена пересчитана"), self.status.cost));
        lines.into_iter().for_each(|l| self.notice(l));
        if let Some(why) = no_price {
            self.warn(why);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::app::Entry;
    use nyxar_config::Config;

    /// Held by a test that sets prices: all of the program shares them.
    pub static PRICES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    const MODEL: &str = "recount-maker/m1";

    fn app() -> App {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let cfg = Config { provider: "ollama".into(), model: MODEL.into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        App::new(cfg, Store::open_in_memory().unwrap(), std::env::temp_dir(), tx)
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} is not {b}");
    }

    fn said(app: &mut App, typed: &str) -> String {
        let from = app.entries.len();
        app.recount(typed);
        let text = |e: &Entry| match e {
            Entry::Notice(s) | Entry::Success(s) | Entry::Warning(s) => s.clone(),
            _ => String::new(),
        };
        let out = app.entries[from..].iter().map(text).collect::<Vec<_>>().join("\n");
        println!("{out}\n");
        out
    }

    fn stored(app: &App) -> f64 {
        app.store.get(app.session_id.as_ref().unwrap()).unwrap().unwrap().cost_usd
    }

    #[test]
    fn reads_a_share() {
        for (typed, want) in [("90", Some(0.9)), (" 87,5 % ", Some(0.875)), ("0", Some(0.0)), ("101", None), ("-1", None), ("most", None), ("NaN", None)] {
            assert_eq!(share(typed), want, "{typed}");
        }
    }

    #[tokio::test]
    async fn counts_a_chat_again() {
        let _alone = PRICES.lock().await;
        let mut app = app();
        assert!(said(&mut app, "").contains("Nothing to count"));
        let id = app.store.create_session("", "", "ollama", MODEL).unwrap();
        app.session_id = Some(id.clone());
        let turn = Usage { input_tokens: 100_000, output_tokens: 1_000, cache_read_tokens: 900_000, cache_write_tokens: 0 };
        app.count_usage(MODEL, &turn, 0.0);
        assert!(said(&mut app, "").contains("No price is set") && app.status.cost == 0.0);

        // A new price counts at once, for what was used before too.
        app.cfg.prices.insert(MODEL.into(), [0.048, 0.288]);
        app.reprice();
        let tenth = 0.0048 + 0.00432 + 0.000288;
        near(app.status.cost, tenth);
        near(stored(&app), tenth);

        // Prices that changed while another chat was open: the sum of this one
        // is still the old one, and it must not go below nothing.
        app.store.set_costs(&id, [(MODEL, 0.0)], None).unwrap();
        app.resume(&id).await;
        near(app.status.cost, 0.0);
        app.cfg.prices.insert(MODEL.into(), [0.024, 0.144]);
        app.reprice();
        near(app.status.cost, tenth / 2.0);
        near(stored(&app), tenth / 2.0);
        app.cfg.prices.insert(MODEL.into(), [0.048, 0.288]);

        // A wrong sum is put right, in the chat, in its file and for the budget.
        app.cfg.cache_prices.insert(MODEL.into(), 0.0045);
        nyxar_core::set_prices(&app.cfg.prices, &app.cfg.cache_prices);
        (app.status.cost, app.side.cost) = (5.0, 1.0);
        let exact = 0.0048 + 0.00405 + 0.000288;
        let text = said(&mut app, "");
        assert!(text.contains("$5.0000 → $0.0091") && text.contains("from the cache: 900.0k"), "{text}");
        for cost in [app.status.cost, stored(&app), app.agent.lock().await.total_cost] {
            near(cost, exact);
        }
        assert_eq!(app.side.cost, 0.0);
        said(&mut app, "50");
        near(app.status.cost, exact);
        assert!(said(&mut app, "lots").contains("/recount 90"));

        // While an answer is written the sum is not touched.
        let held = app.agent.clone();
        let held = held.lock().await;
        app.status.cost = 7.0;
        assert!(said(&mut app, "").contains("Wait until") && app.status.cost == 7.0);
        drop(held);

        // The chat comes back with what it used.
        app.resume(&id).await;
        app.status.cost = 7.0;
        said(&mut app, "");
        near(app.status.cost, exact);
    }

    #[tokio::test]
    async fn an_old_chat_takes_the_share_of_the_newer_ones() {
        const OLD: &str = "claude-opus-5-5";
        let mut app = app();
        // As versions before this one left it: totals and nothing else.
        let old = |app: &App| {
            let id = app.store.create_session("", "", "ollama", OLD).unwrap();
            app.store.add_usage(&id, OLD, Used { input: 1_000_000, ..Default::default() }, 4.0).unwrap();
            app.store.forget_usage(&id).unwrap();
            id
        };
        let first = old(&app);
        app.resume(&first).await;
        let text = said(&mut app, "");
        assert!(text.contains("full price") && text.contains("$0.2000"), "{text}");
        near(app.status.cost, 4.0);
        assert!(said(&mut app, "87,5").contains("87.5%"));
        // Whoever worked with another model gets the old sum back.
        assert!(said(&mut app, "50%").contains("Recorded at the time: $4.0000"));
        near(app.status.cost, 2.0 + 0.1);
        for typed in ["back", ""] {
            said(&mut app, typed);
            near(app.status.cost, 4.0);
            near(stored(&app), 4.0);
        }
        said(&mut app, "50");

        // The share stays, whatever model goes on with the chat.
        app.count_usage("claude-sonnet-5-5", &Usage { input_tokens: 1_000_000, ..Default::default() }, 2.0);
        app.store.set_model(&first, "ollama", "claude-sonnet-5-5").unwrap();
        app.resume(&first).await;
        said(&mut app, "");
        near(app.status.cost, 2.1 + 2.0);
        near(stored(&app), 4.1);

        // The provider answers with the date of the version in the name.
        let newer = app.store.create_session("", "", "ollama", OLD).unwrap();
        app.store.add_usage(&newer, "claude-opus-5-5-20260801", Used { input: 200_000, cache_read: 800_000, ..Default::default() }, 0.0).unwrap();
        let second = old(&app);
        app.resume(&second).await;
        assert!(said(&mut app, "").contains("80%"));
        near(app.status.cost, 0.8 + 0.16);

        // A copy costs what was used since, and never less than nothing.
        app.command("fork", "").await;
        near(stored(&app), 0.0);
        said(&mut app, "");
        near(app.status.cost, 0.96);
        near(stored(&app), 0.0);
    }

    #[tokio::test]
    async fn a_cost_without_a_price_is_not_lost() {
        let mut app = app();
        let id = app.store.create_session("", "", "ollama", "unpriced-local").unwrap();
        app.store.add_usage(&id, "claude-opus-5-5", Used { input: 1_000_000, ..Default::default() }, 4.0).unwrap();
        app.store.forget_usage(&id).unwrap();
        app.resume(&id).await;
        app.count_usage("claude-opus-5-5", &Usage { input_tokens: 25_000, ..Default::default() }, 0.0);
        app.count_usage("another-unpriced", &Usage { input_tokens: 25_000, ..Default::default() }, 0.5);
        let text = said(&mut app, "");
        assert!(text.contains("left as it was recorded: $4.0000") && text.contains("another-unpriced, unpriced-local"), "{text}");
        near(app.status.cost, 4.0 + 0.1 + 0.5);
        near(stored(&app), 4.6);
    }

    #[test]
    fn names_of_one_model() {
        for (a, b) in [("gpt-5", "gpt-5-2025-08-07"), ("anthropic/claude-opus-5-5", "claude-opus-5-5-20260801"), ("qwen/Qwen4", "qwen4"), ("x-latest", "x")] {
            assert!(same_model(a, b) && same_model(b, a), "{a} {b}");
        }
        for (a, b) in [("gpt-5", "gpt-5-mini"), ("claude-opus-5", "claude-opus-5-5"), ("gpt-5", "gpt-5.1"), ("", "gpt-5"), ("m", "m-7b-2025")] {
            assert!(!same_model(a, b) && !same_model(b, a), "{a} {b}");
        }
    }

    #[tokio::test]
    async fn a_long_hint_is_not_cut_at_the_edge() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = app();
        app.notice("word ".repeat(30) + "last");
        let mut screen = Terminal::new(TestBackend::new(60, 30)).unwrap();
        screen.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let shown: String = screen.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(shown.contains("last") && shown.matches("word").count() == 30);
    }

    #[tokio::test]
    async fn the_key_opens_a_window_with_the_sum() {
        use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
        let mut app = app();
        app.count_usage("claude-opus-5-5", &Usage { input_tokens: 1_000_000, ..Default::default() }, 0.0);
        app.on_event(Event::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE))).await;
        near(app.status.cost, 4.0);
        let card = app.card.as_ref().expect("a window");
        assert!(card.title == "/recount" && matches!(&card.entries[0], Entry::Success(s) if s.contains("$4.0000")));
    }
}
