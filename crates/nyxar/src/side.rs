//! The chat next to the work: `/btw`.
//!
//! It has the same parts as the main chat, and `App` holds one of the two at a
//! time. To type, draw or handle something in the side chat, the two change
//! places for as long as that takes.

use std::collections::VecDeque;
use std::time::Instant;

use nyxar_core::{Agent, AgentEvent};
use ratatui::layout::Rect;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::app::{App, Entry, Overlay, PermissionPrompt, UiMsg};
use crate::attach;
use crate::card::Card;
use crate::i18n::tr;
use crate::input::Input;
use crate::select::Selection;
use crate::ui::Cache;

/// What makes up a chat. The fields are those of `App`.
struct Chat {
    entries: Vec<Entry>,
    input: Input,
    running: Option<JoinHandle<()>>,
    turn_started: Instant,
    text_open: bool,
    streaming_tool: Option<String>,
    thinking: bool,
    waiting: Option<Instant>,
    sent_images: bool,
    queue: VecDeque<String>,
    cache: Cache,
    sel: Selection,
    scroll: usize,
    height: usize,
    card: Option<Card>,
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            input: Input::default(),
            running: None,
            turn_started: Instant::now(),
            text_open: false,
            streaming_tool: None,
            thinking: false,
            waiting: None,
            sent_images: false,
            queue: VecDeque::new(),
            cache: Cache::default(),
            sel: Selection::default(),
            scroll: 0,
            height: 0,
            card: None,
        }
    }
}

#[derive(Default)]
pub struct Side {
    /// It is on screen. Closed, it keeps what was said.
    pub open: bool,
    /// The keys go to it.
    pub focus: bool,
    /// `App` holds this chat right now, and `chat` the main one.
    pub here: bool,
    /// Where it was drawn.
    pub area: Rect,
    /// What its answers cost.
    pub cost: f64,
    chat: Chat,
    /// The questions and answers as the model gets them.
    turns: Vec<Value>,
    /// Counts the questions, to tell late events of a stopped one.
    round: u64,
    /// A question of the main chat, which the side chat must not touch.
    held: Option<PermissionPrompt>,
}

impl Side {
    pub fn card(&self) -> Option<&Card> {
        self.chat.card.as_ref()
    }

    /// Where commands of the other chat may stand.
    pub fn shells(&mut self) -> (Option<&mut Card>, &mut Vec<Entry>) {
        (self.chat.card.as_mut(), &mut self.chat.entries)
    }
}

impl App {
    /// Exchanges the main chat and the side chat.
    pub fn swap_side(&mut self) {
        use std::mem::swap;
        let c = &mut self.side.chat;
        swap(&mut self.entries, &mut c.entries);
        swap(&mut self.input, &mut c.input);
        swap(&mut self.running, &mut c.running);
        swap(&mut self.turn_started, &mut c.turn_started);
        swap(&mut self.text_open, &mut c.text_open);
        swap(&mut self.streaming_tool, &mut c.streaming_tool);
        swap(&mut self.thinking, &mut c.thinking);
        swap(&mut self.waiting, &mut c.waiting);
        swap(&mut self.sent_images, &mut c.sent_images);
        swap(&mut self.queue, &mut c.queue);
        swap(&mut self.cache, &mut c.cache);
        swap(&mut self.sel, &mut c.sel);
        swap(&mut self.scroll, &mut c.scroll);
        swap(&mut self.height, &mut c.height);
        swap(&mut self.card, &mut c.card);
        self.side.here = !self.side.here;
        if self.side.here {
            if matches!(self.overlay, Overlay::Permission(_))
                && let Overlay::Permission(p) = std::mem::replace(&mut self.overlay, Overlay::None)
            {
                self.side.held = Some(p);
            }
        } else if let Some(p) = self.side.held.take() {
            self.overlay = Overlay::Permission(p);
        }
    }

    /// Whether typing goes to the side chat. A question in the main chat does
    /// not take the keys away, or it would be answered by accident.
    pub fn side_has_keys(&self) -> bool {
        self.side.open && self.side.focus && matches!(self.overlay, Overlay::None | Overlay::Permission(_))
    }

    /// Whether the side chat waits for an answer.
    pub fn side_is_busy(&self) -> bool {
        self.side.chat.running.is_some()
    }

    /// The selection of the other chat.
    pub fn other_selection(&mut self) -> &mut Selection {
        &mut self.side.chat.sel
    }

    pub fn open_side(&mut self) {
        self.side.open = true;
        self.side.focus = true;
    }

