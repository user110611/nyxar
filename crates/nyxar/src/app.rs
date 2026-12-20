//! Application state and behaviour of the interactive interface.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use nyxar_config::{Config, ProviderEntry, ProviderKind, Secrets, mask_key};
use nyxar_core::diff::DiffSummary;
use nyxar_core::tools::{Todo, call_summary};
use nyxar_core::{Agent, AgentEvent, Decision, PermissionMode, PermissionRequest, generate_title};
use nyxar_mcp::McpHub;
use nyxar_providers::{
    ChatRequest, ChatResponse, ModelInfo, Provider, SharedProvider, StreamEvent, anthropic_models, build_provider, user_text,
};
use nyxar_store::Store;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::task::JoinHandle;

use crate::commands::{self, Command};
use crate::i18n::{self, t};
use crate::input::Input;
use crate::theme::Theme;

pub enum Entry {
    Banner,
    User(String),
    Assistant(String),
    Thinking(String),
    Tool { id: String, name: String, summary: String, done: Option<(bool, String)>, diff: Option<DiffSummary> },
    Notice(String),
    Error(String),
    Shell { command: String, output: Option<(bool, String)> },
    /// An answer that is not part of the conversation (/btw, /compare).
    Aside { title: String, body: String },
}

#[derive(Clone)]
pub struct PickItem {
    pub key: String,
    pub label: String,
    pub detail: String,
    pub group: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    Model,
    Resume,
    Rewind,
    History,
    Provider,
}

pub struct Picker {
    pub kind: PickKind,
    pub title: String,
    pub items: Vec<PickItem>,
    pub filter: String,
    pub sel: usize,
    pub hint: String,
    pub armed: Option<String>,
    pub loading: usize,
}

impl Picker {
    pub fn new(kind: PickKind, title: &str, items: Vec<PickItem>, hint: &str) -> Self {
        Self { kind, title: title.into(), items, filter: String::new(), sel: 0, hint: hint.into(), armed: None, loading: 0 }
    }

    pub fn visible(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                self.filter.is_empty()
                    || commands::fuzzy(&format!("{} {} {}", i.label, i.detail, i.group), &self.filter)
            })
            .map(|(n, _)| n)
            .collect()
    }

    pub fn selected(&self) -> Option<&PickItem> {
        let v = self.visible();
        v.get(self.sel).map(|&i| &self.items[i])
    }
}

pub struct Field {
    pub label: String,
    pub value: String,
    pub masked: bool,
}

pub struct LoginForm {
    pub provider: String,
    pub title: String,
    pub fields: Vec<Field>,
    pub focus: usize,
    pub message: Option<String>,
    pub custom: bool,
}

pub struct PermissionPrompt {
    pub req: PermissionRequest,
    pub sel: usize,
    pub note: Option<String>,
}

pub enum Overlay {
    None,
    Picker(Picker),
    Login(LoginForm),
    Permission(PermissionPrompt),
    Text { title: String, body: String, scroll: usize },
}

pub enum UiMsg {
    Agent(AgentEvent),
    Models { provider: String, result: Result<Vec<ModelInfo>, String> },
    Title(String),
    LoginTest(String),
    Aside { title: String, body: String },
    ShellDone { output: String, ok: bool },
    Mcp(Arc<McpHub>),
    Doctor(String),
}

/// A provider that only tells the user to connect one.
struct NoProvider(String);

#[async_trait]
impl Provider for NoProvider {
    fn id(&self) -> &str {
        "none"
    }
    async fn chat(&self, _req: &ChatRequest, _e: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
        bail!("{}", self.0)
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(vec![])
    }
}

pub fn make_provider(cfg: &Config, id: &str) -> Result<SharedProvider> {
    let entry = cfg.provider_entry(id).ok_or_else(|| anyhow!("unknown provider {id}"))?;
    let key = Secrets::get(id, Some(entry)).map(|k| k.0);
    if key.is_none() && !entry.key_optional && entry.kind != ProviderKind::Anthropic {
        bail!("No API key for {}. Run /login to add one.", entry.label);
    }
    build_provider(id, entry, key)
}

pub fn key_status(id: &str, entry: &ProviderEntry) -> String {
    match Secrets::get(id, Some(entry)) {
        Some((k, nyxar_config::KeySource::Keychain)) => format!("{}  {}", t("connected"), mask_key(&k)),
        Some((k, nyxar_config::KeySource::Env)) => format!("{}  {}", t("from env"), mask_key(&k)),
        None if entry.key_optional => t("no key needed").to_string(),
        None => t("not connected").to_string(),
    }
}

pub struct Status {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub mode: PermissionMode,
    pub cost: f64,
    pub context: u64,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

pub struct App {
    pub cfg: Config,
    pub theme: Theme,
    pub store: Store,
    pub cwd: PathBuf,
    pub branch: Option<String>,
    pub agent: Arc<Mutex<Agent>>,
    pub session_id: Option<String>,
    pub title: String,
    pub entries: Vec<Entry>,
    pub input: Input,
    pub overlay: Overlay,
    pub running: Option<JoinHandle<()>>,
    pub turn_started: Instant,
    pub text_open: bool,
    pub streaming_tool: Option<String>,
    pub thinking: bool,
    pub ui_tx: UnboundedSender<UiMsg>,
    pub tick: u64,
    pub scroll: usize,
    pub expand: bool,
    pub status: Status,
    pub queue: VecDeque<String>,
    pub todos: Vec<Todo>,
    pub commands: Vec<Command>,
    pub files: Vec<String>,
    pub suggest_sel: usize,
    pub shell_context: Vec<String>,
    pub ctrl_c_at: Option<Instant>,
    pub quit: bool,
    pub mcp: Arc<McpHub>,
    pub first_prompt: Option<String>,
    pub pending_mode: Option<PermissionMode>,
    /// Large pastes held out of the editor: (placeholder shown, real text).
    pub pastes: Vec<(String, String)>,
    pub paste_seq: usize,
}

fn list_files(cwd: &Path) -> Vec<String> {
    ignore::WalkBuilder::new(cwd)
        .hidden(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| e.path().strip_prefix(cwd).ok().map(|p| p.display().to_string().replace('\\', "/")))
        .take(20_000)
        .collect()
}

fn image_type(path: &str) -> Option<&'static str> {
    let p = path.to_lowercase();
    if p.ends_with(".png") {
        Some("image/png")
    } else if p.ends_with(".jpg") || p.ends_with(".jpeg") {
        Some("image/jpeg")
    } else if p.ends_with(".gif") {
        Some("image/gif")
    } else if p.ends_with(".webp") {
        Some("image/webp")
    } else {
        None
    }
}

pub fn display_name(tool: &str) -> String {
    match tool {
        "read_file" => "Read".into(),
        "write_file" => "Write".into(),
        "edit_file" => "Update".into(),
        "glob" => "Glob".into(),
        "grep" => "Search".into(),
        "bash" => "Bash".into(),
        "web_fetch" => "Fetch".into(),
        "todo_write" => "Todos".into(),
        "task" => "Task".into(),
        other => match other.strip_prefix("mcp__").and_then(|r| r.split_once("__")) {
            Some((s, n)) => format!("{s} · {n}"),
            None => other.into(),
        },
    }
}