    pub fn close_side(&mut self) {
        self.side.open = false;
        self.side.focus = false;
        self.side.area = Rect::default();
    }

    /// Forgets the side chat: it belongs to the session.
    pub fn drop_side(&mut self) {
        if let Some(h) = self.side.chat.running.take() {
            h.abort();
        }
        self.side = Side { round: self.side.round + 1, ..Default::default() };
    }

    /// `/btw question`, typed in the main chat with its attachments.
    pub fn ask_aside(&mut self, raw: &str) {
        self.open_side();
        if raw.trim().is_empty() {
            return;
        }
        let raw = self.side.chat.input.chips.adopt(raw, &self.input.chips);
        self.swap_side();
        self.ask_or_queue(raw);
        self.swap_side();
    }

    /// Sends what was typed in the side chat.
    pub async fn submit_aside(&mut self, raw: String) {
        let (name, args) = raw.trim().split_once(char::is_whitespace).unwrap_or((raw.trim(), ""));
        match name.strip_prefix('/') {
            Some("btw") if args.trim().is_empty() => {}
            Some("btw") => self.ask_or_queue(args.trim().to_string()),
            Some("new" | "reset" | "clear" | "cls") => self.clear_aside(),
            // The other commands are about the work.
            Some(cmd) if self.commands.iter().any(|c| c.name == cmd) => {
                let args = self.input.chips.expand(args.trim());
                self.swap_side();
                let free = matches!(self.overlay, Overlay::None);
                if free {
                    self.typed_command(cmd, &args).await;
                }
                self.take_card_along();
                if !free {
                    let why = tr("First answer the question in the main chat (tab).", "Сначала ответьте на вопрос в главном чате (tab).");
                    self.close_card();
                    self.card = Some(Card::new(raw.trim().to_string(), vec![Entry::Warning(why.into())]));
                }
            }
            _ if raw.trim().starts_with('!') => {
                let command = self.input.chips.expand(raw.trim()[1..].trim());
                self.swap_side();
                self.typed_shell(&command);
                self.take_card_along();
            }
            _ => self.ask_or_queue(raw),
        }
    }

    /// Goes back to the side chat with the window of the command typed there.
    fn take_card_along(&mut self) {
        let card = self.card.take();
        self.swap_side();
        if card.is_some() {
            self.close_card();
            self.card = card;
        }
    }

    fn ask_or_queue(&mut self, raw: String) {
        self.scroll = 0;
        self.close_card();
        if self.is_running() {
            self.queue.push_back(raw);
        } else {
            self.ask(raw);
        }
    }

    /// Asks with the state of the work as it is at this moment. Nothing here
    /// waits for the agent, which is busy for as long as its turn lasts.
    fn ask(&mut self, raw: String) {
        let (message, problems) = attach::message(&self.cwd, &raw, &self.input.chips);
        self.sent_images = message["content"].as_array().is_some_and(|b| b.iter().any(|b| b["type"] == "image"));
        let (text, full) = (self.input.chips.labels(&raw), self.input.chips.expand(&raw));
        self.entries.push(Entry::User { full: (full != text).then_some(full), text });
        self.entries.extend(problems.into_iter().map(Entry::Error));
        self.side.turns.push(message);
        self.side.round += 1;

        let mut agent = Agent::new(self.provider.clone(), &self.status.provider, &self.status.model, self.cwd.clone());
        agent.messages = self.session_id.as_ref().and_then(|id| self.store.load_messages(id).ok()).unwrap_or_default();
        agent.mode = self.agent_mode.clone();
        agent.mcp = self.mcp.clone();
        agent.allow_folders = self.cfg.allow_folders.clone();
        agent.temperature = self.cfg.temperature;
        agent.fallback = self.fallback.clone();
        agent.effort = "low".into();
        let (turns, round, ui) = (self.side.turns.clone(), self.side.round, self.ui_tx.clone());
        self.turn_started = Instant::now();
        self.thinking = true;
        self.text_open = false;
        self.running = Some(tokio::spawn(async move {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let out = ui.clone();
            let pass = tokio::spawn(async move {
                while let Some(e) = rx.recv().await {
                    let _ = out.send(UiMsg::Side(round, e));
                }
            });
            if let Err(e) = agent.aside(turns, &tx).await {
                let _ = tx.send(AgentEvent::Error(format!("{e:#}")));
            }
            drop(tx);
            let _ = pass.await;
            let _ = ui.send(UiMsg::Side(round, AgentEvent::Done));
        }));
    }