impl App {
    pub fn new(cfg: Config, store: Store, cwd: PathBuf, ui_tx: UnboundedSender<UiMsg>) -> Self {
        i18n::set_language(&cfg.language);
        let theme = Theme::by_name(&cfg.theme);
        let mut notice = None;
        let provider = match make_provider(&cfg, &cfg.provider) {
            Ok(p) => p,
            Err(e) => {
                notice = Some(e.to_string());
                Arc::new(NoProvider(format!("{e}"))) as SharedProvider
            }
        };
        let mut agent = Agent::new(provider, &cfg.provider, &cfg.model, cwd.clone());
        agent.effort = cfg.effort.clone();
        agent.mode = PermissionMode::parse(&cfg.permission_mode);
        agent.allow_commands = cfg.allow_commands.clone();
        agent.hooks = cfg.hooks.clone();
        agent.budget_usd = cfg.budget_usd;
        if let (Some(fp), Some(fm)) = (&cfg.fallback_provider, &cfg.fallback_model)
            && let Ok(p) = make_provider(&cfg, fp)
        {
            agent.fallback = Some((p, fm.clone()));
        }
        let history = store.input_history(500).unwrap_or_default();
        let status = Status {
            provider: cfg.provider.clone(),
            model: cfg.model.clone(),
            effort: cfg.effort.clone(),
            mode: agent.mode,
            cost: 0.0,
            context: 0,
            tokens_in: 0,
            tokens_out: 0,
        };
        let mut app = Self {
            branch: nyxar_core::prompt::git_branch(&cwd),
            commands: commands::all(&cwd),
            files: list_files(&cwd),
            theme,
            store,
            agent: Arc::new(Mutex::new(agent)),
            session_id: None,
            title: String::new(),
            entries: vec![Entry::Banner],
            input: Input::with_history(history),
            overlay: Overlay::None,
            running: None,
            turn_started: Instant::now(),
            text_open: false,
            streaming_tool: None,
            thinking: false,
            ui_tx,
            tick: 0,
            scroll: 0,
            expand: false,
            status,
            queue: VecDeque::new(),
            todos: Vec::new(),
            suggest_sel: 0,
            shell_context: Vec::new(),
            ctrl_c_at: None,
            quit: false,
            mcp: Arc::new(McpHub::default()),
            first_prompt: None,
            pending_mode: None,
            pastes: Vec::new(),
            paste_seq: 0,
            cfg,
            cwd,
        };
        if let Some(n) = notice {
            app.entries.push(Entry::Notice(n));
            app.open_login();
        }
        app.start_mcp();
        app
    }

    fn start_mcp(&self) {
        let servers: std::collections::BTreeMap<_, _> = self
            .cfg
            .mcp_servers
            .iter()
            .filter(|(_, s)| s.enabled)
            .map(|(n, s)| (n.clone(), (s.command.clone(), s.args.clone(), s.env.clone())))
            .collect();
        if servers.is_empty() {
            return;
        }
        let tx = self.ui_tx.clone();
        tokio::spawn(async move {
            let hub = McpHub::start(&servers).await;
            let _ = tx.send(UiMsg::Mcp(Arc::new(hub)));
        });
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    fn notice(&mut self, s: impl Into<String>) {
        self.entries.push(Entry::Notice(s.into()));
    }

    fn error(&mut self, s: impl Into<String>) {
        self.entries.push(Entry::Error(s.into()));
    }

    fn bell(&self) {
        if self.cfg.notify {
            use std::io::Write;
            let _ = std::io::stdout().write_all(b"\x07");
            let _ = std::io::stdout().flush();
        }
    }

    fn save_cfg(&mut self) {
        if let Err(e) = self.cfg.save() {
            self.error(format!("Could not save the config: {e}"));
        }
    }

    // ----- suggestions -------------------------------------------------

    /// Slash commands or files matching what is being typed.
    pub fn suggestions(&self) -> Vec<(String, String)> {
        if !matches!(self.overlay, Overlay::None) {
            return vec![];
        }
        let text = self.input.text();
        if text.starts_with('/') && !text.contains(' ') && !text.contains('\n') {
            return commands::matching(&self.commands, &text)
                .into_iter()
                .take(8)
                .map(|c| (format!("/{}", c.name), c.description.clone()))
                .collect();
        }
        let (_, word) = self.input.current_word();
        if let Some(q) = word.strip_prefix('@') {
            let q = q.to_lowercase();
            let mut hits: Vec<&String> = self.files.iter().filter(|f| commands::fuzzy(f, &q)).collect();
            hits.sort_by_key(|f| (!f.to_lowercase().contains(&q), f.len()));
            return hits.into_iter().take(8).map(|f| (format!("@{f}"), String::new())).collect();
        }
        vec![]
    }

    fn accept_suggestion(&mut self) -> bool {
        let s = self.suggestions();
        let Some((value, _)) = s.get(self.suggest_sel.min(s.len().saturating_sub(1))) else { return false };
        let value = value.clone();
        if value.starts_with('/') {
            self.input.set(&format!("{value} "));
        } else {
            self.input.replace_current_word(&format!("{value} "));
        }
        self.suggest_sel = 0;
        true
    }

    // ----- terminal events ----------------------------------------------

    pub async fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k).await,
            Event::Paste(s) => {
                if let Overlay::Login(f) = &mut self.overlay {
                    f.fields[f.focus].value.push_str(s.trim());
                } else if let Overlay::Picker(p) = &mut self.overlay {
                    p.filter.push_str(s.lines().next().unwrap_or(""));
                    p.sel = 0;
                } else {
                    self.paste(&s);
                }
            }
            _ => {}
        }
    }

    async fn on_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);

        if !matches!(self.overlay, Overlay::None) {
            self.on_overlay_key(k).await;
            return;
        }

        if ctrl && k.code == KeyCode::Char('c') {
            if !self.input.is_empty() {
                self.input.clear();
            } else if self.is_running() {
                self.interrupt();
            } else if self.ctrl_c_at.is_some_and(|t| t.elapsed().as_secs() < 2) {
                self.quit = true;
            } else {
                self.ctrl_c_at = Some(Instant::now());
                self.notice(t("Press ctrl+c again to exit"));
            }
            return;
        }

        let suggestions = self.suggestions();
        match k.code {
            KeyCode::Enter if shift || alt => self.input.insert('\n'),
            KeyCode::Char('j') if ctrl => self.input.insert('\n'),
            KeyCode::Enter => {
                let text = self.input.text();
                if !suggestions.is_empty() && !text.starts_with('/') {
                    self.accept_suggestion();
                } else if !suggestions.is_empty() && text.starts_with('/') && !text.contains(' ') {
                    let (v, _) = suggestions[self.suggest_sel.min(suggestions.len() - 1)].clone();
                    self.input.set(&v);
                    self.submit().await;
                } else {
                    self.submit().await;
                }
            }
            KeyCode::Tab if !suggestions.is_empty() => {
                self.accept_suggestion();
            }
            KeyCode::BackTab => self.cycle_mode(),
            KeyCode::Esc => {
                if self.is_running() {
                    self.interrupt();
                } else if !suggestions.is_empty() {
                    self.input.clear();
                } else if self.input.is_empty() {
                    self.open_rewind();
                }
            }
            KeyCode::Up if !suggestions.is_empty() => self.suggest_sel = self.suggest_sel.saturating_sub(1),
            KeyCode::Down if !suggestions.is_empty() => self.suggest_sel = (self.suggest_sel + 1).min(suggestions.len() - 1),
            KeyCode::Up if shift => self.scroll += 1,
            KeyCode::Down if shift => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Up => {
                if !self.input.up() {
                    self.input.history_prev();
                }
            }
            KeyCode::Down => {
                if !self.input.down() {
                    self.input.history_next();
                }
            }
            KeyCode::PageUp => self.scroll += 10,
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::Char('d') if ctrl => {
                if self.input.is_empty() {
                    self.quit = true;
                } else {
                    self.input.delete();
                }
            }
            KeyCode::Char('l') if ctrl => {
                self.entries.retain(|e| matches!(e, Entry::Banner));
                self.scroll = 0;
            }
            KeyCode::Char('o') if ctrl => self.expand = !self.expand,
            KeyCode::Char('r') if ctrl => self.open_history(),
            KeyCode::Char('t') if ctrl => {
                self.overlay = Overlay::Text { title: "Todos".into(), body: self.todos_text(), scroll: 0 };
            }
            KeyCode::Char('a') if ctrl => self.input.home(),
            KeyCode::Char('e') if ctrl => self.input.end(),
            KeyCode::Char('u') if ctrl => self.input.kill_to_start(),
            KeyCode::Char('k') if ctrl => self.input.kill_to_end(),
            KeyCode::Char('w') if ctrl => self.input.delete_word(),
            KeyCode::Backspace if ctrl || alt => self.input.delete_word(),
            KeyCode::Left if ctrl || alt => self.input.word_left(),
            KeyCode::Right if ctrl || alt => self.input.word_right(),
            KeyCode::Left => self.input.left(),
            KeyCode::Right => self.input.right(),
            KeyCode::Home => self.input.home(),
            KeyCode::End => {
                if self.input.is_empty() {
                    self.scroll = 0;
                } else {
                    self.input.end();
                }
            }
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Delete => self.input.delete(),
            KeyCode::Char(c) if !ctrl => {
                self.input.insert(c);
                self.suggest_sel = 0;
            }
            _ => {}
        }
    }

    fn cycle_mode(&mut self) {
        let next = self.status.mode.next();
        self.set_mode(next);
    }

    fn set_mode(&mut self, mode: PermissionMode) {
        self.status.mode = mode;
        match self.agent.try_lock() {
            Ok(mut a) => a.mode = mode,
            Err(_) => self.pending_mode = Some(mode),
        }
    }

    fn interrupt(&mut self) {
        if let Some(h) = self.running.take() {
            h.abort();
        }
        for e in &mut self.entries {
            if let Entry::Tool { done: d @ None, .. } = e {
                *d = Some((false, t("Interrupted").into()));
            }
        }
        if matches!(self.overlay, Overlay::Permission(_)) {
            self.overlay = Overlay::None;
        }
        self.thinking = false;
        self.text_open = false;
        self.streaming_tool = None;
        self.queue.clear();
        self.notice(t("Interrupted"));
    }

    // ----- overlays ------------------------------------------------------

    async fn on_overlay_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let overlay = std::mem::replace(&mut self.overlay, Overlay::None);
        self.overlay = match overlay {
            Overlay::None => Overlay::None,
            Overlay::Text { title, body, scroll } => match k.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => Overlay::None,
                KeyCode::Up => Overlay::Text { title, body, scroll: scroll.saturating_sub(1) },
                KeyCode::Down => Overlay::Text { title, body, scroll: scroll + 1 },
                KeyCode::PageUp => Overlay::Text { title, body, scroll: scroll.saturating_sub(10) },
                KeyCode::PageDown => Overlay::Text { title, body, scroll: scroll + 10 },
                _ => Overlay::Text { title, body, scroll },
            },
            Overlay::Permission(mut p) => {
                if let Some(note) = &mut p.note {
                    match k.code {
                        KeyCode::Enter => {
                            let n = note.clone();
                            let _ = p.req.reply.send(Decision::Deny(Some(n)));
                            return;
                        }
                        KeyCode::Esc => {
                            p.note = None;
                        }
                        KeyCode::Backspace => {
                            note.pop();
                        }
                        KeyCode::Char(c) => note.push(c),
                        _ => {}
                    }
                    Overlay::Permission(p)
                } else {
                    let choice = match k.code {
                        KeyCode::Up => {
                            p.sel = p.sel.saturating_sub(1);
                            None
                        }
                        KeyCode::Down => {
                            p.sel = (p.sel + 1).min(2);
                            None
                        }
                        KeyCode::Char('1') | KeyCode::Char('y') => Some(0),
                        KeyCode::Char('2') | KeyCode::Char('a') => Some(1),
                        KeyCode::Char('3') | KeyCode::Char('n') => Some(2),
                        KeyCode::Enter => Some(p.sel),
                        KeyCode::Esc => {
                            let _ = p.req.reply.send(Decision::Deny(None));
                            return;
                        }
                        _ => None,
                    };
                    match choice {
                        Some(0) => {
                            let _ = p.req.reply.send(Decision::AllowOnce);
                            return;
                        }
                        Some(1) => {
                            let _ = p.req.reply.send(Decision::AllowSession);
                            return;
                        }
                        Some(_) => {
                            p.sel = 2;
                            p.note = Some(String::new());
                            Overlay::Permission(p)
                        }
                        None => Overlay::Permission(p),
                    }
                }
            }
            Overlay::Login(mut f) => match k.code {
                KeyCode::Esc => {
                    self.open_login();
                    return;
                }
                KeyCode::Tab | KeyCode::Down => {
                    f.focus = (f.focus + 1) % f.fields.len();
                    Overlay::Login(f)
                }
                KeyCode::BackTab | KeyCode::Up => {
                    f.focus = (f.focus + f.fields.len() - 1) % f.fields.len();
                    Overlay::Login(f)
                }
                KeyCode::Char('t') if ctrl => {
                    self.test_login(&f);
                    f.message = Some("Testing…".into());
                    Overlay::Login(f)
                }
                KeyCode::Enter => match self.save_login(&f) {
                    Ok(msg) => {
                        self.notice(msg);
                        Overlay::None
                    }
                    Err(e) => {
                        f.message = Some(e.to_string());
                        Overlay::Login(f)
                    }
                },
                KeyCode::Backspace => {
                    f.fields[f.focus].value.pop();
                    Overlay::Login(f)
                }
                KeyCode::Char(c) if !ctrl => {
                    f.fields[f.focus].value.push(c);
                    Overlay::Login(f)
                }
                _ => Overlay::Login(f),
            },
            Overlay::Picker(mut p) => {
                let n = p.visible().len();
                match k.code {
                    KeyCode::Esc => Overlay::None,
                    KeyCode::Up => {
                        p.sel = p.sel.saturating_sub(1);
                        Overlay::Picker(p)
                    }
                    KeyCode::Down => {
                        p.sel = (p.sel + 1).min(n.saturating_sub(1));
                        Overlay::Picker(p)
                    }
                    KeyCode::PageUp => {
                        p.sel = p.sel.saturating_sub(10);
                        Overlay::Picker(p)
                    }
                    KeyCode::PageDown => {
                        p.sel = (p.sel + 10).min(n.saturating_sub(1));
                        Overlay::Picker(p)
                    }
                    KeyCode::Left | KeyCode::Right if p.kind == PickKind::Model => {
                        const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
                        let i = LEVELS.iter().position(|l| *l == self.status.effort).unwrap_or(2);
                        let j = if k.code == KeyCode::Left { i.saturating_sub(1) } else { (i + 1).min(4) };
                        self.set_effort(LEVELS[j]);
                        Overlay::Picker(p)
                    }
                    KeyCode::Char('d') if ctrl && p.kind == PickKind::Model => {
                        if let Some(it) = p.selected().cloned() {
                            self.apply_model(&it.group, &it.key, true);
                            return;
                        }
                        Overlay::Picker(p)
                    }
                    KeyCode::Char('d') if ctrl && p.kind == PickKind::Resume => {
                        if let Some(it) = p.selected().cloned() {
                            if p.armed.as_deref() == Some(it.key.as_str()) {
                                let _ = self.store.delete_session(&it.key);
                                p.items.retain(|x| x.key != it.key);
                                p.armed = None;
                                p.hint = "Session deleted".into();
                                p.sel = p.sel.min(p.visible().len().saturating_sub(1));
                            } else {
                                p.armed = Some(it.key.clone());
                                p.hint = "Press ctrl+d again to delete this session for good".into();
                            }
                        }
                        Overlay::Picker(p)
                    }
                    KeyCode::Char('f') if ctrl && p.kind == PickKind::Resume => {
                        if let Some(it) = p.selected().cloned()
                            && let Ok(id) = self.store.fork_session(&it.key)
                        {
                            self.resume(&id).await;
                            self.notice("Forked; you are in the copy.");
                            return;
                        }
                        Overlay::Picker(p)
                    }
                    KeyCode::Char('t') if ctrl && p.kind == PickKind::Provider => {
                        if let Some(it) = p.selected().cloned() {
                            let f = self.login_form(&it.key);
                            self.test_login(&f);
                            p.hint = format!("Testing {}…", it.label);
                        }
                        Overlay::Picker(p)
                    }
                    KeyCode::Char('x') if ctrl && p.kind == PickKind::Provider => {
                        if let Some(it) = p.selected().cloned() {
                            match Secrets::delete(&it.key) {
                                Ok(()) => p.hint = format!("Key for {} removed", it.label),
                                Err(e) => p.hint = e.to_string(),
                            }
                            for item in &mut p.items {
                                if let Some(entry) = self.cfg.provider_entry(&item.key) {
                                    item.detail = key_status(&item.key, entry);
                                }
                            }
                        }
                        Overlay::Picker(p)
                    }
                    KeyCode::Enter => {
                        if let Some(it) = p.selected().cloned() {
                            self.pick(p.kind, it).await;
                            return;
                        }
                        Overlay::Picker(p)
                    }
                    KeyCode::Backspace => {
                        p.filter.pop();
                        p.sel = 0;
                        Overlay::Picker(p)
                    }
                    KeyCode::Char(c) if !ctrl => {
                        p.filter.push(c);
                        p.sel = 0;
                        Overlay::Picker(p)
                    }
                    _ => Overlay::Picker(p),
                }
            }
        };
    }

    async fn pick(&mut self, kind: PickKind, it: PickItem) {
        match kind {
            PickKind::Model => self.apply_model(&it.group, &it.key, false),
            PickKind::Resume => self.resume(&it.key).await,
            PickKind::History => self.input.set(&it.key),
            PickKind::Provider => {
                self.overlay = Overlay::Login(self.login_form(&it.key));
            }
            PickKind::Rewind => {
                let idx: usize = it.key.parse().unwrap_or(0);
                let (tx, _rx) = mpsc::unbounded_channel();
                let res = match self.agent.try_lock() {
                    Ok(mut a) => a.rewind(idx, &tx).map(|p| (p, a.messages.clone())),
                    Err(_) => Err(anyhow!("wait until the current turn ends")),
                };
                match res {
                    Ok((prompt, messages)) => {
                        if let Some(id) = &self.session_id {
                            let _ = self.store.replace_messages(id, &messages);
                        }
                        self.rebuild_entries(&messages);
                        self.input.set(&prompt);
                        self.notice("Rewound: files and conversation are back to before that prompt.");
                    }
                    Err(e) => self.error(e.to_string()),
                }
            }
        }
    }

    // ----- login ---------------------------------------------------------

    pub fn open_login(&mut self) {
        let mut items: Vec<PickItem> = self
            .cfg
            .providers
            .iter()
            .map(|(id, e)| PickItem {
                key: id.clone(),
                label: if e.label.is_empty() { id.clone() } else { e.label.clone() },
                detail: key_status(id, e),
                group: String::new(),
            })
            .collect();
        items.sort_by_key(|i| (i.key != "anthropic", i.label.clone()));
        items.push(PickItem {
            key: "__custom".into(),
            label: "Custom endpoint".into(),
            detail: "any OpenAI-compatible URL".into(),
            group: String::new(),
        });
        self.overlay = Overlay::Picker(Picker::new(
            PickKind::Provider,
            t("Connect a provider"),
            items,
            "enter add key · ctrl+t test · ctrl+x remove key · esc close",
        ));
    }

    fn login_form(&self, provider: &str) -> LoginForm {
        if provider == "__custom" {
            return LoginForm {
                provider: provider.into(),
                title: "Custom endpoint".into(),
                fields: vec![
                    Field { label: "Name".into(), value: String::new(), masked: false },
                    Field { label: "Base URL".into(), value: "http://localhost:8000/v1".into(), masked: false },
                    Field { label: "API key".into(), value: String::new(), masked: true },
                    Field { label: "Model".into(), value: String::new(), masked: false },
                ],
                focus: 0,
                message: Some("OpenAI-compatible /chat/completions. The key may be empty.".into()),
                custom: true,
            };
        }
        let entry = self.cfg.provider_entry(provider);
        let label = entry.map(|e| e.label.clone()).unwrap_or_else(|| provider.into());
        let hint = match provider {
            "anthropic" => "Or run `ant auth login` in a terminal and leave this empty.",
            "ollama" | "lmstudio" => "Local servers need no key. Press enter to use it.",
            _ => "Paste the key and press enter.",
        };
        LoginForm {
            provider: provider.into(),
            title: label,
            fields: vec![Field { label: "API key".into(), value: String::new(), masked: true }],
            focus: 0,
            message: Some(hint.into()),
            custom: false,
        }
    }

    fn save_login(&mut self, f: &LoginForm) -> Result<String> {
        let id = if f.custom {
            let name = f.fields[0].value.trim().to_lowercase().replace(' ', "-");
            if name.is_empty() {
                bail!("Enter a name");
            }
            let url = f.fields[1].value.trim().to_string();
            if !url.starts_with("http") {
                bail!("Enter a base URL starting with http");
            }
            let model = f.fields[3].value.trim().to_string();
            self.cfg.providers.insert(
                name.clone(),
                ProviderEntry {
                    kind: ProviderKind::OpenAi,
                    label: f.fields[0].value.trim().to_string(),
                    base_url: url,
                    api_key_env: None,
                    key_optional: true,
                    models: if model.is_empty() { vec![] } else { vec![model.clone()] },
                },
            );
            let key = f.fields[2].value.trim();
            if !key.is_empty() {
                Secrets::set(&name, key)?;
            }
            if !model.is_empty() {
                self.cfg.provider = name.clone();
                self.cfg.model = model;
            }
            self.save_cfg();
            name
        } else {
            let key = f.fields[0].value.trim();
            let optional = self.cfg.provider_entry(&f.provider).is_some_and(|e| e.key_optional);
            if key.is_empty() && !optional && f.provider != "anthropic" {
                bail!("Paste an API key first");
            }
            if !key.is_empty() {
                Secrets::set(&f.provider, key)?;
            }
            f.provider.clone()
        };
        // Switch to the provider if the active one does not work.
        let switch = id == self.status.provider || f.custom || matches!(self.cfg.provider.as_str(), p if make_provider(&self.cfg, p).is_err());
        if switch {
            let model = if id == "anthropic" && !self.cfg.model.starts_with("claude-") {
                "claude-opus-5-5".to_string()
            } else if id != self.status.provider && !f.custom {
                self.cfg.provider_entry(&id).and_then(|e| e.models.first().cloned()).unwrap_or_else(|| {
                    if id == "anthropic" { "claude-opus-5-5".into() } else { self.cfg.model.clone() }
                })
            } else {
                self.cfg.model.clone()
            };
            self.apply_model(&id, &model, id != self.status.provider);
            if id != "anthropic" && model == self.cfg.model && !f.custom {
                self.notice("Pick a model for this provider with /model.");
            }
        }
        Ok(format!("{} connected.", self.cfg.provider_entry(&id).map(|e| e.label.clone()).unwrap_or(id)))
    }

    fn test_login(&self, f: &LoginForm) {
        let tx = self.ui_tx.clone();
        let mut cfg = self.cfg.clone();
        let id = f.provider.clone();
        let typed = f.fields.iter().find(|x| x.masked).map(|x| x.value.trim().to_string()).unwrap_or_default();
        tokio::spawn(async move {
            let msg = async {
                let entry = if id == "__custom" {
                    bail!("Save the endpoint first, then test it from the list.")
                } else {
                    cfg.providers.remove(&id).ok_or_else(|| anyhow!("unknown provider"))?
                };
                let key = if typed.is_empty() { Secrets::get(&id, Some(&entry)).map(|k| k.0) } else { Some(typed) };
                let p = build_provider(&id, &entry, key)?;
                if entry.kind == ProviderKind::Anthropic {
                    let req = ChatRequest {
                        model: "claude-haiku-5-5".into(),
                        system: String::new(),
                        messages: vec![user_text("Reply with OK.")],
                        tools: vec![],
                        max_tokens: 1024,
                        effort: "low".into(),
                    };
                    let quiet = mpsc::unbounded_channel().0;
                    p.chat(&req, &quiet).await?;
                    Ok::<String, anyhow::Error>("Connection works.".into())
                } else {
                    let n = tokio::time::timeout(std::time::Duration::from_secs(15), p.list_models()).await??.len();
                    Ok(format!("Connection works: {n} models available."))
                }
            }
            .await
            .unwrap_or_else(|e| format!("Test failed: {e}"));
            let _ = tx.send(UiMsg::LoginTest(msg));
        });
    }

    // ----- models --------------------------------------------------------

    fn open_models(&mut self) {
        let mut picker = Picker::new(
            PickKind::Model,
            t("Select model"),
            Vec::new(),
            "↑↓ select · ←→ effort · enter apply · ctrl+d set as default · esc close",
        );
        let providers: Vec<(String, ProviderEntry)> = self
            .cfg
            .providers
            .iter()
            .filter(|(id, e)| e.key_optional || Secrets::get(id, Some(e)).is_some() || e.kind == ProviderKind::Anthropic)
            .map(|(id, e)| (id.clone(), e.clone()))
            .collect();
        for (id, entry) in providers {
            if entry.kind == ProviderKind::Anthropic {
                picker.items.extend(anthropic_models(&id).into_iter().map(|m| self.model_item(&m, &entry)));
                continue;
            }
            picker.loading += 1;
            let tx = self.ui_tx.clone();
            let cfg = self.cfg.clone();
            tokio::spawn(async move {
                let result = async {
                    let p = make_provider(&cfg, &id)?;
                    tokio::time::timeout(std::time::Duration::from_secs(8), p.list_models())
                        .await
                        .map_err(|_| anyhow!("timed out"))?
                }
                .await
                .map_err(|e| e.to_string());
                let _ = tx.send(UiMsg::Models { provider: id, result });
            });
        }
        if let Some(i) = picker.items.iter().position(|i| i.key == self.status.model && i.group == self.status.provider) {
            picker.sel = i;
        }
        self.overlay = Overlay::Picker(picker);
    }

    fn model_item(&self, m: &ModelInfo, entry: &ProviderEntry) -> PickItem {
        let label = if entry.label.is_empty() { m.provider.clone() } else { entry.label.clone() };
        PickItem {
            key: m.id.clone(),
            label: m.id.clone(),
            detail: format!("{:<16}{:<6}{}", m.note, m.context, m.tier),
            group: m.provider.clone() + "\u{0}" + &label,
        }
    }

    fn apply_model(&mut self, group: &str, model: &str, make_default: bool) {
        let provider_id = group.split('\u{0}').next().unwrap_or(group).to_string();
        let provider = match make_provider(&self.cfg, &provider_id) {
            Ok(p) => p,
            Err(e) => {
                self.error(e.to_string());
                return;
            }
        };
        let switched = match self.agent.try_lock() {
            Ok(mut a) => {
                a.provider = provider;
                a.provider_id = provider_id.clone();
                a.model = model.to_string();
                true
            }
            Err(_) => false,
        };
        if !switched {
            self.error("Wait until the current turn ends to switch models.");
            return;
        }
        self.status.provider = provider_id.clone();
        self.status.model = model.to_string();
        self.cfg.provider = provider_id.clone();
        self.cfg.model = model.to_string();
        if let Some(id) = &self.session_id {
            let _ = self.store.set_model(id, &provider_id, model);
        }
        if make_default {
            self.save_cfg();
            self.notice(format!("Default model: {model}"));
        } else {
            self.notice(format!("Model: {model}"));
        }
    }

    fn set_effort(&mut self, level: &str) {
        self.status.effort = level.to_string();
        self.cfg.effort = level.to_string();
        if let Ok(mut a) = self.agent.try_lock() {
            a.effort = level.to_string();
        }
    }

    // ----- sessions ------------------------------------------------------

    fn open_resume(&mut self) {
        let sessions = self.store.list("", None, 300).unwrap_or_default();
        let here = self.cwd.display().to_string();
        let items: Vec<PickItem> = sessions
            .into_iter()
            .map(|s| {
                let ago = ago(s.updated_at);
                let folder = Path::new(&s.cwd).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                PickItem {
                    key: s.id,
                    label: if s.title.is_empty() { "(untitled)".into() } else { s.title },
                    detail: format!("{:<12}{:<8}{:>8}", crate::text::ellipsize(&folder, 11), crate::text::ellipsize(&s.branch, 7), ago),
                    group: if s.cwd == here { "here".into() } else { String::new() },
                }
            })
            .collect();
        self.overlay = Overlay::Picker(Picker::new(
            PickKind::Resume,
            t("Resume a session"),
            items,
            "enter resume · ctrl+f fork · ctrl+d delete · type to search · esc close",
        ));
    }

    pub async fn resume(&mut self, id: &str) {
        if self.is_running() {
            self.error("Wait until the current turn ends.");
            return;
        }
        let Ok(Some(meta)) = self.store.get(id) else {
            self.error("No such session.");
            return;
        };
        let messages = self.store.load_messages(id).unwrap_or_default();
        {
            let mut a = self.agent.lock().await;
            a.messages = messages.clone();
            a.rebuild_checkpoints();
            a.total_cost = meta.cost_usd;
        }
        if !meta.model.is_empty() && meta.provider != "none" && !meta.provider.is_empty() {
            let group = meta.provider.clone();
            if make_provider(&self.cfg, &group).is_ok() {
                self.apply_model(&group, &meta.model, false);
            }
        }
        self.session_id = Some(id.to_string());
        self.title = meta.title.clone();
        self.status.cost = meta.cost_usd;
        self.status.tokens_in = meta.input_tokens;
        self.status.tokens_out = meta.output_tokens;
        self.rebuild_entries(&messages);
        self.notice(format!("Resumed: {}", if meta.title.is_empty() { "untitled session" } else { &meta.title }));
    }

    /// Rebuilds the transcript from history messages.
    pub fn rebuild_entries(&mut self, messages: &[Value]) {
        self.entries = vec![Entry::Banner];
        for m in messages {
            let Some(blocks) = m["content"].as_array() else { continue };
            for b in blocks {
                match (m["role"].as_str(), b["type"].as_str()) {
                    (Some("user"), Some("text")) => {
                        let text = b["text"].as_str().unwrap_or_default();
                        if text.starts_with("This session continues from") {
                            self.entries.push(Entry::Notice("Earlier conversation was compacted.".into()));
                        } else if !text.starts_with("<file ") && !text.starts_with("<shell") {
                            self.entries.push(Entry::User(text.to_string()));
                        }
                    }
                    (Some("assistant"), Some("text")) => {
                        self.entries.push(Entry::Assistant(b["text"].as_str().unwrap_or_default().to_string()))
                    }
                    (Some("assistant"), Some("tool_use")) => {
                        let name = b["name"].as_str().unwrap_or_default().to_string();
                        self.entries.push(Entry::Tool {
                            id: b["id"].as_str().unwrap_or_default().to_string(),
                            summary: call_summary(&name, &b["input"], &self.cwd),
                            name,
                            done: None,
                            diff: None,
                        });
                    }
                    (Some("user"), Some("tool_result")) => {
                        let id = b["tool_use_id"].as_str().unwrap_or_default();
                        let err = b["is_error"].as_bool().unwrap_or(false);
                        let text = match &b["content"] {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        let first = text.lines().next().unwrap_or("").chars().take(100).collect::<String>();
                        for e in self.entries.iter_mut().rev() {
                            if let Entry::Tool { id: eid, done, .. } = e
                                && eid == id
                            {
                                *done = Some((!err, first.clone()));
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.text_open = false;
        self.scroll = 0;
    }

    fn open_history(&mut self) {
        let items: Vec<PickItem> = self
            .input
            .history()
            .iter()
            .rev()
            .map(|h| PickItem { key: h.clone(), label: h.replace('\n', " "), detail: String::new(), group: String::new() })
            .collect();
        self.overlay = Overlay::Picker(Picker::new(PickKind::History, "History", items, "type to search · enter insert · esc close"));
    }

    fn open_rewind(&mut self) {
        let Ok(a) = self.agent.try_lock() else { return };
        if a.checkpoints.is_empty() {
            return;
        }
        let items: Vec<PickItem> = a
            .checkpoints
            .iter()
            .enumerate()
            .rev()
            .map(|(i, c)| {
                let files = c.files.len();
                PickItem {
                    key: i.to_string(),
                    label: c.prompt.replace('\n', " "),
                    detail: if files > 0 { format!("{files} files changed after") } else { String::new() },
                    group: String::new(),
                }
            })
            .collect();
        drop(a);
        self.overlay = Overlay::Picker(Picker::new(
            PickKind::Rewind,
            t("Rewind to"),
            items,
            "enter restore files and conversation to before this prompt · esc close",
        ));
    }

    fn todos_text(&self) -> String {
        if self.todos.is_empty() {
            return "No tasks.".into();
        }
        self.todos
            .iter()
            .map(|t| {
                let mark = match t.status.as_str() {
                    "completed" => "■",
                    "in_progress" => "▶",
                    _ => "□",
                };
                format!("{mark} {}", t.content)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ----- submitting ----------------------------------------------------

    /// Inserts pasted text. A short single line goes straight into the editor;
    /// anything larger is kept aside and shown as a compact placeholder, so the
    /// prompt stays readable and editing stays fast.
    pub fn paste(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let lines = s.matches('\n').count() + 1;
        if lines == 1 && s.chars().count() <= 240 {
            self.input.insert_str(&s);
            return;
        }
        // Forget placeholders the user has since deleted, and reset the
        // numbering once the editor is empty.
        let current = self.input.text();
        self.pastes.retain(|(ph, _)| current.contains(ph.as_str()));
        if self.pastes.is_empty() {
            self.paste_seq = 0;
        }
        self.paste_seq += 1;
        let chars = s.chars().count();
        let size = if chars >= 1000 { format!("{:.1}k симв", chars as f64 / 1000.0) } else { format!("{chars} симв") };
        let placeholder = format!("[⇲ вставка #{} · {} стр, {}]", self.paste_seq, lines, size);
        // Keep a space around the token so it stays a separate word.
        let (_, word) = self.input.current_word();
        if !word.is_empty() && !self.input.text().ends_with(' ') {
            self.input.insert(' ');
        }
        self.input.insert_str(&placeholder);
        self.input.insert(' ');
        self.pastes.push((placeholder, s));
    }

    /// Replaces paste placeholders with their real text.
    fn expand_pastes(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (placeholder, content) in &self.pastes {
            if out.contains(placeholder.as_str()) {
                out = out.replace(placeholder.as_str(), content);
            }
        }
        out
    }

    pub async fn submit(&mut self) {
        let shown = self.input.submit();
        let text = self.expand_pastes(&shown);
        self.pastes.clear();
        self.paste_seq = 0;
        let trimmed = text.trim().to_string();
        self.suggest_sel = 0;
        self.scroll = 0;
        if trimmed.is_empty() {
            return;
        }
        // Store the compact form in history, not the expanded blob.
        let _ = self.store.push_input(&self.cwd.display().to_string(), shown.trim());
        if let Some(cmd) = trimmed.strip_prefix('/')
            && !cmd.starts_with('/')
        {
            let (name, args) = cmd.split_once(char::is_whitespace).unwrap_or((cmd, ""));
            self.command(name, args.trim()).await;
            return;
        }
        if let Some(cmd) = trimmed.strip_prefix('!') {
            self.run_shell(cmd.trim().to_string());
            return;
        }
        if self.is_running() {
            self.queue.push_back(text);
            return;
        }
        self.start_turn(text);
    }

    fn run_shell(&mut self, command: String) {
        self.entries.push(Entry::Shell { command: command.clone(), output: None });
        let tx = self.ui_tx.clone();
        let cwd = self.cwd.clone();
        tokio::spawn(async move {
            let out = nyxar_core::tools::bash(&json!({"command": command}), &cwd).await;
            let (output, ok) = match out {
                Ok(o) => (o.content, !o.is_error),
                Err(e) => (e.to_string(), false),
            };
            let _ = tx.send(UiMsg::ShellDone { output, ok });
        });
    }

    /// Builds the user message: the prompt, @-mentioned files and shell output.
    fn build_message(&mut self, text: &str) -> Value {
        let mut blocks = vec![json!({"type": "text", "text": text})];
        for word in text.split_whitespace() {
            let Some(p) = word.strip_prefix('@') else { continue };
            let p = p.trim_end_matches([',', '.', ';', ':', ')']);
            let path = self.cwd.join(p);
            if !path.is_file() {
                continue;
            }
            if let Some(mt) = image_type(p) {
                if let Ok(bytes) = std::fs::read(&path) {
                    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                    blocks.push(json!({"type": "image", "source": {"type": "base64", "media_type": mt, "data": data}}));
                }
            } else if let Ok(content) = std::fs::read_to_string(&path) {
                let c: String = content.chars().take(200_000).collect();
                blocks.push(json!({"type": "text", "text": format!("<file path=\"{p}\">\n{c}\n</file>")}));
            }
        }
        for s in self.shell_context.drain(..) {
            blocks.push(json!({"type": "text", "text": s}));
        }
        json!({"role": "user", "content": blocks})
    }

    pub fn start_turn(&mut self, text: String) {
        let message = self.build_message(&text);
        if self.first_prompt.is_none() && self.title.is_empty() {
            self.first_prompt = Some(text.clone());
        }
        self.entries.push(Entry::User(text));
        self.spawn_turn(move |agent, tx| {
            Box::pin(async move {
                agent.run(message, tx).await;
            })
        });
    }

    fn spawn_turn<F>(&mut self, f: F)
    where
        F: for<'a> FnOnce(&'a mut Agent, UnboundedSender<AgentEvent>) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>>
            + Send
            + 'static,
    {
        let (atx, mut arx) = mpsc::unbounded_channel::<AgentEvent>();
        let ui = self.ui_tx.clone();
        tokio::spawn(async move {
            while let Some(e) = arx.recv().await {
                if ui.send(UiMsg::Agent(e)).is_err() {
                    break;
                }
            }
        });
        let agent = self.agent.clone();
        self.turn_started = Instant::now();
        self.thinking = true;
        self.text_open = false;
        self.running = Some(tokio::spawn(async move {
            let mut a = agent.lock().await;
            f(&mut a, atx).await;
        }));
    }

    // ----- messages from tasks -------------------------------------------

    pub fn on_msg(&mut self, msg: UiMsg) {
        match msg {
            UiMsg::Agent(e) => self.on_agent(e),
            UiMsg::Models { provider, result } => {
                let entry = self.cfg.provider_entry(&provider).cloned();
                let current = (self.status.provider.clone(), self.status.model.clone());
                let items: Vec<PickItem> = match (&result, &entry) {
                    (Ok(models), Some(entry)) => models.iter().map(|m| self.model_item(m, entry)).collect(),
                    _ => Vec::new(),
                };
                if let Overlay::Picker(p) = &mut self.overlay
                    && p.kind == PickKind::Model
                {
                    p.loading = p.loading.saturating_sub(1);
                    match (result, entry) {
                        (Ok(_), Some(_)) => {
                            p.items.extend(items);
                            if let Some(i) = p.visible().iter().position(|&i| p.items[i].key == current.1 && p.items[i].group.starts_with(&current.0)) {
                                p.sel = i;
                            }
                        }
                        (Err(e), Some(entry)) => p.hint = format!("{}: {e}", entry.label),
                        _ => {}
                    }
                }
            }
            UiMsg::Title(title) => {
                self.title = title.clone();
                if let Some(id) = &self.session_id {
                    let _ = self.store.set_title(id, &title);
                }
            }
            UiMsg::LoginTest(m) => match &mut self.overlay {
                Overlay::Login(f) => f.message = Some(m),
                Overlay::Picker(p) if p.kind == PickKind::Provider => p.hint = m,
                _ => self.notice(m),
            },
            UiMsg::Aside { title, body } => self.entries.push(Entry::Aside { title, body }),
            UiMsg::ShellDone { output, ok } => {
                let command = self
                    .entries
                    .iter_mut()
                    .rev()
                    .find_map(|e| match e {
                        Entry::Shell { command, output: o @ None } => {
                            *o = Some((ok, output.clone()));
                            Some(command.clone())
                        }
                        _ => None,
                    })
                    .unwrap_or_default();
                let short: String = output.chars().take(20_000).collect();
                self.shell_context.push(format!("<shell command=\"{command}\">\n{short}\n</shell>"));
            }
            UiMsg::Mcp(hub) => {
                for e in &hub.errors {
                    self.error(format!("MCP {e}"));
                }
                let n = hub.tools().len();
                if n > 0 {
                    self.notice(format!("MCP: {} servers, {n} tools", hub.servers().len()));
                }
                self.mcp = hub.clone();
                if let Ok(mut a) = self.agent.try_lock() {
                    a.mcp = hub;
                }
            }
            UiMsg::Doctor(text) => {
                self.overlay = Overlay::Text { title: "Doctor".into(), body: text, scroll: 0 };
            }
        }
    }

    fn on_agent(&mut self, e: AgentEvent) {
        match e {
            AgentEvent::Text(t) => {
                self.thinking = false;
                self.streaming_tool = None;
                match self.entries.last_mut() {
                    Some(Entry::Assistant(s)) if self.text_open => s.push_str(&t),
                    _ => {
                        self.entries.push(Entry::Assistant(t));
                        self.text_open = true;
                    }
                }
            }
            AgentEvent::Thinking(t) => match self.entries.last_mut() {
                Some(Entry::Thinking(s)) => s.push_str(&t),
                _ => {
                    self.text_open = false;
                    self.entries.push(Entry::Thinking(t));
                }
            },
            AgentEvent::ToolStreaming { name } => {
                self.text_open = false;
                self.streaming_tool = Some(name);
            }
            AgentEvent::ToolStart { id, name, summary } => {
                self.text_open = false;
                self.streaming_tool = None;
                self.entries.push(Entry::Tool { id, name, summary, done: None, diff: None });
            }
            AgentEvent::ToolEnd { id, name, ok, summary, diff } => {
                self.thinking = true;
                let found = self.entries.iter_mut().rev().find_map(|e| match e {
                    Entry::Tool { id: eid, done, diff: d, .. } if *eid == id => {
                        *done = Some((ok, summary.clone()));
                        *d = diff.clone();
                        Some(())
                    }
                    _ => None,
                });
                if found.is_none() {
                    self.entries.push(Entry::Tool { id, name, summary: String::new(), done: Some((ok, summary)), diff });
                }
            }
            AgentEvent::Permission(req) => {
                self.bell();
                self.overlay = Overlay::Permission(PermissionPrompt { req, sel: 0, note: None });
            }
            AgentEvent::Message(m) => self.persist(&m),
            AgentEvent::HistoryReplaced(ms) => {
                if let Some(id) = &self.session_id {
                    let _ = self.store.replace_messages(id, &ms);
                }
            }
            AgentEvent::Usage { turn, cost_usd, total_cost_usd, context_tokens } => {
                self.status.cost = total_cost_usd;
                self.status.context = context_tokens;
                self.status.tokens_in += turn.input_tokens + turn.cache_read_tokens + turn.cache_write_tokens;
                self.status.tokens_out += turn.output_tokens;
                if let Some(id) = &self.session_id {
                    let _ = self.store.add_usage(id, turn.input_tokens + turn.cache_read_tokens, turn.output_tokens, cost_usd);
                }
            }
            AgentEvent::Todos(t) => self.todos = t,
            AgentEvent::Notice(n) => self.notice(n),
            AgentEvent::Error(e) => self.error(e),
            AgentEvent::Done => self.turn_done(),
        }
    }

    fn persist(&mut self, m: &Value) {
        if self.session_id.is_none() {
            let branch = self.branch.clone().unwrap_or_default();
            match self.store.create_session(&self.cwd.display().to_string(), &branch, &self.status.provider, &self.status.model) {
                Ok(id) => self.session_id = Some(id),
                Err(e) => {
                    self.error(format!("Could not save the session: {e}"));
                    return;
                }
            }
        }
        if let Some(id) = &self.session_id {
            let _ = self.store.append_message(id, m);
        }
    }

    fn turn_done(&mut self) {
        self.running = None;
        self.thinking = false;
        self.text_open = false;
        self.streaming_tool = None;
        if self.turn_started.elapsed().as_secs() >= 8 {
            self.bell();
        }
        if let Some(m) = self.pending_mode.take()
            && let Ok(mut a) = self.agent.try_lock()
        {
            a.mode = m;
        }
        if let Some(prompt) = self.first_prompt.take()
            && self.title.is_empty()
        {
            let tx = self.ui_tx.clone();
            let agent = self.agent.clone();
            let small = self.cfg.small_model.clone();
            tokio::spawn(async move {
                let (provider, model) = {
                    let a = agent.lock().await;
                    (a.provider.clone(), a.model.clone())
                };
                let model = small.unwrap_or(model);
                if let Some(t) = generate_title(&provider, &model, &prompt).await {
                    let _ = tx.send(UiMsg::Title(t));
                }
            });
        }
        if let Some(next) = self.queue.pop_front() {
            self.start_turn(next);
        }
    }

    // ----- commands ------------------------------------------------------

    async fn command(&mut self, name: &str, args: &str) {
        let busy = self.is_running();
        match name {
            "help" | "?" => self.overlay = Overlay::Text { title: "Help".into(), body: self.help_text(), scroll: 0 },
            "login" => self.open_login(),
            "logout" => {
                let p = self.status.provider.clone();
                match Secrets::delete(&p) {
                    Ok(()) => self.notice(format!("Key for {p} removed from the keychain.")),
                    Err(e) => self.error(e.to_string()),
                }
            }
            "model" | "models" => {
                if args.is_empty() {
                    self.open_models();
                } else {
                    let p = self.status.provider.clone();
                    self.apply_model(&p, args, false);
                }
            }
            "effort" => {
                const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
                let level = if LEVELS.contains(&args) {
                    args.to_string()
                } else {
                    let i = LEVELS.iter().position(|l| *l == self.status.effort).unwrap_or(2);
                    LEVELS[(i + 1) % 5].to_string()
                };
                self.set_effort(&level);
                self.notice(format!("Effort: {level}"));
            }
            "mode" => {
                let m = if args.is_empty() { self.status.mode.next() } else { PermissionMode::parse(args) };
                self.set_mode(m);
                self.notice(format!("Mode: {}", m.label()));
            }
            "plan" => {
                let m = if self.status.mode == PermissionMode::Plan { PermissionMode::Ask } else { PermissionMode::Plan };
                self.set_mode(m);
                self.notice(format!("Mode: {}", m.label()));
            }
            "resume" | "history" => self.open_resume(),
            "new" | "reset" => {
                if busy {
                    return self.error("Wait until the current turn ends.");
                }
                {
                    let mut a = self.agent.lock().await;
                    a.messages.clear();
                    a.checkpoints.clear();
                    a.total_cost = 0.0;
                    a.context_tokens = 0;
                    a.todos.clear();
                }
                self.session_id = None;
                self.title.clear();
                self.first_prompt = None;
                self.todos.clear();
                self.status.cost = 0.0;
                self.status.context = 0;
                self.status.tokens_in = 0;
                self.status.tokens_out = 0;
                self.entries = vec![Entry::Banner];
            }
            "fork" => match &self.session_id {
                Some(id) => match self.store.fork_session(id) {
                    Ok(new) => {
                        self.session_id = Some(new);
                        self.notice("Forked: you are now in a copy of this session.");
                    }
                    Err(e) => self.error(e.to_string()),
                },
                None => self.error("Nothing to fork yet."),
            },
            "rewind" | "undo" => self.open_rewind(),
            "compact" => {
                if busy {
                    return self.error("Wait until the current turn ends.");
                }
                self.notice("Compacting…");
                self.spawn_turn(|agent, tx| {
                    Box::pin(async move {
                        if let Err(e) = agent.compact(&tx).await {
                            let _ = tx.send(AgentEvent::Error(format!("Compact failed: {e}")));
                        }
                        let _ = tx.send(AgentEvent::Done);
                    })
                });
            }
            "btw" => {
                if args.is_empty() {
                    return self.error("Usage: /btw <question>");
                }
                let Ok(a) = self.agent.try_lock() else {
                    return self.error("Wait until the current turn ends.");
                };
                drop(a);
                let agent = self.agent.clone();
                let tx = self.ui_tx.clone();
                let q = args.to_string();
                self.notice(format!("btw: {q}"));
                tokio::spawn(async move {
                    let a = agent.lock().await;
                    let body = a.side_question(&q).await.unwrap_or_else(|e| format!("Failed: {e}"));
                    let _ = tx.send(UiMsg::Aside { title: "btw".into(), body });
                });
            }
            "compare" => self.compare(args),
            "cost" => {
                let s = &self.status;
                self.notice(format!(
                    "This session: {} input, {} output tokens · ${:.4}{}",
                    crate::text::tokens(s.tokens_in),
                    crate::text::tokens(s.tokens_out),
                    s.cost,
                    if nyxar_providers::price_per_mtok(&s.model).is_none() { " (no price known for this model)" } else { "" }
                ));
            }
            "usage" => {
                let rows = self.store.usage_by_day(30).unwrap_or_default();
                let mut body = format!("{:<12}{:<24}{:>10}{:>10}{:>10}\n", "Day", "Model", "Input", "Output", "Cost");
                for (day, model, i, o, c) in rows {
                    body.push_str(&format!(
                        "{:<12}{:<24}{:>10}{:>10}{:>10}\n",
                        day,
                        crate::text::ellipsize(&model, 23),
                        crate::text::tokens(i),
                        crate::text::tokens(o),
                        format!("${c:.2}")
                    ));
                }
                self.overlay = Overlay::Text { title: "Usage, last 30 days".into(), body, scroll: 0 };
            }
            "todos" => self.overlay = Overlay::Text { title: "Todos".into(), body: self.todos_text(), scroll: 0 },
            "diff" => self.run_shell("git --no-pager diff --stat; git status --short".into()),
            "commit" => self.start_turn(
                "Look at the uncommitted changes with git (status and diff), then commit them with a clear, concise message. Do not push.".into(),
            ),
            "init" => self.start_turn(
                "Study this repository and write a concise NYXAR.md at its root for coding agents: what the project is, how to build, test and run it, the layout of the code, and conventions to follow. Keep it under 80 lines. If one exists, improve it.".into(),
            ),
            "title" | "rename" => {
                if args.is_empty() {
                    return self.error("Usage: /title <new title>");
                }
                self.title = args.to_string();
                if let Some(id) = &self.session_id {
                    let _ = self.store.set_title(id, args);
                }
            }
            "export" => self.export(args),
            "mcp" => {
                let mut body = String::new();
                if self.cfg.mcp_servers.is_empty() {
                    body.push_str("No MCP servers configured.\n\nAdd one to config.toml:\n\n[mcp_servers.github]\ncommand = \"npx\"\nargs = [\"-y\", \"@modelcontextprotocol/server-github\"]\nenv = { GITHUB_TOKEN = \"...\" }\n");
                }
                for (name, n) in self.mcp.servers() {
                    body.push_str(&format!("● {name}  {n} tools\n"));
                    for t in self.mcp.tools().iter().filter(|t| t.server == name) {
                        body.push_str(&format!("    {}  {}\n", t.name, crate::text::ellipsize(&t.description, 60)));
                    }
                }
                for e in &self.mcp.errors {
                    body.push_str(&format!("✗ {e}\n"));
                }
                self.overlay = Overlay::Text { title: "MCP".into(), body, scroll: 0 };
            }
            "permissions" | "allowed" => {
                let mut body = format!("Mode: {}\n\nAlways allowed commands (config):\n", self.status.mode.label());
                for c in &self.cfg.allow_commands {
                    body.push_str(&format!("  {c}\n"));
                }
                if let Ok(a) = self.agent.try_lock() {
                    body.push_str("\nAllowed this session:\n");
                    for t in &a.rules.tools {
                        body.push_str(&format!("  tool {t}\n"));
                    }
                    for c in &a.rules.commands {
                        body.push_str(&format!("  command {c}…\n"));
                    }
                }
                self.overlay = Overlay::Text { title: "Permissions".into(), body, scroll: 0 };
            }
            "profile" => {
                if args.is_empty() {
                    let names: Vec<_> = self.cfg.profiles.keys().cloned().collect();
                    return self.notice(if names.is_empty() { "No profiles in config.toml.".into() } else { format!("Profiles: {}", names.join(", ")) });
                }
                match self.cfg.apply_profile(args) {
                    Ok(()) => {
                        let (p, m, e) = (self.cfg.provider.clone(), self.cfg.model.clone(), self.cfg.effort.clone());
                        self.apply_model(&p, &m, false);
                        self.set_effort(&e);
                        self.notice(format!("Profile: {args}"));
                    }
                    Err(e) => self.error(e.to_string()),
                }
            }
            "theme" => {
                self.cfg.theme = if self.cfg.theme == "mono_light" { "mono_dark".into() } else { "mono_light".into() };
                self.theme = Theme::by_name(&self.cfg.theme);
                self.save_cfg();
            }
            "lang" | "language" => {
                let l = if args.is_empty() { if i18n::is_russian() { "en" } else { "ru" } } else { args };
                self.cfg.language = l.to_string();
                i18n::set_language(l);
                self.save_cfg();
                self.notice(format!("Language: {l}"));
            }
            "doctor" => {
                let cfg = self.cfg.clone();
                let tx = self.ui_tx.clone();
                self.notice("Running checks…");
                tokio::spawn(async move {
                    let text = crate::doctor::run(&cfg).await;
                    let _ = tx.send(UiMsg::Doctor(text));
                });
            }
            "config" => {
                let p = Config::path().map(|p| p.display().to_string()).unwrap_or_default();
                self.notice(format!("Config: {p}"));
            }
            "clear" | "cls" => {
                self.entries.retain(|e| matches!(e, Entry::Banner));
                self.scroll = 0;
            }
            "quit" | "exit" | "q" => self.quit = true,
            other => {
                let custom = self.commands.iter().find(|c| c.name == other).and_then(|c| c.template.clone());
                match custom {
                    Some(tpl) => {
                        let prompt = commands::expand(&tpl, args);
                        if busy {
                            self.queue.push_back(prompt);
                        } else {
                            self.start_turn(prompt);
                        }
                    }
                    None => self.error(format!("Unknown command /{other}. Type /help.")),
                }
            }
        }
    }

    fn compare(&mut self, question: &str) {
        if question.is_empty() {
            return self.error("Usage: /compare <question>");
        }
        let current = (self.status.provider.clone(), self.status.model.clone());
        let other = match (&self.cfg.fallback_provider, &self.cfg.fallback_model) {
            (Some(p), Some(m)) => (p.clone(), m.clone()),
            _ if current.0 == "anthropic" => {
                let m = if current.1 == "claude-opus-5-5" { "claude-sonnet-5-5" } else { "claude-opus-5-5" };
                ("anthropic".to_string(), m.to_string())
            }
            _ => ("anthropic".to_string(), "claude-opus-5-5".to_string()),
        };
        self.notice(format!("Comparing {} and {}…", current.1, other.1));
        for (pid, model) in [current, other] {
            let cfg = self.cfg.clone();
            let tx = self.ui_tx.clone();
            let q = question.to_string();
            tokio::spawn(async move {
                let body = async {
                    let p = make_provider(&cfg, &pid)?;
                    let req = ChatRequest {
                        model: model.clone(),
                        system: "Answer concisely.".into(),
                        messages: vec![user_text(&q)],
                        tools: vec![],
                        max_tokens: 16_000,
                        effort: "medium".into(),
                    };
                    let quiet = mpsc::unbounded_channel().0;
                    Ok::<String, anyhow::Error>(p.chat(&req, &quiet).await?.text())
                }
                .await
                .unwrap_or_else(|e| format!("Failed: {e}"));
                let _ = tx.send(UiMsg::Aside { title: model, body });
            });
        }
    }

    fn export(&mut self, path: &str) {
        let Some(id) = self.session_id.clone() else { return self.error("Nothing to export yet.") };
        let Ok(Some(meta)) = self.store.get(&id) else { return };
        let messages = self.store.load_messages(&id).unwrap_or_default();
        let md = nyxar_store::export_markdown(&meta, &messages);
        let target = if path.is_empty() { self.cwd.join(format!("nyxar-{}.md", &id[..8])) } else { self.cwd.join(path) };
        match std::fs::write(&target, md) {
            Ok(()) => self.notice(format!("Exported to {}", target.display())),
            Err(e) => self.error(e.to_string()),
        }
    }

    fn help_text(&self) -> String {
        let mut s = String::from(
            "Keys\n\
  enter            send (queued while nyxar works)\n\
  shift+enter      new line (also alt+enter, ctrl+j)\n\
  shift+tab        cycle mode: ask → auto-edit → auto-accept → plan\n\
  esc              interrupt · on an empty prompt: rewind\n\
  ctrl+c           clear prompt · interrupt · twice to quit\n\
  ctrl+r           search prompt history\n\
  ctrl+o           expand diffs, output and thinking\n\
  ctrl+t           task list\n\
  pgup / pgdn      scroll · end to jump back\n\
  @path            attach a file or image · tab completes\n\
  !command         run a shell command; its output goes to the next prompt\n\nCommands\n",
        );
        for c in &self.commands {
            s.push_str(&format!("  /{:<14} {}\n", c.name, c.description));
        }
        s
    }
}

fn ago(t: chrono::DateTime<chrono::Utc>) -> String {
    let secs = (chrono::Utc::now() - t).num_seconds().max(0);
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> App {
        let (tx, _rx) = mpsc::unbounded_channel();
        let store = Store::open_in_memory().unwrap();
        let cfg = Config { providers: nyxar_config::builtin_providers(), ..Default::default() };
        App::new(cfg, store, std::env::temp_dir(), tx)
    }

    #[tokio::test]
    async fn large_paste_collapses_and_expands() {
        let mut app = test_app();
        app.input.insert_str("look at this ");
        let blob = (1..=40).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        app.paste(&blob);
        let shown = app.input.text();
        // The editor holds a short placeholder, not the whole blob.
        assert!(shown.contains("вставка #1"));
        assert!(shown.contains("40 стр"));
        assert!(!shown.contains("line 20"));
        assert!(shown.chars().count() < 80);
        // The real text comes back on expansion.
        let full = app.expand_pastes(&shown);
        assert!(full.contains("line 1"));
        assert!(full.contains("line 40"));
        assert!(full.starts_with("look at this"));
    }

    #[tokio::test]
    async fn short_paste_stays_inline() {
        let mut app = test_app();
        app.paste("just a short note");
        assert_eq!(app.input.text(), "just a short note");
        assert!(app.pastes.is_empty());
    }

    #[test]
    fn auto_accept_is_in_the_shift_tab_cycle() {
        let mut m = PermissionMode::Ask;
        let mut seen = Vec::new();
        for _ in 0..4 {
            m = m.next();
            seen.push(m);
        }
        assert!(seen.contains(&PermissionMode::Bypass));
        assert_eq!(m, PermissionMode::Ask);
    }
}