    pub fn on_side(&mut self, round: u64, e: AgentEvent) {
        if round != self.side.round {
            return;
        }
        match e {
            AgentEvent::Usage { model, turn, cost_usd, .. } => {
                self.side.cost += cost_usd;
                self.status.cost += cost_usd;
                self.count_usage(&model, &turn, cost_usd);
            }
            AgentEvent::Done => {
                self.swap_side();
                self.end_round();
                self.running = None;
                if let Some(next) = self.queue.pop_front() {
                    self.ask(next);
                }
                self.swap_side();
            }
            e => {
                self.swap_side();
                self.on_agent(e);
                self.swap_side();
            }
        }
    }

    /// Keeps what was answered for the questions to come.
    pub fn end_round(&mut self) {
        self.side.round += 1;
        self.thinking = false;
        self.text_open = false;
        self.streaming_tool = None;
        self.waiting = None;
        self.sent_images = false;
        let mut parts: Vec<&str> = self
            .entries
            .iter()
            .rev()
            .take_while(|e| !matches!(e, Entry::User { .. }))
            .filter_map(|e| if let Entry::Assistant(s) = e { Some(s.trim()) } else { None })
            .filter(|s| !s.is_empty())
            .collect();
        parts.reverse();
        if parts.is_empty() {
            // Without an answer the question would stand next to the following one.
            self.side.turns.pop();
        } else {
            self.side.turns.push(json!({"role": "assistant", "content": [{"type": "text", "text": parts.join("\n\n")}]}));
        }
    }

    pub fn clear_aside(&mut self) {
        if let Some(h) = self.running.take() {
            h.abort();
            self.end_round();
        }
        self.queue.clear();
        self.card = None;
        self.entries.clear();
        self.side.turns.clear();
        self.scroll = 0;
    }

    /// A finished question for the pictures.
    #[cfg(test)]
    pub fn stage_aside(&mut self, question: &str, rest: Vec<Entry>) {
        self.open_side();
        self.side.chat.entries.push(Entry::User { text: question.into(), full: None });
        self.side.chat.entries.extend(rest);
    }

    /// What an empty side chat says about itself.
    pub fn side_hint() -> &'static str {
        tr(
            "Ask anything about the work or the code. The answer comes right away, and the main chat goes on without it.",
            "Спрашивайте о работе или о коде. Ответ приходит сразу, а главный чат продолжает работу и об этом разговоре не знает.",
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use anyhow::Result;
    use async_trait::async_trait;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use nyxar_core::{Decision, PermissionRequest};
    use nyxar_providers::{ChatRequest, ChatResponse, ModelInfo, Provider, StopReason, StreamEvent, Usage, user_text};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

    use super::*;

    /// Says back the last thing it was asked; "wait" never gets an answer.
    #[derive(Default)]
    struct Echo(Mutex<Vec<ChatRequest>>);

    #[async_trait]
    impl Provider for Echo {
        fn id(&self) -> &str {
            "test"
        }
        async fn chat(&self, req: &ChatRequest, out: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
            self.0.lock().unwrap().push(req.clone());
            let last = req.messages.last().unwrap()["content"].as_array().unwrap().last().unwrap()["text"].as_str().unwrap().to_string();
            anyhow::ensure!(last != "fail", "test returned 400: no");
            if last == "wait" {
                std::future::pending::<()>().await;
            }
            let text = format!("answer to {last}");
            let _ = out.send(StreamEvent::Text(text.clone()));
            Ok(ChatResponse {
                content: vec![json!({"type": "text", "text": text})],
                stop_reason: StopReason::EndTurn,
                usage: Usage { input_tokens: 1000, output_tokens: 1000, ..Default::default() },
                model: "claude-opus-5-5".into(),
            })
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>> {
            Ok(vec![])
        }
    }

    struct Stage {
        app: App,
        rx: UnboundedReceiver<UiMsg>,
        model: Arc<Echo>,
    }

    impl Stage {
        fn new() -> Self {
            let (tx, rx) = mpsc::unbounded_channel();
            let store = nyxar_store::Store::open_in_memory().unwrap();
            let cfg = nyxar_config::Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
            let mut app = App::new(cfg, store, std::env::temp_dir(), tx);
            let model = Arc::new(Echo::default());
            app.provider = model.clone();
            app.theme.plain = true;
            Self { app, rx, model }
        }

        /// A turn of the main chat that has the agent and does not end.
        async fn work(&mut self) {
            let agent = self.app.agent.clone();
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.app.running = Some(tokio::spawn(async move {
                let _agent = agent.lock().await;
                let _ = tx.send(());
                std::future::pending::<()>().await;
            }));
            rx.await.unwrap();
        }

        async fn key(&mut self, code: KeyCode) {
            self.app.on_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE))).await;
        }

        async fn say(&mut self, text: &str) {
            for c in text.chars() {
                self.key(KeyCode::Char(c)).await;
            }
            self.key(KeyCode::Enter).await;
        }

        async fn mouse(&mut self, kind: MouseEventKind, (column, row): (u16, u16)) {
            self.app.on_event(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })).await;
        }

        /// Handles what comes from the tasks until the side chat is quiet.
        async fn settle(&mut self) {
            while self.app.side_is_busy() {
                let m = tokio::time::timeout(Duration::from_secs(5), self.rx.recv()).await.expect("no answer").unwrap();
                self.app.on_msg(m);
            }
        }

        fn draw(&mut self, w: u16, h: u16) -> String {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| crate::ui::draw(f, &mut self.app)).unwrap();
            let b = term.backend().buffer();
            (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect::<String>() + "\n").collect()
        }

        fn said(&self) -> String {
            let of = |e: &Entry| match e {
                Entry::User { text, .. } => format!("> {text}"),
                Entry::Assistant(s) => s.clone(),
                Entry::Error(_) => "error".into(),
                Entry::Warning(s) => s.clone(),
                _ => "?".into(),
            };
            self.app.side.chat.entries.iter().map(of).collect::<Vec<_>>().join("\n")
        }
    }

    #[tokio::test]
    async fn the_price_is_counted_again_while_the_side_chat_answers() {
        let mut s = Stage::new();
        s.app.count_usage("claude-opus-5-5", &Usage { input_tokens: 1_000_000, ..Default::default() }, 0.0);
        s.say("/btw one").await;
        assert!(s.app.side_is_busy() && s.app.side_has_keys() && !s.app.is_running());
        s.key(KeyCode::F(3)).await;
        assert_eq!((s.app.status.cost, s.app.side.cost), (4.0, 0.0));
        let card = s.app.side.chat.card.as_ref().expect("a window in the side chat");
        assert!(matches!(&card.entries[0], Entry::Success(t) if t.contains("$4.0000")));
        // What the answer costs comes on top.
        s.settle().await;
        assert!(s.app.side.cost > 0.0 && s.app.status.cost == 4.0 + s.app.side.cost);
    }

    #[tokio::test]
    async fn answers_while_the_work_goes_on() {
        let mut s = Stage::new();
        s.app.on_agent(AgentEvent::Message(user_text("build it")));
        s.work().await;
        let before = s.app.entries.len();
        s.say("/btw one").await;
        s.settle().await;
        assert!(s.app.is_running() && s.app.side_has_keys());
        assert_eq!(s.app.entries.len(), before);
        // The panel has the keys, so the next question needs no command.
        s.say("two").await;
        s.settle().await;
        assert_eq!(s.said(), "> one\nanswer to one\n> two\nanswer to two");
        assert!(s.app.queue.is_empty());
        {
            let seen = s.model.0.lock().unwrap();
            let last = serde_json::to_string(&seen[1].messages).unwrap();
            let at = |what: &str| last.find(what).unwrap_or_else(|| panic!("no {what} in {last}"));
            assert!(at("build it") < at("side_chat") && at("side_chat") < at("answer to one") && at("answer to one") < at("two"));
        }
        // What it cost is counted, also after the next answer in the main chat.
        let cost = s.app.side.cost;
        assert!(cost > 0.0 && s.app.status.cost == cost);
        s.app.on_agent(AgentEvent::Usage { model: "m".into(), turn: Usage::default(), cost_usd: 1.0, total_cost_usd: 1.0, context_tokens: 5 });
        assert_eq!(s.app.status.cost, 1.0 + cost);
        assert_eq!(s.app.store.load_messages(s.app.session_id.as_ref().unwrap()).unwrap().len(), 1);

        // Tab goes to the main chat, where a prompt still waits for its turn.
        s.key(KeyCode::Tab).await;
        s.say("then this").await;
        assert_eq!(s.app.queue, ["then this"]);
        // Closed and opened again, it still knows what was said.
        s.key(KeyCode::Tab).await;
        s.key(KeyCode::Esc).await;
        assert!(!s.app.side.open && s.app.is_running());
        s.say("/btw").await;
        assert!(s.app.side_has_keys() && s.said().ends_with("answer to two"));
        s.say("/new").await;
        assert!(s.said().is_empty() && s.app.session_id.is_some());
    }

    #[tokio::test]
    async fn stops_and_goes_on_after_a_failure() {
        let mut s = Stage::new();
        s.say("/btw wait").await;
        s.say("later").await;
        tokio::task::yield_now().await;
        // Esc stops the answer first; what waited goes back to the prompt.
        s.key(KeyCode::Esc).await;
        assert!(s.app.side.open && !s.app.side_is_busy());
        assert_eq!(s.app.side.chat.input.text(), "later");
        s.key(KeyCode::Enter).await;
        s.settle().await;
        s.say("fail").await;
        s.settle().await;
        s.say("again").await;
        s.settle().await;
        assert!(s.said().ends_with("answer to later\n> fail\nerror\n> again\nanswer to again"), "{}", s.said());
        let last = s.model.0.lock().unwrap().last().unwrap().messages.clone();
        let roles: Vec<&str> = last.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "user"], "{last:?}");
    }

    #[tokio::test]
    async fn a_question_of_the_work_is_not_answered_by_typing_here() {
        let mut s = Stage::new();
        s.work().await;
        s.say("/btw").await;
        let (reply, mut answer) = tokio::sync::oneshot::channel();
        let req = PermissionRequest { who: None, tool: "bash".into(), summary: "rm".into(), detail: "rm x".into(), outside: None, reply };
        s.app.on_agent(AgentEvent::Permission(req));
        s.say("yes 1").await;
        s.settle().await;
        s.say("/settings").await;
        s.key(KeyCode::F(1)).await;
        assert!(s.said().ends_with("answer to yes 1"));
        assert!(answer.try_recv().is_err() && matches!(s.app.overlay, Overlay::Permission(_)));
        let screen = s.draw(120, 30);
        assert!(screen.contains("tab: answer the question") && screen.contains("nyxar has a question"), "{screen}");
        s.key(KeyCode::Tab).await;
        s.key(KeyCode::Enter).await;
        assert!(matches!(answer.try_recv(), Ok(Decision::AllowOnce)));
    }

    #[tokio::test]
    async fn fits_any_window_and_follows_the_mouse() {
        let mut s = Stage::new();
        s.app.entries.push(Entry::Assistant((0..60).map(|i| format!("left{i:02}\n\n")).collect()));
        s.app.input.insert_str("half a thought");
        s.app.ask_aside("");
        assert!(s.draw(120, 30).contains("Ask anything about"));
        s.app.side.chat.entries.push(Entry::Assistant((0..60).map(|i| format!("right{i:02}\n\n")).collect()));
        let screen = s.draw(120, 30);
        println!("{screen}");
        assert!(["left59", "right59", "half a thought"].iter().all(|x| screen.contains(x)), "{screen}");

        // The wheel moves the chat under the pointer.
        s.mouse(MouseEventKind::ScrollUp, (100, 5)).await;
        assert_eq!((s.app.scroll, s.app.side.chat.scroll), (0, 3));
        s.mouse(MouseEventKind::ScrollUp, (5, 5)).await;
        assert_eq!((s.app.scroll, s.app.side.chat.scroll), (3, 3));
        // So does a click, which also takes the keys along.
        s.mouse(MouseEventKind::Down(MouseButton::Left), (5, 5)).await;
        s.mouse(MouseEventKind::Up(MouseButton::Left), (5, 5)).await;
        assert!(!s.app.side_has_keys());
        s.key(KeyCode::Char('!')).await;
        assert_eq!(s.app.input.text(), "half a thought!");
        s.mouse(MouseEventKind::Down(MouseButton::Left), (100, 5)).await;
        assert!(s.app.side_has_keys());

        let below = s.draw(60, 30);
        println!("{below}");
        let at = |what: &str| below.find(what).unwrap_or_else(|| panic!("no {what} in {below}"));
        assert!(at("left5") < at("btw") && at("btw") < at("right5"));
        // In a tiny window one of them has all of it.
        let only = s.draw(60, 16);
        assert!(only.contains("right5") && !only.contains("left5"), "{only}");
        s.key(KeyCode::Tab).await;
        let only = s.draw(60, 16);
        assert!(!only.contains("right5") && only.contains("left5"), "{only}");
        for (w, h) in [(1, 1), (12, 5), (30, 8), (79, 24), (80, 6), (80, 24), (250, 70)] {
            for focus in [false, true] {
                s.app.side.focus = focus;
                s.draw(w, h);
            }
        }
    }
}
