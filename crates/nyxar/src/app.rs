//! Application state and behaviour of the interactive interface.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use nyxar_config::{Config, ProviderEntry, ProviderKind, Secrets};
use nyxar_core::diff::DiffSummary;
use nyxar_core::tools::{Todo, call_summary};
use nyxar_core::{AGENTS_TOOL, Agent, AgentEvent, Decision, Mate, MateState, PermissionMode, PermissionRequest, SharedMode, TEAM_TOOL, ULTRACODE, WindowFrom, generate_title, is_limit};
use nyxar_mcp::McpHub;
use nyxar_providers::chatgpt::USAGE_PAGE;
use nyxar_providers::{
    ChatRequest, ChatResponse, ModelInfo, Provider, SharedProvider, StreamEvent, Usage, anthropic_models, build_provider, user_text,
};
use nyxar_store::Store;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::task::JoinHandle;

use crate::attach::{self, Content, Image};
use crate::card::Card;
use crate::clip::{self, Clip};
use crate::signin;
use crate::commands::{self, Command};
use crate::i18n::{self, t, tr};
use crate::dictate::{Rebind, Voice, VoiceOffer};
use crate::input::Input;
use crate::keys::{Keys, SHORTCUTS, VOICE, latin, normalize};
use crate::pet::{Mood, Pet};
use crate::recount::{Ledger, noted};
use crate::select::Selection;
use crate::settings::{self, EFFORTS, Kind};
use crate::side::Side;
use crate::theme::Theme;
use crate::update;
use crate::voice::{self, Said};

pub enum Entry {
    Banner,
    /// A prompt as it was shown, and as sent when attachments made it longer.
    User { text: String, full: Option<String> },
    Assistant(String),
    Thinking(String),
    Tool { id: String, name: String, summary: String, done: Option<(bool, String)>, diff: Option<DiffSummary> },
    /// The teammates of one round and how far they are.
    Team { id: String, mates: Vec<MateState> },
    Notice(String),
    /// Something the user asked for is done.
    Success(String),
    /// A limit, or something that needs another try.
    Warning(String),
    Error(String),
    Shell { command: String, output: Option<(bool, String)> },
    /// An answer that is not part of the conversation (/compare).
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
    /// Who works along on /team.
    Team,
    Resume,
    Rewind,
    History,
    Provider,
    /// The language to speak.
    Voice,
    Shortcut,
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
    pub window: Option<WindowField>,
}

/// The context size being typed for a model of the list. The list may still
/// grow meanwhile, so the model stands here and not just under the cursor.
pub struct WindowField {
    pub provider: String,
    pub model: String,
    pub typed: String,
}

impl Picker {
    pub fn new(kind: PickKind, title: &str, items: Vec<PickItem>, hint: &str) -> Self {
        Self { kind, title: title.into(), items, filter: String::new(), sel: 0, hint: hint.into(), armed: None, loading: 0, window: None }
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
    /// Where the provider hands out its keys.
    pub page: Option<&'static str>,
    /// The page is open: a key that the user copies there is taken.
    pub watching: bool,
    /// A copied or pasted key is being checked and will be saved if it works.
    pub checking: bool,
}

impl LoginForm {
    fn open_page(&mut self) {
        let Some(page) = self.page else { return };
        self.message = signin::open_in_browser(page).err().map(|e| format!("⚠ {e}"));
        self.watching = self.message.is_none();
    }

    /// The user changed the key by hand, so what was found out is not about it.
    fn edited(&mut self) {
        if std::mem::take(&mut self.checking) {
            self.message = None;
        }
    }
}

/// Waits for the user to sign in in the browser.
pub struct SignInBox {
    /// The provider, and how it is called.
    pub id: String,
    pub label: String,
    /// An account was used before, and this is an attempt with another one.
    pub known: bool,
    pub other: bool,
    /// This attempt has ended; enter starts a new one.
    pub over: bool,
    pub link: String,
    /// Whether the browser comes back here by itself.
    pub here: bool,
    pub pasted: String,
    pub message: Option<String>,
    pub send: UnboundedSender<String>,
}

impl SignInBox {
    fn open(&mut self) {
        self.message = signin::open_in_browser(&self.link).err().map(|e| format!("⚠ {e}"));
    }
}

pub struct PermissionPrompt {
    pub req: PermissionRequest,
    pub sel: usize,
    pub note: Option<String>,
    /// First visible row of a long command.
    pub scroll: usize,
}

pub enum Overlay {
    None,
    Picker(Picker),
    Login(LoginForm),
    SignIn(SignInBox),
    Permission(PermissionPrompt),
    Text { title: String, body: String, scroll: usize },
    Settings(SettingsMenu),
    /// Asks before the first download for voice input.
    VoiceOffer(VoiceOffer),
    /// Waits for the new key of a shortcut.
    Rebind(Rebind),
}

#[derive(Default)]
pub struct SettingsMenu {
    pub sel: usize,
    /// The text being typed for the selected setting.
    pub edit: Option<String>,
    pub error: Option<String>,
}

pub enum UiMsg {
    Agent(AgentEvent),
    /// From the side chat, with the number of its question.
    Side(u64, AgentEvent),
    Models { provider: String, result: Result<Vec<ModelInfo>, String> },
    Title(String),
    LoginTest(String),
    /// Whether a copied key works, or why it does not.
    KeyChecked { provider: String, key: String, result: Result<(), String> },
    /// The key from a sign-in in the browser.
    SignedIn { provider: String, model: String },
    /// What went wrong with it, and whether that was the end of it.
    SignInProblem(String, bool),
    /// Whether OpenAI confirmed the end of a sign-in.
    SignedOut(Result<bool, String>),
    Aside { title: String, body: String },
    ShellDone { command: String, output: String, ok: bool },
    Mcp(Arc<McpHub>),
    Doctor(String),
    Screenshot(Result<Option<Image>, String>),
    /// From the recognizer, with the number of the recording.
    Voice(u64, Said),
    /// Percents of a language, or why it did not come.
    VoiceFile(Result<u8, String>),
    VoiceReady,
    Update(Result<Update, String>),
    /// Files and git branch, read again after a turn.
    Workspace { files: Vec<String>, branch: Option<String> },
}

/// How far an update has got. The version is empty while it is looked up.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Update {
    /// Nothing newer is known.
    None,
    Available(String),
    Loading(String, u8),
    /// On disk; a restart brings it up.
    Installed(String),
}

/// The title of the task list.
const TODOS: &str = "Todos";

/// How often an open nyxar looks for a new version.
const CHECK_EVERY: Duration = Duration::from_secs(3600);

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
    let key = signin::key(id, entry).map(|k| k.0);
    if key.is_none() && !entry.key_optional && entry.kind != ProviderKind::Anthropic {
        bail!("{} is not connected. Sign in with /login.", entry.label);
    }
    build_provider(id, entry, key)
}

/// Asks the provider for something small with `typed`, or with the saved key if
/// it is empty. Either way returns what to tell the user.
async fn try_key(mut cfg: Config, id: String, typed: String) -> Result<String, String> {
    let ask = async {
        let mut entry = if id == "__custom" {
            bail!("Save the endpoint first, then test it from the list.")
        } else {
            cfg.providers.remove(&id).ok_or_else(|| anyhow!("unknown provider"))?
        };
        let key = if typed.is_empty() { signin::key(&id, &entry).map(|k| k.0) } else { Some(typed) };
        if signin::key_page(&id, &entry).is_some() {
            // With models of its own the list would do without an answer.
            entry.models.clear();
        }
        if signin::offered(&id, &entry) {
            let Some(key) = &key else { bail!("{} is not connected. Sign in with /login.", entry.label) };
            if id == signin::PROVIDER {
                signin::check_key(&entry, key).await?;
            }
        }
        let p = build_provider(&id, &entry, key)?;
        if entry.kind == ProviderKind::Anthropic {
            let req = ChatRequest {
                model: "claude-haiku-5-5".into(),
                system: String::new(),
                messages: vec![user_text("Reply with OK.")],
                tools: vec![],
                max_tokens: 1024,
                effort: "low".into(),
                temperature: None,
            };
            let quiet = mpsc::unbounded_channel().0;
            p.send(&req, &quiet).await?;
            Ok::<String, anyhow::Error>("✓ Connection works.".into())
        } else {
            let n = tokio::time::timeout(std::time::Duration::from_secs(15), p.list_models()).await??.len();
            Ok(format!("✓ Connection works: {n} models available."))
        }
    };
    ask.await.map_err(|e| format!("{} Test failed: {e}", if is_limit(&e.to_string()) { "⚠" } else { "✗" }))
}

fn make_fallback(cfg: &Config) -> Option<(SharedProvider, String)> {
    let provider = make_provider(cfg, cfg.fallback_provider.as_ref()?).ok()?;
    Some((provider, cfg.fallback_model.clone()?))
}

/// Looks for a connected provider that can search the web. The plan of ChatGPT
/// comes first: a search costs nothing extra there.
pub fn find_searcher(cfg: &Config) -> nyxar_core::FindSearcher {
    let cfg = cfg.clone();
    std::sync::Arc::new(move |active| {
        [signin::CHATGPT, "anthropic", "openai", "openrouter"].iter().filter(|id| **id != active).find_map(|id| {
            signin::key(id, cfg.provider_entry(id)?)?;
            make_provider(&cfg, id).ok().filter(|p| p.can_search())
        })
    })
}

/// The models that work along with the active one, and why some of them cannot.
pub fn make_team(cfg: &Config) -> (Vec<Mate>, Vec<String>) {
    let (mut mates, mut problems) = (Vec::new(), Vec::new());
    for id in &cfg.team {
        let made = settings::split_model(cfg, id).and_then(|(p, m)| Ok((make_provider(cfg, p)?, p, m)));
        match made {
            Ok((_, p, m)) if p == cfg.provider && m == cfg.model => {}
            Ok((provider, p, m)) => mates.push(Mate { provider, provider_id: p.into(), model: m.into() }),
            Err(e) => problems.push(format!("{id}: {e}")),
        }
    }
    (mates, problems)
}

pub fn key_status(id: &str, entry: &ProviderEntry) -> String {
    match signin::key(id, entry) {
        Some((k, nyxar_config::KeySource::Keychain)) => format!("{}  {}", t("connected"), signin::shown(entry, &k)),
        Some((k, nyxar_config::KeySource::Env)) => format!("{}  {}", t("from env"), signin::shown(entry, &k)),
        None if entry.key_optional => t("no key needed").to_string(),
        None if id == signin::CHATGPT && signin::offered(id, entry) => tr("Continue with ChatGPT, Plus or Pro", "Continue with ChatGPT, Plus или Pro").to_string(),
        None if signin::offered(id, entry) => tr("sign in with an account, no key", "вход по аккаунту, без ключа").to_string(),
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
    /// Where settings are saved; None keeps them in memory.
    pub config_path: Option<PathBuf>,
    pub theme: Theme,
    pub store: Store,
    pub cwd: PathBuf,
    pub branch: Option<String>,
    pub agent: Arc<Mutex<Agent>>,
    /// The provider of the active model, also for use while the agent works.
    pub provider: SharedProvider,
    pub side: Side,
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
    pub pet: Pet,
    pub voice: Voice,
    pub keys: Keys,
    /// Lines of the transcript that need not be laid out again.
    pub cache: crate::ui::Cache,
    pub sel: Selection,
    /// What the last command said.
    pub card: Option<Card>,
    /// Provider and model to try when the active one fails.
    pub fallback: Option<(SharedProvider, String)>,
    /// The config file as it was when it was opened in an editor.
    opened: Option<(std::time::SystemTime, Config)>,
    /// When the request goes out again after a limit.
    pub waiting: Option<Instant>,
    /// Lines between the end of the transcript and the last one on screen.
    pub scroll: usize,
    /// Rows the transcript was last drawn in.
    pub height: usize,
    pub expand: bool,
    pub status: Status,
    /// What the models of this chat used, to count its price again.
    pub ledger: Ledger,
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
    /// The agent's permission mode, which it reads before every tool call.
    pub agent_mode: SharedMode,
    /// The clipboard holds a picture that was not attached yet.
    pub clip_image: bool,
    clip_seen: Option<u32>,
    /// The turn in progress carries images.
    pub sent_images: bool,
    pub update: Update,
    /// When to look for a new version; never, unless set.
    pub next_check: Option<Instant>,
    /// Set to leave and start the installed version.
    pub restart: bool,
    /// The sign-in that waits for the browser. It goes on when a question of
    /// the agent takes the place of its window.
    signing_in: Option<tokio::task::AbortHandle>,
    /// The form for a key while a question of the agent is in its place, and the
    /// clipboard as it was seen until then.
    login_aside: Option<(LoginForm, Option<u32>)>,
    /// The key that was just saved. It often gets pasted too, out of habit.
    taken: Option<String>,
}

/// How Yux works with a tool.
fn tool_mood(tool: &str) -> Mood {
    match tool {
        "read_file" | "grep" | "glob" => Mood::Read,
        "write_file" | "edit_file" => Mood::Write,
        "web_search" | "web_fetch" => Mood::Fetch,
        _ => Mood::Work,
    }
}

/// Whether a paste is too long to show in the editor as it is.
fn is_long(text: &str, max_lines: usize) -> bool {
    max_lines > 0 && (text.lines().count() > max_lines || text.chars().count() > INLINE_CHARS)
}

/// Puts a long text behind a label of the editor.
fn fold_long(input: &mut Input, text: String, max_lines: usize) -> String {
    if !is_long(&text, max_lines) {
        return text;
    }
    input.chips.add_text(text.clone()).map_or(text, String::from)
}

fn count_images(messages: &[Value]) -> usize {
    messages.iter().filter_map(|m| m["content"].as_array()).flatten().filter(|b| b["type"] == "image").count()
}

/// The contents of the last ``` block in a Markdown text.
fn last_code_block(text: &str) -> Option<String> {
    let mut last = None;
    let mut open: Option<Vec<&str>> = None;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            match open.take() {
                Some(lines) => last = Some(lines.join("\n")),
                None => open = Some(Vec::new()),
            }
        } else if let Some(lines) = &mut open {
            lines.push(line);
        }
    }
    last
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

/// Longer single-line pastes fold too: they would fill the whole editor.
const INLINE_CHARS: usize = 1000;
/// Prompts above this size are not kept for later runs.
const HISTORY_CHARS: usize = 100_000;

pub fn display_name(tool: &str) -> String {
    match tool {
        "read_file" => "Read".into(),
        "write_file" => "Write".into(),
        "edit_file" => "Update".into(),
        "glob" => "Glob".into(),
        "grep" => "Search".into(),
        "bash" => "Bash".into(),
        "web_search" => "Web search".into(),
        "web_fetch" => "Fetch".into(),
        "todo_write" => "Todos".into(),
        TEAM_TOOL => "Team".into(),
        AGENTS_TOOL => "Agents".into(),
        other => match other.strip_prefix("mcp__").and_then(|r| r.split_once("__")) {
            Some((s, n)) => format!("{s} · {n}"),
            None => other.into(),
        },
    }
}

impl App {
    pub fn new(cfg: Config, store: Store, cwd: PathBuf, ui_tx: UnboundedSender<UiMsg>) -> Self {
        i18n::set_language(&cfg.language);
        let theme = Theme::of(&cfg);
        nyxar_core::set_limits(&cfg.context_windows, &cfg.max_tokens);
        // Without any there are none to replace at the start.
        if !cfg.prices.is_empty() || !cfg.cache_prices.is_empty() {
            nyxar_core::set_prices(&cfg.prices, &cfg.cache_prices);
        }
        let mut notice = None;
        let provider = match make_provider(&cfg, &cfg.provider) {
            Ok(p) => p,
            Err(e) => {
                notice = Some(e.to_string());
                Arc::new(NoProvider(format!("{e}"))) as SharedProvider
            }
        };
        let mut agent = Agent::new(provider.clone(), &cfg.provider, &cfg.model, cwd.clone());
        agent.effort = cfg.effort.clone();
        let mode = PermissionMode::parse(&cfg.permission_mode);
        agent.mode.set(mode);
        agent.allow_commands = cfg.allow_commands.clone();
        agent.allow_folders = cfg.allow_folders.clone();
        agent.hooks = cfg.hooks.clone();
        agent.budget_usd = cfg.budget_usd;
        agent.temperature = cfg.temperature;
        let fallback = make_fallback(&cfg);
        let mut input = Input::default();
        let history = store.input_history(500).unwrap_or_default();
        let history = history.into_iter().map(|h| fold_long(&mut input, h, cfg.paste_lines)).collect();
        input.load_history(history);
        let status = Status {
            provider: cfg.provider.clone(),
            model: cfg.model.clone(),
            effort: cfg.effort.clone(),
            mode,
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
            agent_mode: agent.mode.clone(),
            agent: Arc::new(Mutex::new(agent)),
            provider,
            side: Side::default(),
            session_id: None,
            title: String::new(),
            entries: vec![Entry::Banner],
            input,
            overlay: Overlay::None,
            running: None,
            turn_started: Instant::now(),
            text_open: false,
            streaming_tool: None,
            thinking: false,
            ui_tx,
            tick: 0,
            pet: Pet::new(),
            voice: Voice::default(),
            keys: Keys::new(&cfg.keys),
            cache: Default::default(),
            sel: Default::default(),
            card: None,
            waiting: None,
            scroll: 0,
            height: 0,
            expand: false,
            status,
            ledger: Ledger::default(),
            queue: VecDeque::new(),
            todos: Vec::new(),
            suggest_sel: 0,
            shell_context: Vec::new(),
            ctrl_c_at: None,
            quit: false,
            mcp: Arc::new(McpHub::default()),
            first_prompt: None,
            clip_image: false,
            fallback,
            opened: None,
            clip_seen: clip::change_count(),
            sent_images: false,
            update: Update::None,
            next_check: None,
            restart: false,
            config_path: None,
            signing_in: None,
            login_aside: None,
            taken: None,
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

    pub(crate) fn notice(&mut self, s: impl Into<String>) {
        self.entries.push(Entry::Notice(s.into()));
    }

    pub(crate) fn success(&mut self, s: impl Into<String>) {
        self.entries.push(Entry::Success(s.into()));
    }

    pub(crate) fn warn(&mut self, s: impl Into<String>) {
        self.entries.push(Entry::Warning(s.into()));
    }

    pub(crate) fn error(&mut self, s: impl Into<String>) {
        self.pet.play(Mood::Fail);
        self.entries.push(Entry::Error(s.into()));
    }

    fn bell(&self) {
        if self.cfg.notify {
            use std::io::Write;
            let _ = std::io::stdout().write_all(b"\x07");
            let _ = std::io::stdout().flush();
        }
    }

    /// Saves one change to the config file. Everything else in it stays: the
    /// config in memory may hold command-line options and a model picked for
    /// this session only.
    pub(crate) fn save_setting(&mut self, change: impl Fn(&mut Config)) {
        let Some(path) = &self.config_path else { return };
        let saved = Config::load_from(path).and_then(|mut c| {
            change(&mut c);
            c.save_to(path)
        });
        if let Err(e) = saved {
            self.error(format!("{}: {e:#}", tr("Could not save the config", "Не удалось сохранить настройки")));
        } else if self.opened.is_some() {
            // Only what the editor changes is news.
            self.opened = self.config_state();
        }
    }

    fn config_state(&self) -> Option<(std::time::SystemTime, Config)> {
        let path = self.config_path.as_ref()?;
        Some((std::fs::metadata(path).ok()?.modified().ok()?, Config::load_from(path).ok()?))
    }

    /// Opens the config file in an editor. What is changed there applies as
    /// soon as it is saved.
    fn open_config(&mut self) -> Result<()> {
        let path = self.config_path.clone().ok_or_else(|| anyhow!("no config file"))?;
        if !path.exists() {
            self.cfg.save_to(&path)?;
        }
        self.opened = self.config_state();
        let (tool, args): (_, &[&str]) = match std::env::consts::OS {
            "windows" => ("notepad.exe", &[]),
            "macos" => ("open", &["-t"]),
            _ => ("xdg-open", &[]),
        };
        let quiet = std::process::Stdio::null;
        let run = std::process::Command::new(tool).args(args).arg(&path).stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn();
        run.map_err(|e| anyhow!("{tool}: {e}"))?;
        Ok(())
    }

    /// Takes over what changed in the config file since it was opened.
    /// Returns whether anything did.
    fn reread_config(&mut self) -> bool {
        let (Some((seen, old)), Some(path)) = (&self.opened, &self.config_path) else { return false };
        let Ok(now) = std::fs::metadata(path).and_then(|m| m.modified()) else { return false };
        if now == *seen {
            return false;
        }
        let old = old.clone();
        let new = match Config::load_from(path) {
            Ok(c) => c,
            Err(e) => {
                self.opened = Some((now, old));
                self.error(format!("{}: {e:#}", tr("The config was not applied", "Настройки не применены")));
                return true;
            }
        };
        self.cfg.providers = new.providers.clone();
        self.cfg.profiles = new.profiles.clone();
        self.cfg.hooks = new.hooks.clone();
        self.cfg.context_windows = new.context_windows.clone();
        self.cfg.max_tokens = new.max_tokens.clone();
        if self.cfg.keys != new.keys {
            self.cfg.keys = new.keys.clone();
            self.read_keys();
        }
        if (&self.cfg.prices, &self.cfg.cache_prices) != (&new.prices, &new.cache_prices) {
            self.cfg.prices = new.prices.clone();
            self.cfg.cache_prices = new.cache_prices.clone();
            self.reprice();
        }
        for id in settings::all().into_iter().filter(|id| !id.is_per_model()) {
            let value = id.get(&new);
            if value != id.get(&old)
                && let Err(e) = self.change_setting(id, &value)
            {
                self.error(format!("{}: {e}", id.label()));
            }
        }
        nyxar_core::set_limits(&self.cfg.context_windows, &self.cfg.max_tokens);
        self.fallback = make_fallback(&self.cfg);
        if (&new.provider, &new.model) != (&old.provider, &old.model) {
            self.apply_model(&new.provider, &new.model, false);
        }
        self.opened = Some((now, new));
        self.success(tr("Settings from the file applied.", "Настройки из файла применены."));
        true
    }

    /// Called several times a second. Returns true when the screen changed.
    pub fn on_tick(&mut self) -> bool {
        if self.cfg.check_updates && self.next_check.is_some_and(|at| at <= Instant::now()) {
            self.next_check = Some(Instant::now() + CHECK_EVERY);
            let tx = self.ui_tx.clone();
            tokio::spawn(async move {
                // Without a network there is nothing to tell.
                if let Ok(Some(version)) = update::check().await {
                    let _ = tx.send(UiMsg::Update(Ok(Update::Available(version))));
                }
            });
        }
        let mut moved = self.cfg.pet && self.pet.update(self.mood(), Instant::now());
        moved |= self.voice_tick();
        moved |= self.reread_config();
        moved |= self.pull_selection();
        self.swap_side();
        moved |= self.pull_selection();
        self.swap_side();
        moved |= self.login_again();
        let now = clip::change_count();
        if now != self.clip_seen {
            if matches!(&self.overlay, Overlay::Login(f) if f.watching) {
                match clip::text() {
                    Ok(text) => moved |= self.take_key(&text.unwrap_or_default()),
                    // The browser is still writing. The next tick reads it.
                    Err(_) => return moved,
                }
            }
            self.clip_seen = now;
            let had = std::mem::replace(&mut self.clip_image, clip::has_image());
            return moved || had != self.clip_image;
        }
        moved
    }

    /// Scrolls while a selection is held at the edge.
    fn pull_selection(&mut self) -> bool {
        let pull = self.sel.pull();
        self.scroll = self.scroll.saturating_add_signed(pull * 2);
        self.sel.expire() || pull != 0
    }

    /// Seconds until the request goes out again.
    pub fn wait_left(&self) -> Option<u64> {
        let at = self.waiting.filter(|_| self.is_running())?;
        at.checked_duration_since(Instant::now()).map(|d| d.as_secs() + 1)
    }

    /// What Yux acts out while nothing special happens.
    fn mood(&self) -> Mood {
        let busy = |e: &Entry| match e {
            Entry::Tool { done, .. } => done.is_none(),
            Entry::Shell { output, .. } => output.is_none(),
            Entry::Team { mates, .. } => mates.iter().any(|m| m.done.is_none()),
            _ => false,
        };
        if matches!(self.overlay, Overlay::Permission(_)) {
            Mood::Ask
        } else if self.voice.is_on() {
            Mood::Listen
        } else if self.wait_left().is_some() {
            Mood::Limit
        } else if let Some(tool) = self.streaming_tool.as_deref() {
            tool_mood(tool)
        } else if let Some(e) = self.card.iter().flat_map(|c| &c.entries).chain(self.entries.iter().rev().take(20)).find(|e| busy(e)) {
            if let Entry::Tool { name, .. } = e { tool_mood(name) } else { Mood::Work }
        } else if self.is_running() {
            if self.text_open { Mood::Talk } else { Mood::Think }
        } else if !self.input.is_empty() && self.pet.touched_within(Duration::from_millis(1500)) {
            Mood::Watch
        } else {
            Mood::Idle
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
                .map(|c| (format!("/{}", c.name), c.description.clone()))
                .collect();
        }
        // What the command can take, by the letters typed so far.
        if let Some((name, typed)) = text.strip_prefix('/').and_then(|c| c.split_once(' ')) {
            let name = commands::resolve(&self.commands, name);
            let typed = typed.trim_start().to_lowercase();
            let hits: Vec<_> = commands::choices(name, &self.cfg)
                .into_iter()
                .filter(|(v, _)| v.to_lowercase().starts_with(&typed))
                .map(|(v, about)| (format!("/{name} {v}"), about))
                .collect();
            if !hits.is_empty() {
                return hits;
            }
        }
        let (_, word) = self.input.current_word();
        if let Some(q) = word.strip_prefix('@') {
            let q = q.to_lowercase();
            let mut hits: Vec<&String> = self.files.iter().filter(|f| commands::fuzzy(f, &q)).collect();
            hits.sort_by_key(|f| (!f.to_lowercase().contains(&q), f.len()));
            return hits.into_iter().take(50).map(|f| (attach::mention(f), String::new())).collect();
        }
        vec![]
    }

    fn accept_suggestion(&mut self) -> bool {
        let s = self.suggestions();
        let Some((value, _)) = s.get(self.suggest_sel.min(s.len().saturating_sub(1))) else { return false };
        let value = value.clone();
        if self.offer_choices(&value) {
            return true;
        }
        if value.starts_with('/') {
            self.input.set(&format!("{value} "));
        } else {
            self.input.replace_current_word(&format!("{value} "));
        }
        self.suggest_sel = 0;
        true
    }

    /// Shows what `/name` can take, with the current one selected. Returns
    /// whether there is anything to choose.
    fn offer_choices(&mut self, command: &str) -> bool {
        let Some(name) = command.strip_prefix('/') else { return false };
        let all = commands::choices(name, &self.cfg);
        if all.is_empty() {
            return false;
        }
        let now = match name {
            "effort" => self.status.effort.as_str(),
            "mode" => match self.status.mode {
                PermissionMode::AcceptEdits => "auto",
                m => m.as_str(),
            },
            _ => i18n::language(),
        };
        self.suggest_sel = all.iter().position(|(v, _)| v == now).unwrap_or(0);
        self.input.set(&format!("{command} "));
        true
    }

    // ----- terminal events ----------------------------------------------

    pub async fn on_event(&mut self, ev: Event) {
        if matches!(ev, Event::Key(_) | Event::Paste(_)) {
            self.pet.touch();
        }
        let to_side = match &ev {
            Event::Mouse(m) => self.is_for_side(m),
            _ => self.side_has_keys(),
        };
        if to_side {
            self.swap_side();
        }
        self.handle(ev).await;
        if to_side {
            self.swap_side();
        }
    }

    /// Which chat the mouse is about. A click also gives it the keys.
    fn is_for_side(&mut self, m: &MouseEvent) -> bool {
        if !self.side.open || !matches!(self.overlay, Overlay::None | Overlay::Permission(_)) || self.sel.is_held() {
            return false;
        }
        let over = self.side.area.contains((m.column, m.row).into());
        if matches!(m.kind, MouseEventKind::Down(MouseButton::Left)) && !self.pet.is_at(m.column, m.row) {
            self.side.focus = over;
        }
        over || self.other_selection().is_held()
    }

    async fn handle(&mut self, ev: Event) {
        match ev {
            Event::Key(k) if self.keys.is(VOICE, &k) && !matches!(self.overlay, Overlay::Rebind(_)) => {
                if k.kind == KeyEventKind::Release { self.voice_let_go() } else { self.voice_press() }
            }
            // The terminal kept ctrl+v, and has no text to paste.
            Event::Key(k) if k.kind == KeyEventKind::Release => {
                if k.code == KeyCode::Char('v') && matches!(self.overlay, Overlay::None) && !self.voice.is_on() && clip::has_only_image() {
                    self.paste_clipboard(true).await;
                }
            }
            Event::Key(k) if self.voice.is_on() && matches!(self.overlay, Overlay::None) => self.on_voice_key(normalize(k)),
            Event::Key(k) => self.on_key(normalize(k)).await,
            Event::Paste(_) if self.voice.is_on() && matches!(self.overlay, Overlay::None) => {}
            Event::Paste(s) => {
                let line = s.trim().lines().next().unwrap_or_default();
                if self.take_key(line) {
                    return;
                }
                // Once, so that the key can still be pasted on purpose.
                if self.taken.take_if(|key| *key == s.trim()).is_some() {
                    return self.notice(tr("This key is already saved, so it was not pasted here.", "Этот ключ уже сохранён, поэтому сюда он не вставлен."));
                }
                match &mut self.overlay {
                    Overlay::Login(f) => {
                        f.edited();
                        f.fields[f.focus].value.push_str(line);
                    }
                    Overlay::SignIn(f) => f.pasted.push_str(line),
                    Overlay::Picker(Picker { window: Some(w), .. }) => w.typed.push_str(line),
                    Overlay::Picker(p) => {
                        p.filter.push_str(line);
                        p.sel = 0;
                    }
                    Overlay::Settings(SettingsMenu { edit: Some(v), .. }) => v.push_str(line),
                    Overlay::Permission(PermissionPrompt { note: Some(n), .. }) => n.push_str(&s.replace('\n', " ")),
                    // Some terminals send an empty paste for a picture.
                    _ if s.is_empty() => self.paste_clipboard(true).await,
                    _ => self.paste(&s).await,
                }
            }
            Event::Mouse(m) => match m.kind {
                MouseEventKind::Down(_) if self.pet.is_at(m.column, m.row) => {
                    self.pet.touch();
                    self.pet.play(Mood::Love);
                }
                MouseEventKind::Down(MouseButton::Left) if matches!(self.overlay, Overlay::None) && self.voice.button.contains((m.column, m.row).into()) => self.voice_press(),
                MouseEventKind::Up(MouseButton::Left) if self.voice.is_on() && !self.sel.is_held() => self.voice_let_go(),
                MouseEventKind::Down(MouseButton::Left) if matches!(self.overlay, Overlay::None) => {
                    self.sel.press(m.column, m.row, self.scroll == 0, &self.cache);
                    self.other_selection().clear();
                }
                MouseEventKind::Drag(MouseButton::Left) => self.sel.drag(m.column, m.row, &self.cache),
                MouseEventKind::Up(MouseButton::Left) if self.sel.is_held() => {
                    self.sel.drag(m.column, m.row, &self.cache);
                    if self.sel.release() {
                        self.scroll = 0;
                    }
                    self.copy_selection();
                }
                MouseEventKind::ScrollUp => self.wheel(-1, (m.column, m.row).into()),
                MouseEventKind::ScrollDown => self.wheel(1, (m.column, m.row).into()),
                _ => {}
            },
            _ => {}
        }
    }

    /// Scrolls whatever is on top.
    fn wheel(&mut self, by: isize, at: ratatui::layout::Position) {
        let step = |v: usize, n: isize| v.saturating_add_signed(by * n);
        match &mut self.overlay {
            Overlay::Permission(p) => p.scroll = step(p.scroll, 2),
            Overlay::None if self.card.as_ref().is_some_and(|c| c.area.contains(at)) => {
                if let Some(c) = &mut self.card {
                    c.scroll = step(c.scroll, 2);
                }
            }
            Overlay::None => {
                self.sel.scrolled();
                self.scroll = self.scroll.saturating_add_signed(-by * 3);
            }
            Overlay::Text { scroll, .. } => *scroll = step(*scroll, 3),
            Overlay::Picker(p) if p.window.is_some() => {}
            Overlay::Picker(p) => p.sel = step(p.sel, 1).min(p.visible().len().saturating_sub(1)),
            Overlay::Settings(m) if m.edit.is_none() => m.sel = step(m.sel, 1).min(settings::all().len() - 1),
            Overlay::Settings(_) | Overlay::Login(_) | Overlay::SignIn(_) | Overlay::VoiceOffer(_) | Overlay::Rebind(_) => {}
        }
    }

    async fn on_key(&mut self, k: KeyEvent) {
        if !matches!(self.overlay, Overlay::None) {
            self.on_overlay_key(k).await;
            return;
        }
        // A shortcut may have moved to another key.
        let Some(k) = self.keys.usual_for(k) else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);

        if self.sel.is_shown() {
            match k.code {
                KeyCode::Char('c') if ctrl => {
                    self.copy_selection();
                    self.sel.clear();
                    return;
                }
                KeyCode::Esc => {
                    self.sel.clear();
                    if !self.is_running() {
                        return;
                    }
                }
                KeyCode::Char(_) | KeyCode::Enter | KeyCode::Backspace | KeyCode::Delete => self.sel.clear(),
                _ => {}
            }
        }

        if ctrl && k.code == KeyCode::Char('c') {
            if !self.input.is_empty() {
                self.input.clear();
            } else if self.is_running() {
                self.interrupt();
            } else if self.side.here {
                self.close_side();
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
            KeyCode::F(1) => self.command("help", "").await,
            KeyCode::F(2) => self.command("settings", "").await,
            // The price is about the main chat, whichever of the two has the keys.
            KeyCode::F(3) if self.side_has_keys() => self.submit_aside("/recount".into()).await,
            KeyCode::F(3) => self.typed_command("recount", "").await,
            KeyCode::Char('v') if ctrl => self.paste_clipboard(false).await,
            KeyCode::Char('v') if alt => self.paste_clipboard(true).await,
            KeyCode::Char('s') if alt => self.take_screenshot(),
            KeyCode::Char('c') if alt => self.copy_answer(""),
            KeyCode::Char('z') if ctrl && shift => self.input.redo(),
            KeyCode::Char('z') if ctrl => self.input.undo(),
            KeyCode::Char('y') if ctrl => self.input.redo(),
            KeyCode::Enter if shift || alt || ctrl => self.input.insert('\n'),
            KeyCode::Char('j') if ctrl => self.input.insert('\n'),
            KeyCode::Enter if self.input.continue_line() => {}
            KeyCode::Enter => {
                let text = self.input.text();
                let chosen = suggestions.get(self.suggest_sel.min(suggestions.len().saturating_sub(1))).map(|s| s.0.clone());
                if chosen.is_some() && !text.starts_with('/') {
                    self.accept_suggestion();
                } else if let Some(v) = chosen.filter(|v| v.starts_with('/')) {
                    if !self.offer_choices(&v) {
                        self.input.set(&v);
                        self.submit().await;
                    }
                } else {
                    self.submit().await;
                }
            }
            KeyCode::Tab if !suggestions.is_empty() => {
                self.accept_suggestion();
            }
            KeyCode::Tab if self.side.open => self.side.focus = !self.side.focus,
            KeyCode::BackTab => self.cycle_mode(),
            KeyCode::Esc if self.card.is_some() && suggestions.is_empty() => self.close_card(),
            KeyCode::PageUp | KeyCode::PageDown if self.card.as_ref().is_some_and(|c| c.cut) => {
                if let Some(c) = &mut self.card {
                    c.scroll = if k.code == KeyCode::PageUp { c.scroll.saturating_sub(5) } else { c.scroll.saturating_add(5) };
                }
            }
            KeyCode::Esc => {
                if self.is_running() {
                    self.interrupt();
                } else if !suggestions.is_empty() {
                    self.input.clear();
                } else if self.side.here {
                    self.close_side();
                } else if self.input.is_empty() {
                    self.open_rewind();
                }
            }
            KeyCode::Up if !suggestions.is_empty() => {
                self.suggest_sel = self.suggest_sel.min(suggestions.len()).checked_sub(1).unwrap_or(suggestions.len() - 1);
            }
            KeyCode::Down if !suggestions.is_empty() => self.suggest_sel = (self.suggest_sel + 1) % suggestions.len(),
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
                if self.input.is_empty() && self.side.here {
                    self.close_side();
                } else if self.input.is_empty() {
                    self.quit = true;
                } else {
                    self.input.delete();
                }
            }
            KeyCode::Char('l') if ctrl && self.side.here => self.clear_aside(),
            KeyCode::Char('l') if ctrl => {
                self.card = None;
                self.entries.retain(|e| matches!(e, Entry::Banner));
                self.scroll = 0;
            }
            KeyCode::Char('o') if ctrl => self.expand = !self.expand,
            // The list belongs to the main prompt.
            KeyCode::Char('r') if ctrl && self.side.here => {}
            KeyCode::Char('r') if ctrl => self.open_history(),
            KeyCode::Char('t') if ctrl => {
                self.overlay = Overlay::Text { title: TODOS.into(), body: self.todos_text(), scroll: 0 };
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
            KeyCode::Char(c) if !ctrl && !alt => {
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
        self.agent_mode.set(mode);
    }

    fn interrupt(&mut self) {
        if let Some(h) = self.running.take() {
            h.abort();
        }
        for e in &mut self.entries {
            if let Entry::Tool { done: d @ None, .. } = e {
                *d = Some((false, t("Interrupted").into()));
            }
            if let Entry::Team { mates, .. } = e {
                for m in mates.iter_mut().filter(|m| m.done.is_none()) {
                    (m.done, m.now, m.report) = (Some(false), None, t("Interrupted").into());
                }
            }
        }
        if matches!(self.overlay, Overlay::Permission(_)) {
            self.overlay = Overlay::None;
        }
        self.thinking = false;
        self.text_open = false;
        self.streaming_tool = None;
        if self.side.here {
            self.end_round();
        }
        // Queued prompts go back to the editor instead of getting lost.
        if !self.queue.is_empty() {
            let mut waiting: Vec<String> = self.queue.drain(..).collect();
            if !self.input.is_empty() {
                waiting.push(self.input.text());
            }
            self.input.set(&waiting.join("\n"));
        }
        self.waiting = None;
        self.warn(t("Interrupted"));
        self.pet.play(Mood::Startle);
    }

    // ----- overlays ------------------------------------------------------

    async fn on_overlay_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let overlay = std::mem::replace(&mut self.overlay, Overlay::None);
        self.overlay = match overlay {
            Overlay::None => Overlay::None,
            Overlay::Text { title, body, scroll } => match k.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | 'й') => Overlay::None,
                KeyCode::Char(c) if ctrl && matches!(latin(c), 't' | 'c') => Overlay::None,
                KeyCode::Home => Overlay::Text { title, body, scroll: 0 },
                // Drawing it takes this back to the last page.
                KeyCode::End => Overlay::Text { title, body, scroll: usize::MAX },
                KeyCode::Up => Overlay::Text { title, body, scroll: scroll.saturating_sub(1) },
                KeyCode::Down => Overlay::Text { title, body, scroll: scroll.saturating_add(1) },
                KeyCode::PageUp => Overlay::Text { title, body, scroll: scroll.saturating_sub(10) },
                KeyCode::PageDown => Overlay::Text { title, body, scroll: scroll.saturating_add(10) },
                _ => Overlay::Text { title, body, scroll },
            },
            Overlay::Settings(m) => return self.on_settings_key(m, k).await,
            Overlay::Rebind(r) => return self.on_rebind_key(r, k),
            Overlay::VoiceOffer(offer) => {
                if self.on_offer_key(&offer, k) {
                    self.overlay = Overlay::VoiceOffer(offer);
                }
                return;
            }
            Overlay::Permission(p) if k.code == KeyCode::Tab && self.side.open => {
                self.side.focus = true;
                Overlay::Permission(p)
            }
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
                    let code = match k.code {
                        KeyCode::Char(c) => KeyCode::Char(latin(c)),
                        other => other,
                    };
                    let choice = match code {
                        KeyCode::PageUp => {
                            p.scroll = p.scroll.saturating_sub(5);
                            None
                        }
                        KeyCode::PageDown => {
                            p.scroll += 5;
                            None
                        }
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
                KeyCode::Char('o') if ctrl => {
                    f.open_page();
                    Overlay::Login(f)
                }
                KeyCode::Char('t') if ctrl => {
                    self.test_login(&f);
                    f.message = Some("Testing…".into());
                    Overlay::Login(f)
                }
                KeyCode::Enter => {
                    self.finish_login(f);
                    return;
                }
                KeyCode::Backspace => {
                    f.edited();
                    f.fields[f.focus].value.pop();
                    Overlay::Login(f)
                }
                KeyCode::Char(c) if !ctrl => {
                    f.edited();
                    f.fields[f.focus].value.push(c);
                    Overlay::Login(f)
                }
                _ => Overlay::Login(f),
            },
            Overlay::SignIn(mut f) => {
                match k.code {
                    KeyCode::Esc => {
                        self.stop_sign_in();
                        self.renew_keys();
                        return self.open_login();
                    }
                    KeyCode::Char('k') if ctrl => {
                        self.stop_sign_in();
                        // The keys for the models of ChatGPT are those of OpenAI.
                        let provider = if f.id == signin::CHATGPT { "openai" } else { &f.id };
                        return self.start_login(provider);
                    }
                    KeyCode::Char('n') if ctrl && f.known && !f.other => return self.start_sign_in(&f.id, true, true).await,
                    KeyCode::Char('y') if ctrl => {
                        f.message = Some(match clip::copy(&f.link) {
                            Ok(()) => format!("✓ {}", tr("Link copied", "Ссылка скопирована")),
                            Err(e) => format!("✗ {e}"),
                        });
                    }
                    KeyCode::Enter if f.over => return self.start_sign_in(&f.id, f.other, true).await,
                    KeyCode::Enter if f.pasted.trim().is_empty() => f.open(),
                    KeyCode::Enter => {
                        let _ = f.send.send(std::mem::take(&mut f.pasted));
                        f.message = Some("Testing…".into());
                    }
                    KeyCode::Backspace => {
                        f.pasted.pop();
                    }
                    KeyCode::Char(c) if !ctrl => f.pasted.push(c),
                    _ => {}
                }
                Overlay::SignIn(f)
            }
            Overlay::Picker(Picker { window: Some(mut w), hint, kind, title, items, filter, sel, armed, loading }) => {
                let mut p = Picker { window: None, hint, kind, title, items, filter, sel, armed, loading };
                match k.code {
                    KeyCode::Esc => return self.overlay = Overlay::Picker(p),
                    KeyCode::Enter => {
                        p.hint = match self.set_window(&w.model, &w.typed) {
                            Ok(()) => format!("✓ {}: {}", w.model, self.window_words(&w.provider, &w.model)),
                            Err(e) => format!("✗ {e}"),
                        };
                        return self.overlay = Overlay::Picker(p);
                    }
                    KeyCode::Backspace => {
                        w.typed.pop();
                    }
                    KeyCode::Char('u') if ctrl => w.typed.clear(),
                    KeyCode::Char(c) if !ctrl => w.typed.push(c),
                    _ => {}
                }
                p.window = Some(w);
                Overlay::Picker(p)
            }
            Overlay::Picker(mut p) => {
                let n = p.visible().len();
                match k.code {
                    KeyCode::Char('k') if ctrl && p.kind == PickKind::Model => {
                        p.window = p.selected().map(|it| WindowField {
                            provider: it.group.split('\u{0}').next().unwrap_or_default().into(),
                            model: it.key.clone(),
                            typed: nyxar_core::for_model(&self.cfg.context_windows, &it.key).map(|n| n.to_string()).unwrap_or_default(),
                        });
                        Overlay::Picker(p)
                    }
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
                        let i = EFFORTS.iter().position(|l| *l == self.status.effort).unwrap_or(2);
                        let j = if k.code == KeyCode::Left { i.saturating_sub(1) } else { (i + 1).min(4) };
                        self.set_effort(EFFORTS[j]);
                        Overlay::Picker(p)
                    }
                    // One may pick several, so the list stays open.
                    KeyCode::Enter if p.kind == PickKind::Team => {
                        if let Some(it) = p.selected() {
                            let id = team_id(it);
                            let mut team = self.cfg.team.clone();
                            if team.contains(&id) {
                                team.retain(|t| *t != id);
                            } else {
                                team.push(id);
                            }
                            if let Err(e) = self.apply_setting(settings::Id::Team, &team.join(", ")) {
                                p.hint = e.to_string();
                            }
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
                            self.success("Forked; you are in the copy.");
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
                            if signin::known_account(&it.key).is_some() {
                                self.sign_out(&it.key);
                                self.overlay = Overlay::Picker(p);
                                return;
                            }
                            match Secrets::delete(&it.key) {
                                Ok(()) => p.hint = format!("Key for {} removed", it.label),
                                Err(e) => p.hint = e.to_string(),
                            }
                            self.renew_keys();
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
            PickKind::Model => self.apply_model(&it.group, &it.key, true),
            PickKind::Team => {}
            PickKind::Resume => self.resume(&it.key).await,
            PickKind::History => self.input.set(&it.key),
            PickKind::Voice => {
                if let Some(l) = voice::find(&it.key) {
                    self.choose_voice_language(l);
                }
            }
            PickKind::Shortcut => {
                if let Some(i) = SHORTCUTS.iter().position(|(n, _)| *n == it.key) {
                    self.rebind(i, None);
                }
            }
            PickKind::Provider => {
                if self.cfg.provider_entry(&it.key).is_some_and(|e| signin::offered(&it.key, e)) {
                    return self.start_sign_in(&it.key, false, false).await;
                }
                self.start_login(&it.key);
            }
            PickKind::Rewind => {
                let idx: usize = it.key.parse().unwrap_or(0);
                let (tx, _rx) = mpsc::unbounded_channel();
                let res = match self.agent.try_lock() {
                    Ok(mut a) => {
                        let sent = a.sent(idx).cloned();
                        let done = a.rewind(idx, &tx).map(|_| (sent.unwrap_or_default(), a.messages.clone()));
                        self.status.context = a.used();
                        done
                    }
                    Err(_) => Err(anyhow!("wait until the current turn ends")),
                };
                match res {
                    Ok((sent, messages)) => {
                        if let Some(id) = &self.session_id {
                            let _ = self.store.replace_messages(id, &messages);
                        }
                        self.rebuild_entries(&messages);
                        let mut prompt = attach::restore(&sent, &mut self.input.chips);
                        if !prompt.contains(attach::is_chip) {
                            prompt = fold_long(&mut self.input, prompt, self.cfg.paste_lines);
                        }
                        self.input.set(&prompt);
                        self.success("Rewound: files and conversation are back to before that prompt.");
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
        items.sort_by_key(|i| (i.key != signin::PROVIDER, i.key != signin::CHATGPT, i.key != "anthropic", i.label.clone()));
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
            "enter connect · ctrl+t test · ctrl+x remove key · esc close",
        ));
    }

    /// Opens the browser to sign in and waits for it. With `other` the user has
    /// asked for another account than the known one; with `sure` the browser
    /// opens even if there is an account already.
    async fn start_sign_in(&mut self, id: &str, other: bool, sure: bool) {
        self.stop_sign_in();
        let Some(entry) = self.cfg.provider_entry(id).cloned() else { return };
        let here = !signin::is_remote();
        let attempt = match signin::SignIn::start(id, here, other).await {
            Ok(a) => a,
            Err(e) => return self.error(format!("{e:#}")),
        };
        let (send, pasted) = mpsc::unbounded_channel();
        let (id, label) = (id.to_string(), entry.label.clone());
        let known = signin::known_account(&id).is_some();
        let mut form = SignInBox { id: id.clone(), label, known, other, over: false, link: attempt.link.clone(), here, pasted: String::new(), message: None, send };
        if !sure && signin::key(&id, &entry).is_some() {
            let text = if known {
                tr("Already connected. Press enter to sign in again.", "Уже подключено. Нажми enter, чтобы войти ещё раз.")
            } else {
                tr("Already connected. Press enter to sign in to another account.", "Уже подключено. Нажми enter, чтобы войти в другой аккаунт.")
            };
            form.message = Some(text.into());
        } else if here {
            form.open();
        }
        self.overlay = Overlay::SignIn(form);
        let tx = self.ui_tx.clone();
        let task = tokio::spawn(async move {
            let problems = tx.clone();
            let end = async {
                let key = attempt.key(pasted, move |e| drop(problems.send(UiMsg::SignInProblem(e, false)))).await?;
                signin::connect(&id, &entry, &key).await
            };
            let _ = tx.send(match end.await {
                Ok(model) => UiMsg::SignedIn { provider: id, model },
                Err(e) => UiMsg::SignInProblem(format!("{e:#}"), true),
            });
        });
        self.signing_in = Some(task.abort_handle());
    }

    fn stop_sign_in(&mut self) {
        if let Some(task) = self.signing_in.take() {
            task.abort();
        }
    }

    fn signed_in(&mut self, id: &str, model: &str) {
        self.signing_in = None;
        let waited = matches!(self.overlay, Overlay::SignIn(_));
        let label = self.cfg.provider_entry(id).map_or(id, |e| &e.label).to_string();
        self.success(format!("{label} connected."));
        let plan = id == signin::CHATGPT;
        if plan && self.status.provider == id {
            self.say_plan();
        }
        let mut cfg = self.cfg.clone();
        if signin::adopt(&mut cfg, id, model) {
            self.apply_model(&cfg.provider, &cfg.model, true);
        }
        self.renew_keys();
        if waited {
            self.open_models(PickKind::Model);
            if let Overlay::Picker(p) = &mut self.overlay {
                if plan {
                    // Only what the plan pays for, until the user looks further.
                    (p.filter, p.sel) = (label, 0);
                } else {
                    p.hint = "type free for models that cost nothing · enter apply · esc close".into();
                }
            }
        }
    }

    fn say_plan(&mut self) {
        self.notice(format!("{} {USAGE_PAGE}", tr("You're using your ChatGPT plan. Usage and limits:", "Запросы идут по подписке ChatGPT. Расход и лимиты:")));
    }

    /// Ends the sign-in with an account, here and at OpenAI.
    fn sign_out(&mut self, id: &str) {
        if self.is_running() || self.side_is_busy() {
            return self.warn("Wait until the current turn ends.");
        }
        let (id, tx) = (id.to_string(), self.ui_tx.clone());
        tokio::spawn(async move {
            let end = nyxar_providers::chatgpt::sign_out(&id).await;
            let _ = tx.send(UiMsg::SignedOut(end.map_err(|e| e.to_string())));
        });
    }

    fn signed_out(&mut self, end: Result<bool, String>) {
        let sure = match end {
            Ok(sure) => sure,
            Err(e) => return self.error(e),
        };
        self.renew_keys();
        self.success(tr("Signed out of ChatGPT.", "Выход из ChatGPT выполнен."));
        if !sure {
            self.warn(tr("OpenAI did not confirm it. You can disconnect nyxar in the settings of ChatGPT.", "OpenAI не подтвердил выход. Отключить nyxar можно в настройках ChatGPT."));
        }
        if let Overlay::Picker(p) = &mut self.overlay
            && p.kind == PickKind::Provider
        {
            for item in &mut p.items {
                if let Some(entry) = self.cfg.provider_entry(&item.key) {
                    item.detail = key_status(&item.key, entry);
                }
            }
        }
    }

    /// Takes up the saved keys. The next turn goes out with them, and with none
    /// after signing out.
    fn renew_keys(&mut self) {
        self.provider = make_provider(&self.cfg, &self.status.provider).unwrap_or_else(|e| Arc::new(NoProvider(e.to_string())));
        self.fallback = make_fallback(&self.cfg);
    }

    /// Shows the form for a key, and the page that hands it out in the browser.
    fn start_login(&mut self, provider: &str) {
        let mut form = self.login_form(provider);
        if form.page.is_some() {
            if self.has_key(provider) {
                form.message = Some(tr("Already connected. ctrl+o opens the page with your keys if you need another one.", "Уже подключено. Если нужен другой ключ, ctrl+o откроет страницу с ключами.").into());
            } else if !signin::is_remote() {
                form.open_page();
            }
        }
        self.overlay = Overlay::Login(form);
    }

    fn has_key(&self, provider: &str) -> bool {
        self.cfg.provider_entry(provider).is_some_and(|e| signin::key(provider, e).is_some())
    }

    /// Checks a key that the user copied or pasted, to connect if it works.
    /// Returns whether `text` is one.
    fn take_key(&mut self, text: &str) -> bool {
        let key = text.trim();
        // The form checks the key once it is back.
        if let Some((f, _)) = &mut self.login_aside
            && f.page.is_some()
            && signin::is_key(&f.provider, key)
        {
            f.fields[0].value = key.into();
            f.checking = true;
            self.notice(tr("Got the key. nyxar checks it once you answer the question.", "Ключ получен. nyxar проверит его, когда ты ответишь на вопрос."));
            return true;
        }
        let Overlay::Login(f) = &mut self.overlay else { return false };
        if f.page.is_none() || !signin::is_key(&f.provider, key) {
            return false;
        }
        // The key that was just copied gets pasted too.
        if f.checking && f.fields[0].value == key {
            return true;
        }
        f.fields[0].value = key.into();
        f.message = Some(tr("Got the key, checking it…", "Ключ получен, проверяю…").into());
        f.checking = true;
        let (provider, key, tx) = (f.provider.clone(), key.to_string(), self.ui_tx.clone());
        let check = try_key(self.cfg.clone(), provider.clone(), key.clone());
        // Tests say themselves how it went.
        if !cfg!(test) {
            tokio::spawn(async move {
                let result = check.await.map(|_| ());
                let _ = tx.send(UiMsg::KeyChecked { provider, key, result });
            });
        }
        true
    }

    fn key_checked(&mut self, provider: &str, key: &str, result: Result<(), String>) {
        // The window may be closed by now, or hold something else.
        let Overlay::Login(f) = &mut self.overlay else { return };
        if !f.checking || f.provider != provider || f.fields[0].value != key {
            return;
        }
        f.checking = false;
        // A limit or an empty balance is no fault of the key.
        let limit = match result {
            Ok(()) => None,
            Err(e) if e.starts_with('⚠') => Some(e),
            Err(e) => {
                f.message = Some(e);
                return;
            }
        };
        let Overlay::Login(f) = std::mem::replace(&mut self.overlay, Overlay::None) else { return };
        if !self.finish_login(f) {
            return;
        }
        self.taken = Some(key.into());
        if let Some(e) = limit {
            let why = e.split_once("Test failed: ").map_or(e.as_str(), |(_, why)| why);
            self.warn(format!("{}: {why}", tr("The key is saved, but the provider does not answer with it yet", "Ключ сохранён, но провайдер по нему пока не отвечает")));
        }
    }

    /// Saves what is in the form, or shows it again with the reason why not.
    fn finish_login(&mut self, mut f: LoginForm) -> bool {
        match self.save_login(&f) {
            Ok(msg) => {
                self.success(msg);
                true
            }
            Err(e) => {
                f.message = Some(format!("✗ {e}"));
                self.overlay = Overlay::Login(f);
                false
            }
        }
    }

    /// Shows the form for a key again once the question of the agent that took
    /// its place is answered. A key copied meanwhile counts too.
    fn login_again(&mut self) -> bool {
        if !matches!(self.overlay, Overlay::None) {
            return false;
        }
        let Some((mut form, seen)) = self.login_aside.take() else { return false };
        let unchecked = std::mem::take(&mut form.checking).then(|| form.fields[0].value.clone());
        self.overlay = Overlay::Login(form);
        self.clip_seen = seen;
        if let Some(key) = unchecked {
            self.take_key(&key);
        }
        true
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
                page: None,
                watching: false,
                checking: false,
            };
        }
        let entry = self.cfg.provider_entry(provider);
        let label = entry.map(|e| e.label.clone()).unwrap_or_else(|| provider.into());
        let page = entry.and_then(|e| signin::key_page(provider, e));
        let hint = match provider {
            "ollama" | "lmstudio" => Some("Local servers need no key. Press enter to use it."),
            // The window says what to do on the page.
            _ if page.is_some() => None,
            _ => Some("Paste the key and press enter."),
        };
        LoginForm {
            provider: provider.into(),
            title: label,
            fields: vec![Field { label: "API key".into(), value: String::new(), masked: true }],
            focus: 0,
            message: hint.map(Into::into),
            custom: false,
            page,
            watching: false,
            checking: false,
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
            let entry = ProviderEntry {
                kind: ProviderKind::OpenAi,
                label: f.fields[0].value.trim().to_string(),
                base_url: url,
                api_key_env: None,
                key_optional: true,
                models: if model.is_empty() { vec![] } else { vec![model.clone()] },
            };
            let key = f.fields[2].value.trim();
            if !key.is_empty() {
                Secrets::set(&name, key)?;
            }
            let add = |c: &mut Config| {
                c.providers.insert(name.clone(), entry.clone());
                if !model.is_empty() {
                    c.provider = name.clone();
                    c.model = model.clone();
                }
            };
            add(&mut self.cfg);
            self.save_setting(add);
            name
        } else {
            let key = f.fields[0].value.trim();
            let optional = self.cfg.provider_entry(&f.provider).is_some_and(|e| e.key_optional);
            if key.is_empty() && !optional && f.provider != "anthropic" && !self.has_key(&f.provider) {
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
            // For a new key alone nobody has to wait until the turn ends.
            if self.running.is_none() || id != self.status.provider || model != self.status.model {
                self.apply_model(&id, &model, id != self.status.provider);
            }
            if id != "anthropic" && model == self.cfg.model && !f.custom {
                self.notice("Pick a model for this provider with /model.");
            }
        }
        self.renew_keys();
        Ok(format!("{} connected.", self.cfg.provider_entry(&id).map(|e| e.label.clone()).unwrap_or(id)))
    }

    fn test_login(&self, f: &LoginForm) {
        let tx = self.ui_tx.clone();
        let typed = f.fields.iter().find(|x| x.masked).map(|x| x.value.trim().to_string()).unwrap_or_default();
        let test = try_key(self.cfg.clone(), f.provider.clone(), typed);
        tokio::spawn(async move {
            let (Ok(msg) | Err(msg)) = test.await;
            let _ = tx.send(UiMsg::LoginTest(msg));
        });
    }

    // ----- settings ------------------------------------------------------

    async fn on_settings_key(&mut self, mut m: SettingsMenu, k: KeyEvent) {
        let ids = settings::all();
        let id = ids[m.sel.min(ids.len() - 1)];
        m.error = None;
        if let Some(text) = &mut m.edit {
            match k.code {
                KeyCode::Esc => m.edit = None,
                KeyCode::Enter => match self.apply_setting(id, text) {
                    Ok(()) => m.edit = None,
                    Err(e) => m.error = Some(e.to_string()),
                },
                KeyCode::Backspace => {
                    text.pop();
                }
                KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
                KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => text.push(c),
                _ => {}
            }
            self.overlay = Overlay::Settings(m);
            return;
        }
        match k.code {
            KeyCode::Esc | KeyCode::Char('q' | 'й') => return,
            KeyCode::Up | KeyCode::BackTab => m.sel = (m.sel + ids.len() - 1) % ids.len(),
            KeyCode::Down | KeyCode::Tab => m.sel = (m.sel + 1) % ids.len(),
            KeyCode::Left | KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ') => match id.kind() {
                Kind::Choice(_) => {
                    let by = if k.code == KeyCode::Left { -1 } else { 1 };
                    if let Some(v) = id.step(&self.cfg, by)
                        && let Err(e) = self.apply_setting(id, v)
                    {
                        m.error = Some(e.to_string());
                    }
                }
                Kind::Text => m.edit = Some(id.get(&self.cfg)),
                Kind::Open if id == settings::Id::Model => return self.open_models(PickKind::Model),
                Kind::Open if id == settings::Id::VoiceLanguage => return self.open_voice_languages(),
                Kind::Open if id == settings::Id::VoiceKey => return self.rebind(VOICE, Some(m.sel)),
                Kind::Open if id == settings::Id::Shortcuts => return self.open_shortcuts(0),
                Kind::Open if id == settings::Id::Team => return self.open_models(PickKind::Team),
                Kind::Open if id == settings::Id::File => {
                    if let Err(e) = self.open_config() {
                        m.error = Some(e.to_string());
                    }
                }
                Kind::Open => return self.open_login(),
            },
            _ => {}
        }
        self.overlay = Overlay::Settings(m);
    }

    /// Changes a setting now and in the config file.
    pub(crate) fn apply_setting(&mut self, id: settings::Id, value: &str) -> Result<()> {
        self.change_setting(id, value)?;
        // The model of this session need not be the saved one.
        let model = self.cfg.model.clone();
        self.save_setting(|c| {
            let saved = std::mem::replace(&mut c.model, model.clone());
            let _ = id.set(c, value);
            c.model = saved;
        });
        Ok(())
    }

    fn change_setting(&mut self, id: settings::Id, value: &str) -> Result<()> {
        id.set(&mut self.cfg, value)?;
        match id {
            settings::Id::Language => {
                i18n::set_language(&self.cfg.language);
                self.commands = commands::all(&self.cwd);
            }
            settings::Id::Theme | settings::Id::Palette => self.theme = Theme::of(&self.cfg),
            settings::Id::Mode => self.set_mode(PermissionMode::parse(&self.cfg.permission_mode)),
            settings::Id::Effort => self.set_effort(value),
            settings::Id::Answer | settings::Id::Window => nyxar_core::set_limits(&self.cfg.context_windows, &self.cfg.max_tokens),
            settings::Id::PriceIn | settings::Id::PriceCached | settings::Id::PriceOut => self.reprice(),
            settings::Id::Fallback => self.fallback = make_fallback(&self.cfg),
            // A running turn keeps its own copy; the next one gets the new values.
            _ => {}
        }
        Ok(())
    }

    // ----- context -------------------------------------------------------

    /// Sets the context size of any model, now and in the config file.
    fn set_window(&mut self, model: &str, value: &str) -> Result<()> {
        settings::set_window(&mut self.cfg, model, value)?;
        nyxar_core::set_limits(&self.cfg.context_windows, &self.cfg.max_tokens);
        // Also when it is the same number once more.
        nyxar_core::forget_real_windows();
        self.save_setting(|c| {
            let _ = settings::set_window(c, model, value);
        });
        Ok(())
    }

    /// The context size of a model and where it comes from.
    fn window_words(&self, provider: &str, model: &str) -> String {
        let (n, from) = nyxar_core::window_and_source(provider, model);
        let from = match from {
            WindowFrom::Config => tr("set by you", "задан вами"),
            WindowFrom::Server => tr("the server gives no more", "больше сервер не даёт"),
            WindowFrom::Model => tr("automatic", "автоматически"),
            WindowFrom::Guess => tr("a guess: the provider does not say", "наугад: провайдер не сообщает"),
        };
        format!("{} {} · {from}", crate::text::window(n), tr("tokens", "токенов"))
    }

    /// `/context`, `/context 200k`, `/context qwen3 32k`, `/context auto`.
    fn context(&mut self, args: &str) {
        if args.is_empty() {
            let (provider, model) = (self.status.provider.clone(), self.status.model.clone());
            let full = nyxar_core::full_at(nyxar_core::context_window(&provider, &model));
            self.notice(format!("{} {model}: {}", tr("Context of", "Контекст"), self.window_words(&provider, &model)));
            self.notice(format!(
                "{} {} · {} {}",
                tr("Taken:", "Занято:"),
                crate::text::tokens(self.status.context),
                tr("nyxar compacts the conversation at", "nyxar сожмёт разговор на"),
                crate::text::window(full),
            ));
            if !self.cfg.context_windows.is_empty() {
                let own: Vec<String> = self.cfg.context_windows.iter().map(|(m, n)| format!("{m} {}", crate::text::window(*n))).collect();
                self.notice(format!("{} {}", tr("Set by you:", "Задано вами:"), own.join(", ")));
            }
            return self.notice(tr(
                "Change it: /context 200k · for another model: /context name 32k · back: /context auto",
                "Изменить: /context 200k · для другой модели: /context имя 32k · вернуть: /context auto",
            ));
        }
        // The size comes last and may have a space in it: 200 000.
        let words: Vec<&str> = args.split_whitespace().collect();
        let split = (0..words.len()).find(|i| settings::is_window(&words[*i..].concat()));
        let (name, value) = match split {
            Some(i) => (words[..i].join(" "), words[i..].concat()),
            None => (String::new(), args.to_string()),
        };
        let here = self.status.provider.clone();
        let (provider, model) = match name.is_empty() {
            true => (here, self.status.model.clone()),
            // A name that is set already is meant as it stands.
            false if self.cfg.context_windows.contains_key(&name) => (here, name),
            false => self.meant_model(&name).unwrap_or((here, name)),
        };
        match self.set_window(&model, &value) {
            Ok(()) => self.success(format!("{} {model}: {}", tr("Context of", "Контекст"), self.window_words(&provider, &model))),
            Err(e) => self.error(e.to_string()),
        }
    }

    // ----- models --------------------------------------------------------

    /// Lists the models of every connected provider, to switch to one or to
    /// put a team together.
    fn open_models(&mut self, kind: PickKind) {
        let (title, hint) = match kind {
            PickKind::Team => (t("Who works along"), "↑↓ select · enter add or remove · type to search · esc close"),
            _ => (t("Select model"), "↑↓ select · ←→ effort · ctrl+k context · enter apply · esc close"),
        };
        let mut picker = Picker::new(kind, title, Vec::new(), hint);
        let providers: Vec<(String, ProviderEntry)> = self
            .cfg
            .providers
            .iter()
            .filter(|(id, e)| e.key_optional || signin::key(id, e).is_some() || e.kind == ProviderKind::Anthropic)
            .map(|(id, e)| (id.clone(), e.clone()))
            .collect();
        for (id, entry) in providers {
            if entry.kind == ProviderKind::Anthropic {
                picker.items.extend(anthropic_models(&id).into_iter().map(|m| self.model_item(&m, &entry)));
            }
            if kind == PickKind::Team {
                // Those already in the team show up even if the provider does not list them.
                for m in self.cfg.team.iter().filter_map(|t| t.strip_prefix(&id)?.strip_prefix('/')) {
                    if !picker.items.iter().any(|i| i.key == m && team_id(i).starts_with(&format!("{id}/"))) {
                        let info = ModelInfo { id: m.into(), provider: id.clone(), note: String::new(), context: String::new(), tier: String::new() };
                        picker.items.push(self.model_item(&info, &entry));
                    }
                }
            }
            if entry.kind == ProviderKind::Anthropic {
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

    /// Switches to a model. One that the user picked is also the one to start
    /// with next time: its prices and limits belong to it.
    fn apply_model(&mut self, group: &str, model: &str, remember: bool) {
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
                a.provider = provider.clone();
                a.provider_id = provider_id.clone();
                a.model = model.to_string();
                true
            }
            Err(_) => false,
        };
        if !switched {
            self.warn("Wait until the current turn ends to switch models.");
            return;
        }
        self.provider = provider;
        let before = std::mem::replace(&mut self.status.provider, provider_id.clone());
        self.status.model = model.to_string();
        self.cfg.provider = provider_id.clone();
        self.cfg.model = model.to_string();
        if let Some(id) = &self.session_id {
            let _ = self.store.set_model(id, &provider_id, model);
        }
        if remember {
            let effort = self.cfg.effort.clone();
            self.save_setting(|c| {
                c.provider = provider_id.clone();
                c.model = model.to_string();
                c.effort = effort.clone();
            });
        }
        self.notice(format!("Model: {model}"));
        if provider_id == signin::CHATGPT && before != provider_id {
            self.say_plan();
        }
    }

    /// The model that `/model name` means, with its provider: one that is known
    /// by this name or by its first letters, or what looks like a full name.
    fn meant_model(&self, typed: &str) -> Option<(String, String)> {
        if typed.is_empty() {
            return None;
        }
        let here = &self.status.provider;
        let mut known: Vec<(String, String)> = Vec::new();
        for (id, e) in &self.cfg.providers {
            known.extend(e.models.iter().map(|m| (id.clone(), m.clone())));
            if e.kind == ProviderKind::Anthropic && (id == here || Secrets::get(id, Some(e)).is_some()) {
                known.extend(anthropic_models(id).into_iter().map(|m| (id.clone(), m.id)));
            }
        }
        known.sort_by_key(|(p, _)| p != here);
        let low = typed.to_lowercase();
        if let Some(k) = known.iter().find(|(_, m)| m.to_lowercase() == low) {
            return Some(k.clone());
        }
        if typed.contains(|c: char| c.is_ascii_digit() || matches!(c, '/' | ':')) {
            return Some((here.clone(), typed.to_string()));
        }
        let starts = |m: &str| m.to_lowercase().starts_with(&low) || m.rsplit('/').next().unwrap_or(m).to_lowercase().starts_with(&low);
        known.into_iter().find(|(_, m)| starts(m))
    }

    /// Sets the effort, also for the next start.
    fn choose_effort(&mut self, level: &str) {
        if let Err(e) = self.apply_setting(settings::Id::Effort, level) {
            return self.error(e.to_string());
        }
        self.notice(format!("Effort: {level}"));
        if level == ULTRACODE {
            self.notice(tr(
                "Thinks as long as it takes and shares big tasks between sub-agents. That uses more tokens.",
                "Думает сколько нужно и делит большие задачи между субагентами. Токенов уходит больше.",
            ));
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
            self.warn("Wait until the current turn ends.");
            return;
        }
        let Ok(Some(meta)) = self.store.get(id) else {
            self.warn("No such session.");
            return;
        };
        let messages = self.store.load_messages(id).unwrap_or_default();
        {
            let mut a = self.agent.lock().await;
            a.messages = messages.clone();
            a.rebuild_checkpoints();
            a.total_cost = meta.cost_usd;
            a.context_tokens = 0;
            self.status.context = a.used();
        }
        // Every chat goes on with the model that is set now. The one the session
        // had only helps out when the current one cannot be used.
        if !meta.model.is_empty() && make_provider(&self.cfg, &self.status.provider).is_err() && make_provider(&self.cfg, &meta.provider).is_ok() {
            self.apply_model(&meta.provider, &meta.model, false);
        }
        self.drop_side();
        self.session_id = Some(id.to_string());
        self.title = meta.title.clone();
        self.status.cost = meta.cost_usd;
        self.status.tokens_in = meta.input_tokens;
        self.status.tokens_out = meta.output_tokens;
        self.ledger = Ledger::load(&self.store, id);
        self.input.chips.images = self.input.chips.images.max(count_images(&messages));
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
                            self.entries.push(Entry::User { text: text.to_string(), full: None });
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
            .map(|h| {
                let label = self.input.chips.expand(h).chars().take(300).collect::<String>().replace('\n', " ");
                PickItem { key: h.clone(), label, detail: String::new(), group: String::new() }
            })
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
                let files = c.files.lock().unwrap().len();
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

    /// Inserts pasted text. A few lines go straight into the editor; anything
    /// larger is kept aside and shown as a label, so the prompt stays readable.
    /// Dropped image files are attached, and pasting the same text again right
    /// after its label puts the text itself into the editor.
    pub async fn paste(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let text = match s.trim_end_matches('\n') {
            "" => s.as_str(),
            t => t,
        };
        self.suggest_sel = 0;
        if let Some(paths) = attach::dropped_images(text) {
            let read = move || paths.iter().map(|p| Image::from_path(p)).collect::<Vec<_>>();
            for image in tokio::task::spawn_blocking(read).await.unwrap_or_default() {
                match image {
                    Ok(i) => self.attach_image(i),
                    Err(e) => self.error(format!("{e:#}")),
                }
            }
            return;
        }
        let before = self.input.chip_before_cursor().and_then(|c| self.input.chips.get(c));
        if before.is_some_and(|chip| matches!(&chip.content, Content::Text(t) if t == text)) {
            self.input.unfold_chip(text);
        } else if is_long(text, self.cfg.paste_lines) {
            if !self.input.text().contains(attach::is_chip) {
                self.input.chips.restart_numbers();
            }
            match self.input.chips.add_text(text.to_string()) {
                Some(c) => self.input.insert_chip(c),
                None => self.input.insert_str(text),
            }
        } else {
            self.input.insert_str(text);
        }
    }

    fn attach_image(&mut self, image: Image) {
        self.clip_image = false;
        if let Some(c) = self.input.chips.add_image(image) {
            self.input.insert_chip(c);
        }
    }

    /// Attaches what the clipboard holds. Terminals do not pass pictures on,
    /// so nyxar reads them itself.
    async fn paste_clipboard(&mut self, prefer_image: bool) {
        match tokio::task::spawn_blocking(move || clip::read(prefer_image)).await {
            Ok(Ok(Clip::Image(image))) => self.attach_image(image),
            Ok(Ok(Clip::Files(images, others))) => {
                images.into_iter().for_each(|i| self.attach_image(i));
                for path in others {
                    let path = path.strip_prefix(&self.cwd).unwrap_or(&path).display().to_string();
                    self.input.insert_str(&format!("{} ", attach::mention(&path)));
                }
            }
            Ok(Ok(Clip::Text(t))) => self.paste(&t).await,
            Ok(Ok(Clip::Empty)) => self.warn(tr("The clipboard is empty.", "Буфер обмена пуст.")),
            Ok(Err(e)) => self.error(format!("{e:#}")),
            Err(e) => self.error(e.to_string()),
        }
    }

    fn take_screenshot(&mut self) {
        self.notice(if cfg!(windows) {
            tr(
                "Select a part of the screen. For another window: win+shift+s there, then ctrl+v here.",
                "Выделите область экрана. Для другого окна: win+shift+s в нём, затем ctrl+v здесь.",
            )
        } else {
            tr("Select a part of the screen.", "Выделите область экрана.")
        });
        let tx = self.ui_tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(UiMsg::Screenshot(clip::screenshot().await.map_err(|e| format!("{e:#}"))));
        });
    }

    /// Installs the latest version, or restarts into one already installed.
    fn start_update(&mut self) {
        match &self.update {
            Update::Loading(..) => return self.notice(tr("Already downloading.", "Уже скачивается.")),
            Update::Installed(_) if self.is_busy() => {
                return self.warn(tr("Wait until the work ends, then enter /update again.", "Дождитесь конца работы и введите /update ещё раз."));
            }
            Update::Installed(_) => {
                self.restart = true;
                return;
            }
            _ => self.update = Update::Loading(String::new(), 0),
        }
        let tx = self.ui_tx.clone();
        tokio::spawn(async move {
            let send = |state| {
                let _ = tx.send(UiMsg::Update(state));
            };
            let version = match update::check().await {
                Ok(Some(v)) => v,
                Ok(None) => return send(Ok(Update::None)),
                Err(e) => return send(Err(format!("{e:#}"))),
            };
            send(Ok(Update::Loading(version.clone(), 0)));
            let shown = AtomicU8::new(0);
            let progress = |percent| {
                if shown.swap(percent, Ordering::Relaxed) != percent {
                    send(Ok(Update::Loading(version.clone(), percent)));
                }
            };
            let done = update::install(&version, progress).await;
            send(done.map(|()| Update::Installed(version.clone())).map_err(|e| format!("{e:#}")));
        });
    }

    fn on_update(&mut self, state: Result<Update, String>) {
        match state {
            Err(e) => {
                self.update = match std::mem::replace(&mut self.update, Update::None) {
                    Update::Loading(v, _) if !v.is_empty() => Update::Available(v),
                    _ => Update::None,
                };
                self.tell(Entry::Error(format!("{}: {e}", tr("Update failed", "Не удалось обновить"))));
            }
            Ok(Update::None) => {
                self.update = Update::None;
                self.tell(Entry::Success(format!("{} ({}).", tr("This is the latest version", "Это последняя версия"), update::CURRENT)));
            }
            // Found in the background, while the user may have been faster.
            Ok(Update::Available(_)) if !matches!(self.update, Update::None | Update::Available(_)) => {}
            Ok(Update::Installed(v)) => {
                // Nothing the user is in the middle of may get lost.
                if !self.is_busy() && self.input.is_empty() && !self.side.open && matches!(self.overlay, Overlay::None) {
                    self.restart = true;
                } else {
                    self.tell(Entry::Success(format!("nyxar {v}: {}", tr("installed. Enter /update again to restart into it.", "установлено. Введите /update ещё раз, чтобы перезапуститься."))));
                }
                self.update = Update::Installed(v);
            }
            Ok(state) => self.update = state,
        }
    }

    /// Whether a turn, a prompt in the queue or a shell command is under way.
    fn is_busy(&self) -> bool {
        self.is_running() || self.side_is_busy() || !self.queue.is_empty() || self.shell_is_busy()
    }

    /// The arguments that bring up this session as it is.
    pub fn restart_args(&self) -> Vec<String> {
        let s = &self.status;
        let mut args = vec![format!("--permission-mode={}", s.mode.as_str())];
        for (name, value) in [("provider", &s.provider), ("model", &s.model), ("effort", &s.effort)] {
            if !value.is_empty() {
                args.push(format!("--{name}={value}"));
            }
        }
        args.extend(self.cfg.budget_usd.map(|b| format!("--budget={b}")));
        args.extend(self.session_id.iter().map(|id| format!("--resume={id}")));
        args
    }

    /// Says what happened, on the first start after an update.
    pub fn greet_after_update(&mut self) {
        if let Some(from) = update::updated_from() {
            self.success(format!("nyxar {from} → {} · {}", update::CURRENT, update::notes_url(update::CURRENT)));
        }
    }

    /// Copies the last answer, or the last code block of it.
    fn copy_selection(&mut self) {
        let text = self.sel.text(&self.cache);
        if text.is_empty() {
            return;
        }
        match clip::copy(&text) {
            Ok(()) => self.sel.note_copied(),
            Err(e) => self.error(e.to_string()),
        }
    }

    fn copy_answer(&mut self, what: &str) {
        let answer = self.entries.iter().rev().find_map(|e| match e {
            Entry::Assistant(text) => Some(text.trim()),
            _ => None,
        });
        let text = match (answer, what) {
            (Some(a), "code") => last_code_block(a),
            (a, _) => a.map(String::from),
        };
        let Some(text) = text else { return self.warn(tr("Nothing to copy yet.", "Копировать пока нечего.")) };
        match clip::copy(&text) {
            Ok(()) => self.success(tr("Copied.", "Скопировано.")),
            Err(e) => self.error(e.to_string()),
        }
    }

    pub async fn submit(&mut self) {
        let raw = self.input.submit();
        self.suggest_sel = 0;
        self.scroll = 0;
        let text = self.input.chips.expand(&raw);
        if text.trim().is_empty() {
            return;
        }
        if self.side.here {
            return self.submit_aside(raw).await;
        }
        let kept = self.input.chips.history_text(&raw);
        if !kept.is_empty() && kept.len() <= HISTORY_CHARS {
            let _ = self.store.push_input(&self.cwd.display().to_string(), &kept);
        }
        // Only typed text can be a command: a paste may well start with / or !.
        let typed = raw.trim();
        if let Some(cmd) = typed.strip_prefix('/') {
            let (name, args) = cmd.split_once(char::is_whitespace).unwrap_or((cmd, ""));
            // Something like /usr/bin is a path.
            if !name.is_empty() && !name.contains(['/', '\\']) {
                let name = commands::resolve(&self.commands, name).to_string();
                self.typed_command(&name, args.trim()).await;
                return;
            }
        }
        if let Some(cmd) = typed.strip_prefix('!') {
            let cmd = self.input.chips.expand(cmd);
            self.typed_shell(cmd.trim());
            return;
        }
        self.close_card();
        self.turn_or_queue(raw);
    }

    fn turn_or_queue(&mut self, prompt: String) {
        if self.is_running() {
            self.queue.push_back(prompt);
        } else {
            self.start_turn(prompt);
        }
    }

    pub fn run_shell(&mut self, command: String) {
        self.pet.calm();
        self.entries.push(Entry::Shell { command: command.clone(), output: None });
        let tx = self.ui_tx.clone();
        let cwd = self.cwd.clone();
        tokio::spawn(async move {
            let out = nyxar_core::tools::bash(&json!({"command": &command}), &cwd).await;
            let (output, ok) = match out {
                Ok(o) => (o.content, !o.is_error),
                Err(e) => (e.to_string(), false),
            };
            let _ = tx.send(UiMsg::ShellDone { command, output, ok });
        });
    }

    /// Starts a turn with a prompt, which may hold attachments. With `/team`
    /// in front other models work along.
    pub fn start_turn(&mut self, raw: String) {
        self.pet.calm();
        if let Some(id) = &self.session_id {
            let _ = self.store.set_model(id, &self.status.provider, &self.status.model);
        }
        let mut mates = Vec::new();
        if commands::team_task(&raw).is_some() {
            let (team, problems) = make_team(&self.cfg);
            problems.into_iter().for_each(|p| self.warn(p));
            mates = team;
        }
        let chips = &self.input.chips;
        let (mut message, problems) = attach::message(&self.cwd, &raw, chips);
        let text = chips.labels(&raw);
        let full = chips.expand(&raw);
        if let Some(blocks) = message["content"].as_array_mut() {
            self.sent_images = blocks.iter().any(|b| b["type"] == "image");
            blocks.extend(self.shell_context.drain(..).map(|s| json!({"type": "text", "text": s})));
        }
        if self.first_prompt.is_none() && self.title.is_empty() {
            self.first_prompt = Some(full.clone());
        }
        self.entries.push(Entry::User { full: (full != text).then_some(full), text });
        for p in problems {
            self.error(p);
        }
        self.spawn_turn(move |agent, tx| {
            Box::pin(async move {
                agent.run_with_team(message, mates, tx).await;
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
        let effort = self.status.effort.clone();
        let allow = self.cfg.allow_commands.clone();
        let folders = self.cfg.allow_folders.clone();
        let budget = self.cfg.budget_usd;
        let hooks = self.cfg.hooks.clone();
        let temperature = self.cfg.temperature;
        let fallback = self.fallback.clone();
        let searcher = find_searcher(&self.cfg);
        let (provider, provider_id) = (self.provider.clone(), self.status.provider.clone());
        self.running = Some(tokio::spawn(async move {
            let mut a = agent.lock().await;
            // Its key may have changed during the turn before.
            if a.provider_id == provider_id {
                a.provider = provider;
            }
            a.effort = effort;
            a.allow_commands = allow;
            a.allow_folders = folders;
            a.budget_usd = budget;
            a.hooks = hooks;
            a.temperature = temperature;
            a.fallback = fallback;
            a.searcher = Some(searcher);
            a.dismiss_team();
            f(&mut a, atx).await;
        }));
    }

    // ----- messages from tasks -------------------------------------------

    pub fn on_msg(&mut self, msg: UiMsg) {
        match msg {
            UiMsg::Agent(e) => self.on_agent(e),
            UiMsg::Side(round, e) => self.on_side(round, e),
            UiMsg::Voice(round, said) => self.on_said(round, said),
            UiMsg::VoiceFile(state) => self.on_voice_file(state),
            UiMsg::VoiceReady => self.on_voice_ready(),
            UiMsg::Models { provider, result } => {
                let entry = self.cfg.provider_entry(&provider).cloned();
                let current = (self.status.provider.clone(), self.status.model.clone());
                let mut items: Vec<PickItem> = match (&result, &entry) {
                    (Ok(models), Some(entry)) => models.iter().map(|m| self.model_item(m, entry)).collect(),
                    _ => Vec::new(),
                };
                if let Overlay::Picker(p) = &mut self.overlay
                    && matches!(p.kind, PickKind::Model | PickKind::Team)
                {
                    p.loading = p.loading.saturating_sub(1);
                    match (result, entry) {
                        (Ok(_), Some(_)) => {
                            // The ones shown before the list came stay with their provider.
                            let of_it = |i: &PickItem| i.group.split('\u{0}').next() == Some(&provider);
                            let early: Vec<PickItem> = p.items.iter().filter(|i| of_it(i)).cloned().collect();
                            p.items.retain(|i| !of_it(i));
                            items.extend(early.into_iter().filter(|e| !models_hold(&items, e)).collect::<Vec<_>>());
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
            UiMsg::LoginTest(m) if self.login_aside.is_some() => {
                if let Some((f, _)) = &mut self.login_aside {
                    f.message = Some(m);
                }
            }
            UiMsg::LoginTest(m) => match &mut self.overlay {
                Overlay::Login(f) => f.message = Some(m),
                Overlay::Picker(p) if p.kind == PickKind::Provider => p.hint = m,
                _ => self.notice(m),
            },
            UiMsg::KeyChecked { provider, key, result } => self.key_checked(&provider, &key, result),
            UiMsg::SignedIn { provider, model } => self.signed_in(&provider, &model),
            UiMsg::SignInProblem(e, over) => match &mut self.overlay {
                Overlay::SignIn(f) => {
                    f.message = Some(format!("✗ {e}"));
                    f.over = over;
                    if over {
                        // The account may be saved all the same.
                        self.renew_keys();
                    }
                }
                _ => {
                    self.warn(e);
                    if over {
                        self.renew_keys();
                    }
                }
            },
            UiMsg::SignedOut(end) => self.signed_out(end),
            UiMsg::Aside { title, body } => self.tell(Entry::Aside { title, body }),
            UiMsg::ShellDone { command, output, ok } => {
                self.pet.play(if ok { Mood::Done } else { Mood::Fail });
                self.shell_done(&command, ok, &output);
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
            UiMsg::Screenshot(Ok(Some(image))) if self.side_has_keys() => {
                self.swap_side();
                self.attach_image(image);
                self.swap_side();
            }
            UiMsg::Screenshot(Ok(Some(image))) => self.attach_image(image),
            UiMsg::Screenshot(Ok(None)) => self.notice(tr("No screenshot taken.", "Скриншот не сделан.")),
            UiMsg::Screenshot(Err(e)) => self.error(e),
            UiMsg::Update(state) => self.on_update(state),
            UiMsg::Workspace { files, branch } => {
                self.files = files;
                self.branch = branch;
            }
            UiMsg::Doctor(text) => {
                self.overlay = Overlay::Text { title: "Doctor".into(), body: text, scroll: 0 };
            }
        }
    }

    pub fn on_agent(&mut self, e: AgentEvent) {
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
            AgentEvent::Team { id, mates } => {
                // Takes the place of the call that started them.
                let of_call = |e: &Entry| matches!(e, Entry::Tool { id: i, done: None, .. } | Entry::Team { id: i, .. } if *i == id);
                match self.entries.iter().rposition(of_call) {
                    Some(i) => self.entries[i] = Entry::Team { id, mates },
                    None => self.entries.push(Entry::Team { id, mates }),
                }
            }
            AgentEvent::ToolEnd { id, name, ok, summary, diff } => {
                self.thinking = true;
                let found = self.entries.iter_mut().rev().find_map(|e| match e {
                    Entry::Tool { id: eid, done, diff: d, .. } if *eid == id => {
                        *done = Some((ok, summary.clone()));
                        *d = diff.clone();
                        Some(())
                    }
                    Entry::Team { id: eid, .. } if *eid == id => Some(()),
                    _ => None,
                });
                if found.is_none() {
                    self.entries.push(Entry::Tool { id, name, summary: String::new(), done: Some((ok, summary)), diff });
                }
            }
            AgentEvent::Permission(req) => {
                self.bell();
                let prompt = Overlay::Permission(PermissionPrompt { req, sel: 0, note: None, scroll: 0 });
                if let Overlay::Login(form) = std::mem::replace(&mut self.overlay, prompt) {
                    self.login_aside = Some((form, self.clip_seen));
                }
            }
            AgentEvent::Message(m) => self.persist(&m),
            AgentEvent::HistoryReplaced(ms) => {
                if let Some(id) = &self.session_id {
                    let _ = self.store.replace_messages(id, &ms);
                }
            }
            AgentEvent::Usage { model, turn, cost_usd, total_cost_usd, context_tokens } => {
                self.status.cost = total_cost_usd + self.side.cost;
                self.status.context = context_tokens;
                self.count_usage(&model, &turn, cost_usd);
            }
            // The request for the summary was the last and the longest one. What
            // counts from here on is what the summary left.
            AgentEvent::Context(n) => self.status.context = n,
            AgentEvent::Todos(t) => {
                self.todos = t;
                let now = self.todos_text();
                if let Overlay::Text { title, body, .. } = &mut self.overlay
                    && title == TODOS
                {
                    *body = now;
                }
            }
            AgentEvent::Notice(n) => self.notice(n),
            AgentEvent::Warning(w) => {
                self.pet.play(Mood::Limit);
                self.warn(w);
            }
            AgentEvent::Waiting { secs, reason } => {
                self.warn(reason);
                self.waiting = Some(Instant::now() + Duration::from_secs(secs));
            }
            AgentEvent::Error(e) => {
                if is_limit(&e) {
                    self.pet.play(Mood::Limit);
                    self.warn(e);
                } else {
                    self.error(e);
                }
                if self.sent_images {
                    self.notice(tr(
                        "If this model cannot see images: /model to switch, or /rewind to take the image back.",
                        "Если модель не видит картинки: /model сменит модель, /rewind уберёт картинку из разговора.",
                    ));
                }
            }
            AgentEvent::Done => self.turn_done(),
        }
    }

    pub fn count_usage(&mut self, model: &str, turn: &Usage, cost: f64) {
        let used = noted(turn);
        self.status.tokens_in += used.all_input();
        self.status.tokens_out += used.output;
        self.ledger.add(model, turn, cost);
        if let Some(id) = &self.session_id {
            let _ = self.store.add_usage(id, model, used, cost);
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
        if !self.pet.is_sad() {
            self.pet.cheer(self.turn_started.elapsed());
        }
        self.running = None;
        self.thinking = false;
        self.text_open = false;
        self.streaming_tool = None;
        if self.turn_started.elapsed().as_secs() >= 8 {
            self.bell();
        }
        self.sent_images = false;
        let (cwd, tx) = (self.cwd.clone(), self.ui_tx.clone());
        tokio::task::spawn_blocking(move || {
            let branch = nyxar_core::prompt::git_branch(&cwd);
            let _ = tx.send(UiMsg::Workspace { files: list_files(&cwd), branch });
        });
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

    /// Runs a slash command; `raw_args` may hold attachments.
    pub async fn command(&mut self, name: &str, raw_args: &str) {
        let busy = self.is_running();
        let args = &*self.input.chips.expand(raw_args);
        match name {
            "settings" | "config" => self.overlay = Overlay::Settings(SettingsMenu::default()),
            "voice" => match voice::find(args) {
                Some(l) => self.choose_voice_language(l),
                None if args.is_empty() => self.open_voice_languages(),
                None => {
                    self.open_voice_languages();
                    if let Overlay::Picker(p) = &mut self.overlay {
                        (p.filter, p.sel) = (args.to_string(), 0);
                    }
                }
            },
            "keys" => self.open_shortcuts(0),
            "paste" => self.paste_clipboard(true).await,
            "screenshot" => self.take_screenshot(),
            "copy" => self.copy_answer(args),
            "update" => self.start_update(),
            "help" | "?" => self.overlay = Overlay::Text { title: tr("Help", "Справка").into(), body: self.help_text(), scroll: 0 },
            "login" => self.open_login(),
            "logout" => {
                let p = self.status.provider.clone();
                if signin::known_account(&p).is_some() {
                    return self.sign_out(&p);
                }
                match Secrets::delete(&p) {
                    Ok(()) => self.success(format!("Key for {p} removed from the keychain.")),
                    Err(e) => self.error(e.to_string()),
                }
                self.renew_keys();
            }
            "model" | "models" => {
                match self.meant_model(args) {
                    Some((p, m)) => self.apply_model(&p, &m, true),
                    None => {
                        self.open_models(PickKind::Model);
                        if let Overlay::Picker(p) = &mut self.overlay
                            && !args.is_empty()
                        {
                            p.filter = args.to_string();
                            p.sel = 0;
                        }
                    }
                }
            }
            "effort" => {
                let Some(level) = commands::pick(EFFORTS.iter().copied(), args) else {
                    return self.warn(format!("{}: {}", tr("Choose one of", "Выберите одно из"), EFFORTS.join(", ")));
                };
                self.choose_effort(level);
            }
            "ultracode" => {
                self.choose_effort(ULTRACODE);
                if !args.is_empty() {
                    self.turn_or_queue(raw_args.to_string());
                }
            }
            "mode" => {
                let modes = ["ask", "auto", "plan", "bypass", "accept_edits", "yolo"];
                let m = match commands::pick(modes.into_iter(), args) {
                    Some(m) => PermissionMode::parse(m),
                    None if args.is_empty() => self.status.mode.next(),
                    None => return self.warn(format!("{}: {}", tr("Choose one of", "Выберите одно из"), modes[..4].join(", "))),
                };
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
                    return self.warn("Wait until the current turn ends.");
                }
                {
                    let mut a = self.agent.lock().await;
                    a.messages.clear();
                    a.checkpoints.clear();
                    a.total_cost = 0.0;
                    a.context_tokens = 0;
                    a.todos.clear();
                }
                self.drop_side();
                self.session_id = None;
                self.title.clear();
                self.first_prompt = None;
                self.todos.clear();
                self.status.cost = 0.0;
                self.status.context = 0;
                self.status.tokens_in = 0;
                self.status.tokens_out = 0;
                self.ledger = Ledger::default();
                self.entries = vec![Entry::Banner];
            }
            "fork" => match &self.session_id {
                Some(id) => match self.store.fork_session(id) {
                    Ok(new) => {
                        self.session_id = Some(new);
                        self.success("Forked: you are now in a copy of this session.");
                    }
                    Err(e) => self.error(e.to_string()),
                },
                None => self.warn("Nothing to fork yet."),
            },
            "rewind" | "undo" => self.open_rewind(),
            "compact" => {
                if busy {
                    return self.warn("Wait until the current turn ends.");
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
            "context" => self.context(args),
            "btw" => self.ask_aside(raw_args),
            "compare" => self.compare(args),
            "agents" if args.is_empty() => self.warn("Usage: /agents <task>"),
            // What it means stands in the system prompt.
            "agents" => self.turn_or_queue(format!("/agents {raw_args}")),
            "team" if args.is_empty() => self.open_models(PickKind::Team),
            "team" => {
                let prompt = format!("/team {raw_args}");
                let (mates, problems) = make_team(&self.cfg);
                if mates.is_empty() {
                    problems.into_iter().for_each(|p| self.warn(p));
                    self.notice(tr(
                        "Pick the models that work along, then send the task again.",
                        "Выберите модели, которые будут помогать, и отправьте задачу ещё раз.",
                    ));
                    self.open_models(PickKind::Team);
                    // Keep what was typed.
                    self.input.set(&prompt);
                } else {
                    self.turn_or_queue(prompt);
                }
            }
            "cost" => {
                let s = &self.status;
                let plan = self.cfg.provider_entry(&s.provider).is_some_and(|e| e.kind == ProviderKind::ChatGpt);
                self.notice(format!(
                    "This session: {} input, {} output tokens · ${:.4}{}",
                    crate::text::tokens(s.tokens_in),
                    crate::text::tokens(s.tokens_out),
                    s.cost,
                    if !plan && nyxar_providers::price_per_mtok(&s.model).is_none() { " (no price known for this model: set it in f2)" } else { "" }
                ));
                if plan {
                    self.say_plan();
                } else if let Some(n) = self.ledger.cached().filter(|n| *n > 0) {
                    self.notice(format!("Of the input, {} tokens came from the provider's cache, at a lower price.", crate::text::tokens(n)));
                }
                self.notice("Every request sends the whole conversation again, so the total is larger than the context.");
            }
            "recount" => self.recount(args),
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
                if self.has_key(signin::CHATGPT) {
                    body.push_str(&format!("\n{} {USAGE_PAGE}\n", tr("What is left of your ChatGPT plan:", "Сколько осталось от подписки ChatGPT:")));
                }
                self.overlay = Overlay::Text { title: "Usage, last 30 days".into(), body, scroll: 0 };
            }
            "yux" => self.pet.play(Mood::Love),
            "todos" => self.overlay = Overlay::Text { title: TODOS.into(), body: self.todos_text(), scroll: 0 },
            "diff" => self.run_shell("git --no-pager diff --stat; git status --short".into()),
            "commit" => self.turn_or_queue(
                "Look at the uncommitted changes with git (status and diff), then commit them with a clear, concise message. Do not push.".into(),
            ),
            "init" => self.turn_or_queue(
                "Study this repository and write a concise NYXAR.md at its root for coding agents: what the project is, how to build, test and run it, the layout of the code, and conventions to follow. Keep it under 80 lines. If one exists, improve it.".into(),
            ),
            "title" | "rename" => {
                if args.is_empty() {
                    return self.warn("Usage: /title <new title>");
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
                body.push_str("\nFolders outside the project (config):\n");
                for f in &self.cfg.allow_folders {
                    body.push_str(&format!("  {f}\n"));
                }
                if let Ok(a) = self.agent.try_lock() {
                    body.push_str("\nAllowed this session:\n");
                    let rules = a.rules.lock().unwrap();
                    for t in &rules.tools {
                        body.push_str(&format!("  tool {t}\n"));
                    }
                    for c in &rules.commands {
                        body.push_str(&format!("  command {c}\n"));
                    }
                    for (what, set) in [("read", &rules.reads), ("edit", &rules.edits)] {
                        for p in set {
                            body.push_str(&format!("  {what} {}\n", p.display()));
                        }
                    }
                }
                self.overlay = Overlay::Text { title: "Permissions".into(), body, scroll: 0 };
            }
            "profile" => {
                if args.is_empty() {
                    let names: Vec<_> = self.cfg.profiles.keys().cloned().collect();
                    return self.notice(if names.is_empty() { "No profiles in config.toml.".into() } else { format!("Profiles: {}", names.join(", ")) });
                }
                let args = &*commands::pick(self.cfg.profiles.keys().map(String::as_str), args).unwrap_or(args).to_string();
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
                if let Some(v) = settings::Id::Theme.step(&self.cfg, 1) {
                    let _ = self.apply_setting(settings::Id::Theme, v);
                }
            }
            "lang" | "language" => {
                let next = if args.is_empty() { settings::Id::Language.step(&self.cfg, 1) } else { i18n::LANGUAGES.iter().copied().find(|l| args.to_lowercase().starts_with(l)) };
                let Some(l) = next else { return self.warn(format!("Usage: /lang {}", i18n::LANGUAGES.join(" | "))) };
                let _ = self.apply_setting(settings::Id::Language, l);
                self.notice(format!("{}: {l}", tr("Language", "Язык")));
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
            "clear" | "cls" => {
                self.card = None;
                self.entries.retain(|e| matches!(e, Entry::Banner));
                self.scroll = 0;
            }
            "quit" | "exit" | "q" => self.quit = true,
            other => {
                let custom = self.commands.iter().find(|c| c.name == other).and_then(|c| c.template.clone());
                match custom {
                    Some(tpl) => {
                        let prompt = commands::expand(&tpl, raw_args);
                        self.turn_or_queue(prompt);
                    }
                    None => {
                        self.error(format!(
                            "{} /{other}. {} /help",
                            tr("Unknown command", "Нет такой команды:"),
                            tr("See", "Список:")
                        ));
                        // Keep what was typed.
                        self.input.set(format!("/{other} {raw_args}").trim_end());
                    }
                }
            }
        }
    }

    fn compare(&mut self, question: &str) {
        if question.is_empty() {
            return self.warn("Usage: /compare <question>");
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
                        temperature: cfg.temperature,
                    };
                    let quiet = mpsc::unbounded_channel().0;
                    Ok::<String, anyhow::Error>(p.send(&req, &quiet).await?.text())
                }
                .await
                .unwrap_or_else(|e| format!("Failed: {e}"));
                let _ = tx.send(UiMsg::Aside { title: model, body });
            });
        }
    }

    fn export(&mut self, path: &str) {
        let Some(id) = self.session_id.clone() else { return self.warn("Nothing to export yet.") };
        let Ok(Some(meta)) = self.store.get(&id) else { return };
        let messages = self.store.load_messages(&id).unwrap_or_default();
        let md = nyxar_store::export_markdown(&meta, &messages);
        let target = if path.is_empty() { self.cwd.join(format!("nyxar-{}.md", &id[..8])) } else { self.cwd.join(path) };
        match std::fs::write(&target, md) {
            Ok(()) => self.success(format!("Exported to {}", target.display())),
            Err(e) => self.error(e.to_string()),
        }
    }

    fn help_text(&self) -> String {
        let mut s = format!("{}\n", tr("Keys", "Клавиши"));
        for (key, en, ru) in KEYS {
            s.push_str(&format!("  {:<16} {}\n", self.keys.shown(key), self.keys.shown(tr(en, ru))));
        }
        s.push_str(tr("\nDrop an image file onto the window to attach it.\n", "\nФайл картинки можно перетащить в окно терминала.\n"));
        s.push_str(&format!("\n{}\n", tr("Commands", "Команды")));
        for c in &self.commands {
            s.push_str(&format!("  /{:<15} {}\n", c.name, c.description));
        }
        s
    }
}

/// Keys for the help: the key, what it does in English and in Russian.
pub const KEYS: &[(&str, &str, &str)] = &[
    ("enter", "send (queued while nyxar works)", "отправить (пока nyxar занят, встаёт в очередь)"),
    ("shift+enter", "new line (also alt+enter, ctrl+j, \\ then enter)", "новая строка (ещё alt+enter, ctrl+j, \\ и enter)"),
    ("ctrl+v", "paste; long text folds, paste again to unfold it", "вставить; длинный текст свернётся, повторная вставка развернёт"),
    ("f4", "hold and speak; tap to speak until the next tap", "зажать и говорить; короткое нажатие: до следующего"),
    ("ctrl+v / alt+v", "attach the image from the clipboard", "прикрепить картинку из буфера"),
    ("alt+s", "take a screenshot and attach it", "сделать скриншот и прикрепить"),
    ("alt+c", "copy the last answer", "скопировать последний ответ"),
    ("ctrl+z / ctrl+y", "undo / redo in the prompt", "отменить / вернуть правку в поле ввода"),
    ("@path", "attach a file or image; tab completes", "прикрепить файл или картинку; tab дополняет"),
    ("!command", "run in the shell; the output joins the next prompt", "выполнить в shell; вывод уйдёт в следующий запрос"),
    ("shift+tab", "mode: ask, auto-edit, auto-accept, plan", "режим: ask, auto-edit, auto-accept, plan"),
    ("esc", "close the window of a command, interrupt; on an empty prompt: rewind", "закрыть окошко команды, прервать; на пустом вводе: откат"),
    ("ctrl+c", "clear the prompt, interrupt, twice to quit", "очистить ввод, прервать, дважды: выход"),
    ("ctrl+r", "search earlier prompts", "поиск по прошлым запросам"),
    ("ctrl+o", "expand diffs, output, pastes and thinking", "развернуть diff, вывод, вставки и размышления"),
    ("ctrl+t", "task list", "список задач"),
    ("/btw, tab", "side chat that answers while nyxar works; tab: from one to the other", "чат сбоку, отвечает, пока nyxar работает; tab: из одного чата в другой"),
    ("wheel, pgup", "scroll; end jumps back", "листать; end вернёт вниз"),
    ("drag", "select text and copy it; two clicks: a word, three: a paragraph", "выделить и скопировать текст; два клика: слово, три: абзац"),
    ("f1 / f2", "help / settings", "справка / настройки"),
    ("f3", "count the price of this chat again", "пересчитать цену этого чата"),
];

/// A model of the list as the config names it: `provider/model`.
pub fn team_id(it: &PickItem) -> String {
    format!("{}/{}", it.group.split('\u{0}').next().unwrap_or_default(), it.key)
}

fn models_hold(items: &[PickItem], it: &PickItem) -> bool {
    items.iter().any(|i| i.key == it.key)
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
        // The local provider needs no key, so no login menu opens.
        let cfg = Config { provider: "ollama".into(), providers: nyxar_config::builtin_providers(), ..Default::default() };
        App::new(cfg, store, std::env::temp_dir(), tx)
    }

    fn lines(n: usize) -> String {
        (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n")
    }

    async fn press(app: &mut App, code: KeyCode, m: KeyModifiers) {
        app.on_event(Event::Key(KeyEvent::new(code, m))).await;
    }

    fn picture() -> Image {
        Image::from_rgba(2, 2, vec![200; 16]).unwrap()
    }

    #[tokio::test]
    async fn large_paste_folds_and_expands() {
        let mut app = test_app();
        app.input.insert_str("look at this");
        app.paste(&(lines(40) + "\r\n")).await;
        let raw = app.input.text();
        let shown = app.input.chips.labels(&raw);
        assert_eq!(shown, "look at this [⇲ paste #1 · 40 lines] ");
        assert_eq!(app.input.chips.expand(&raw), format!("look at this {} ", lines(40)));
        // The same paste again puts the text itself into the editor.
        app.paste(&lines(40)).await;
        assert_eq!(app.input.text(), format!("look at this {}", lines(40)));
    }

    #[tokio::test]
    async fn a_sign_in_waits_until_it_is_cancelled() {
        let mut app = test_app();
        app.open_login();
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        let Overlay::SignIn(f) = &app.overlay else { panic!("no sign-in") };
        assert!(f.here && f.link.starts_with("https://openrouter.ai/auth?"), "{}", f.link);
        app.on_event(Event::Paste("http://localhost:1/callback?code=x\n".into())).await;
        let Overlay::SignIn(f) = &app.overlay else { panic!("no sign-in") };
        assert_eq!(f.pasted, "http://localhost:1/callback?code=x");

        // A question of the agent takes the window, not the sign-in.
        let task = app.signing_in.clone().unwrap();
        let (reply, _answer) = tokio::sync::oneshot::channel();
        let req = PermissionRequest { who: None, tool: "bash".into(), summary: "rm".into(), detail: "rm x".into(), outside: None, reply };
        app.on_agent(AgentEvent::Permission(req));
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        tokio::task::yield_now().await;
        assert!(!task.is_finished());

        app.start_sign_in("openrouter", false, true).await;
        let task = app.signing_in.clone().unwrap();
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(task.is_finished() && matches!(app.overlay, Overlay::Picker(_)));
    }

    /// Keys go to memory from here on, not to the keychain of this computer.
    fn mock_keychain() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // The first use of the keychain picks the real one, so it comes first.
            let _ = Secrets::get("nyxar-test", None);
            keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
        });
    }

    /// The form as it is once the page with the keys is open.
    fn key_form(app: &mut App, provider: &str) {
        let mut form = app.login_form(provider);
        form.open_page();
        assert!(form.watching && form.page.is_some());
        app.overlay = Overlay::Login(form);
    }

    fn form(app: &App) -> &LoginForm {
        let Overlay::Login(f) = &app.overlay else { panic!("no form") };
        f
    }

    #[tokio::test]
    async fn a_copied_key_connects_by_itself() {
        mock_keychain();
        let mut app = test_app();
        let key = format!("sk-ant-api03-{}", "a1B2".repeat(20));
        // Without the window nothing on the clipboard is of interest.
        assert!(!app.take_key(&key));
        key_form(&mut app, "anthropic");
        assert!(!app.take_key("some text") && !app.take_key("sk-or-v1-0123456789012345678901234567890"));
        assert!(app.take_key(&format!(" {key}\n")));
        // Pasting what was just taken does not double it.
        app.on_event(Event::Paste(key.clone())).await;
        assert!(form(&app).fields[0].value == key && form(&app).checking);

        app.key_checked("anthropic", &key, Err("✗ Test failed: invalid x-api-key".into()));
        let f = form(&app);
        assert!(!f.checking && f.message.as_deref().unwrap().contains("invalid") && f.fields[0].value == key);

        // The same key again is another try.
        assert!(app.take_key(&key) && form(&app).checking);
        app.key_checked("anthropic", &key, Ok(()));
        assert!(matches!(app.overlay, Overlay::None));
        assert!(matches!(app.entries.last(), Some(Entry::Success(s)) if s == "Anthropic connected."));
        assert_eq!(Secrets::get("anthropic", None).unwrap().0, key);

        // An account without money has a good key all the same.
        let other = key.replace("a1B2", "c3D4");
        key_form(&mut app, "anthropic");
        assert!(app.take_key(&other));
        app.key_checked("anthropic", &other, Err("⚠ Test failed: credit balance is too low".into()));
        assert!(matches!(app.overlay, Overlay::None) && matches!(app.entries.last(), Some(Entry::Warning(s)) if s.contains("credit")));
        assert_eq!(Secrets::get("anthropic", None).unwrap().0, other);
    }

    #[tokio::test]
    async fn a_key_is_not_saved_once_the_user_moved_on() {
        let mut app = test_app();
        let key = format!("AIzaSy{}", "a1B2".repeat(9));
        key_form(&mut app, "gemini");
        app.on_event(Event::Paste(key.clone())).await;
        assert!(form(&app).checking);
        press(&mut app, KeyCode::Backspace, KeyModifiers::NONE).await;
        assert!(!form(&app).checking && form(&app).message.is_none());
        app.key_checked("gemini", &key, Ok(()));
        assert_eq!(form(&app).fields[0].value.len(), key.len() - 1);

        app.take_key(&key);
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        app.key_checked("gemini", &key, Ok(()));
        assert!(matches!(app.overlay, Overlay::Picker(_)));

        // At another address the name of the provider says nothing about its keys.
        app.cfg.providers.get_mut("gemini").unwrap().base_url = "http://localhost:9/v1".into();
        app.overlay = Overlay::Login(app.login_form("gemini"));
        assert!(form(&app).page.is_none() && !app.take_key(&key));
    }

    #[tokio::test]
    async fn a_key_that_was_just_saved_stays_out_of_the_prompt() {
        mock_keychain();
        let mut app = test_app();
        let key = format!("AIzaSy{}", "e5F6".repeat(9));
        key_form(&mut app, "gemini");
        app.take_key(&key);
        app.key_checked("gemini", &key, Ok(()));
        assert!(matches!(app.overlay, Overlay::None));
        app.on_event(Event::Paste(format!("{key}\n"))).await;
        assert!(app.input.text().is_empty());
        // The second time it is on purpose.
        app.on_event(Event::Paste(key.clone())).await;
        assert_eq!(app.input.text(), key);
    }

    #[tokio::test]
    async fn the_form_comes_back_after_a_question_of_the_agent() {
        let mut app = test_app();
        let key = format!("AIzaSy{}", "a1B2".repeat(9));
        key_form(&mut app, "gemini");
        app.take_key(&key);
        app.clip_seen = Some(1);
        let (reply, _answer) = tokio::sync::oneshot::channel();
        let req = PermissionRequest { who: None, tool: "bash".into(), summary: "rm".into(), detail: "rm x".into(), outside: None, reply };
        app.on_agent(AgentEvent::Permission(req));
        // What the check says meanwhile is not lost: the key is checked again.
        app.key_checked("gemini", &key, Ok(()));
        app.clip_seen = Some(2);
        assert!(!app.login_again() && matches!(app.overlay, Overlay::Permission(_)));
        // A key pasted now belongs to the form, not to the prompt.
        let key = key.replace("a1B2", "g7H8");
        app.on_event(Event::Paste(key.clone())).await;
        assert!(app.input.text().is_empty());
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        assert!(app.login_again() && app.clip_seen == Some(1));
        assert!(form(&app).watching && form(&app).checking && form(&app).fields[0].value == key);
        assert!(!app.login_again());
    }

    #[tokio::test]
    async fn a_new_key_reaches_the_next_turn() {
        mock_keychain();
        let mut app = test_app();
        app.running = Some(tokio::spawn(async {}));
        let old = app.provider.clone();
        let busy = app.agent.clone().lock_owned().await;
        app.overlay = Overlay::Login(app.login_form("ollama"));
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert!(!std::sync::Arc::ptr_eq(&old, &app.provider));
        // The sign-in in the browser renews it too, and the fallback along with it.
        let old = app.provider.clone();
        app.cfg.fallback_provider = Some("openrouter".into());
        app.cfg.fallback_model = Some("openrouter/free".into());
        Secrets::set("openrouter", "sk-or-v1-made-up").unwrap();
        app.signed_in("openrouter", "openrouter/free");
        assert!(!std::sync::Arc::ptr_eq(&old, &app.provider) && app.fallback.is_some());
        drop(busy);
        app.spawn_turn(|_, _| Box::pin(async {}));
        app.running.take().unwrap().await.unwrap();
        assert!(std::sync::Arc::ptr_eq(&app.agent.lock().await.provider, &app.provider));
    }

    #[tokio::test]
    async fn chatgpt_can_be_signed_in_and_out() {
        mock_keychain();
        let account = nyxar_providers::chatgpt::Account { client_id: "oaiapp_1".into(), email: "me@example.com".into(), access_token: "at".into(), refresh_token: "rt".into(), expires_at: u64::MAX / 2, ..Default::default() };
        let mut app = test_app();
        let entry = app.cfg.provider_entry("chatgpt").unwrap().clone();
        assert!(key_status("chatgpt", &entry).contains("Continue with ChatGPT") && make_provider(&app.cfg, "chatgpt").is_err());

        Secrets::set("chatgpt", &account.to_text()).unwrap();
        assert!(key_status("chatgpt", &entry).ends_with("me@example.com"));
        app.apply_model("chatgpt", "gpt-x", false);
        app.signed_in("chatgpt", "gpt-x");
        assert_eq!(app.provider.id(), "chatgpt");
        assert!(app.entries.iter().any(|e| matches!(e, Entry::Notice(n) if n.contains(USAGE_PAGE))));

        // Not in the middle of an answer.
        app.running = Some(tokio::spawn(async {}));
        app.sign_out("chatgpt");
        assert!(matches!(app.entries.last(), Some(Entry::Warning(_))));
        app.running = None;

        // Signed out, the name stays but the tokens are gone from the agent too.
        let left = nyxar_providers::chatgpt::Account { access_token: String::new(), refresh_token: String::new(), ..account.clone() };
        Secrets::set("chatgpt", &left.to_text()).unwrap();
        app.signed_out(Ok(false));
        assert!(!app.has_key("chatgpt") && signin::known_account("chatgpt").is_some());
        assert!(matches!(app.entries.last(), Some(Entry::Warning(w)) if w.contains("did not confirm")));
        app.spawn_turn(|_, _| Box::pin(async {}));
        app.running.take().unwrap().await.unwrap();
        assert_ne!(app.agent.lock().await.provider.id(), "chatgpt");

        // Signed in again, but the list of models did not come: the account is used.
        Secrets::set("chatgpt", &account.to_text()).unwrap();
        app.on_msg(UiMsg::SignInProblem("no models".into(), true));
        assert_eq!(app.provider.id(), "chatgpt");
        Secrets::delete("chatgpt").unwrap();
    }

    #[tokio::test]
    async fn a_low_terminal_keeps_the_field_and_the_message() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = test_app();
        key_form(&mut app, "anthropic");
        let Overlay::Login(f) = &mut app.overlay else { unreachable!() };
        (f.fields[0].value, f.message) = ("sk-ant-api03-wxyz".into(), Some("✗ Test failed: 401".into()));
        let mut screen = Terminal::new(TestBackend::new(80, 12)).unwrap();
        screen.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let shown: String = screen.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(shown.contains("wxyz") && shown.contains("Test failed") && shown.contains("esc back"), "{shown}");
    }

    #[tokio::test]
    async fn a_low_terminal_keeps_the_link_and_the_keys_of_a_sign_in() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = test_app();
        // As long as the one of ChatGPT.
        let link = format!("https://auth.openai.com/{}END", "x".repeat(540));
        let long = "✗ You are signed in, but the models of ChatGPT did not come: ".to_string() + &"a long answer of the server ".repeat(5);
        for (height, message, link_stays) in [(24, None, true), (24, Some(long.clone()), true), (16, Some(long), false)] {
            let over = message.is_some();
            app.overlay = Overlay::SignIn(SignInBox {
                id: "chatgpt".into(), label: "ChatGPT".into(), known: true, other: false, over, link: link.clone(), here: true,
                pasted: String::new(), message, send: mpsc::unbounded_channel().0,
            });
            let mut screen = Terminal::new(TestBackend::new(80, height)).unwrap();
            screen.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let shown: String = screen.backend().buffer().content().iter().map(|c| c.symbol()).collect();
            assert!(shown.contains("esc back") && shown.contains("another account"), "{height}: {shown}");
            assert_eq!(shown.contains("END"), link_stays, "{height}: {shown}");
        }
    }

    #[tokio::test]
    async fn a_made_up_openrouter_key_fails_the_check() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // Like the real one: the models are open to all, the key is not.
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut entry = nyxar_config::builtin_providers()["openrouter"].clone();
        entry.base_url = format!("http://{}/v1", server.local_addr().unwrap());
        let asked = tokio::spawn(async move {
            let (mut c, _) = server.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = c.read(&mut buf).await.unwrap();
            c.write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await.unwrap();
            String::from_utf8_lossy(&buf[..n]).to_lowercase()
        });
        let e = signin::check_key(&entry, "sk-or-v1-made-up").await.unwrap_err().to_string();
        assert!(e.contains("401"), "{e}");
        let asked = asked.await.unwrap();
        assert!(asked.starts_with("get /v1/key ") && asked.contains("authorization: bearer sk-or-v1-made-up"), "{asked}");
    }

    #[tokio::test]
    async fn the_form_shows_the_page_and_all_of_its_text() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = test_app();
        key_form(&mut app, "anthropic");
        let mut screen = Terminal::new(TestBackend::new(60, 24)).unwrap();
        screen.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let shown: String = screen.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        for part in ["https://platform.claude.com/keys/api-keys", "OpenRouter", "ctrl+o", "back"] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        assert!(!shown.contains("ant auth"));
    }

    #[tokio::test]
    async fn short_paste_stays_inline() {
        let mut app = test_app();
        app.paste("one\r\n\ttwo\r\n").await;
        assert_eq!(app.input.text(), "one\n    two");
        app.input.clear();
        app.cfg.paste_lines = 0;
        app.paste(&lines(40)).await;
        assert_eq!(app.input.text(), lines(40));
    }

    #[tokio::test]
    async fn sent_prompts_keep_their_attachments() {
        let mut app = test_app();
        app.input.insert_str("why?");
        app.attach_image(picture());
        app.paste(&lines(9)).await;
        app.submit().await;
        let Some(Entry::User { text, full: Some(full) }) = app.entries.iter().find(|e| matches!(e, Entry::User { .. })) else {
            panic!("no prompt in the chat")
        };
        assert!(text.contains("2×2") && text.contains("9 lines"), "{text}");
        assert!(full.starts_with("why? [Image #1] line 1\nline 2"), "{full}");
        assert!(app.sent_images && app.is_running());

        // Queued prompts come back when the turn is interrupted.
        app.input.insert_str("next");
        app.submit().await;
        assert_eq!(app.queue.len(), 1);
        app.interrupt();
        assert_eq!(app.input.text(), "next");

        // The arrow brings the first prompt back complete.
        app.input.clear();
        press(&mut app, KeyCode::Up, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Up, KeyModifiers::NONE).await;
        assert_eq!(app.input.chips.expand(&app.input.text()).trim(), full_of(&app));
        assert_eq!(app.store.input_history(10).unwrap()[0], format!("why?  {}", lines(9)));
    }

    fn full_of(app: &App) -> String {
        app.entries
            .iter()
            .find_map(|e| match e {
                Entry::User { full: Some(f), .. } => Some(f.trim().to_string()),
                _ => None,
            })
            .unwrap()
    }

    #[tokio::test]
    async fn a_paste_never_runs_as_a_command() {
        let mut app = test_app();
        app.paste(&format!("!rm -rf x\n{}", lines(9))).await;
        app.submit().await;
        assert!(!app.entries.iter().any(|e| matches!(e, Entry::Shell { .. })));
        app.interrupt();
        app.input.set("/usr/bin/env is missing");
        app.submit().await;
        assert!(app.is_running());
        app.interrupt();
        app.input.set("/setings now");
        app.submit().await;
        assert_eq!(app.input.text(), "/setings now");
    }

    #[tokio::test]
    async fn shortcuts_work_on_a_russian_layout() {
        let mut app = test_app();
        app.input.insert_str("one two");
        press(&mut app, KeyCode::Char('ц'), KeyModifiers::CONTROL).await;
        assert_eq!(app.input.text(), "one ");
        press(&mut app, KeyCode::Char('я'), KeyModifiers::CONTROL).await;
        assert_eq!(app.input.text(), "one two");
        // AltGr types.
        press(&mut app, KeyCode::Char('@'), KeyModifiers::CONTROL | KeyModifiers::ALT).await;
        assert_eq!(app.input.text(), "one two@");
        press(&mut app, KeyCode::Char('с'), KeyModifiers::CONTROL).await;
        assert!(app.input.is_empty());
    }

    #[tokio::test]
    async fn every_model_can_have_its_own_context() {
        let dir = std::env::temp_dir().join(format!("nyxar-context-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "").unwrap();
        let mut app = test_app();
        app.config_path = Some(path.clone());
        app.status.model = "acme/now".into();
        let saved = |model: &str| Config::load_from(&path).unwrap().context_windows.get(model).copied();

        app.context("200 000");
        app.context("qwen3 32k");
        assert_eq!((saved("acme/now"), saved("qwen3"), app.cfg.context_windows.len()), (Some(200_000), Some(32_000), 2));
        for wrong in ["lots", "qwen3", "100"] {
            app.context(wrong);
            assert!(matches!(app.entries.last(), Some(Entry::Error(_))) && app.cfg.context_windows.len() == 2, "{wrong}");
        }
        app.context("auto");
        assert_eq!((saved("acme/now"), saved("qwen3")), (None, Some(32_000)));
        let from = app.entries.len();
        app.context("");
        assert!(app.entries[from..].iter().any(|e| matches!(e, Entry::Notice(s) if s.contains("qwen3 32k"))));

        // The same in the list of models.
        let item = |id: &str| PickItem { key: id.into(), label: id.into(), detail: String::new(), group: "acme\u{0}Acme".into() };
        app.overlay = Overlay::Picker(Picker::new(PickKind::Model, "", vec![item("one"), item("two")], "hint"));
        press(&mut app, KeyCode::Down, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL).await;
        for c in "1m".chars() {
            press(&mut app, KeyCode::Char(c), KeyModifiers::NONE).await;
        }
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert_eq!((saved("one"), saved("two")), (None, Some(1_000_000)));
        // Esc leaves the field first, and only then the list.
        press(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL).await;
        assert!(matches!(&app.overlay, Overlay::Picker(p) if p.window.as_ref().is_some_and(|w| w.typed == "1000000")));
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        assert!(matches!(&app.overlay, Overlay::Picker(p) if p.window.is_none() && p.filter.is_empty()));
        // The list moves under the open field, and the size still goes to its model.
        press(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL).await;
        press(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL).await;
        if let Overlay::Picker(p) = &mut app.overlay {
            p.items.insert(0, item("new"));
            p.sel = 0;
        }
        app.on_event(Event::Paste("64k".into())).await;
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert_eq!((saved("new"), saved("two")), (None, Some(64_000)));

        // The bar falls as soon as the conversation is compacted.
        app.status.context = 183_900;
        app.on_agent(AgentEvent::Context(9_000));
        assert_eq!(app.status.context, 9_000);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn settings_apply_and_save_only_what_changed() {
        let dir = std::env::temp_dir().join(format!("nyxar-settings-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "model = \"saved-model\"\n").unwrap();
        let mut app = test_app();
        app.config_path = Some(path.clone());
        app.cfg.model = "only-this-session".into();

        press(&mut app, KeyCode::F(2), KeyModifiers::NONE).await;
        let budget = settings::all().iter().position(|i| *i == settings::Id::Budget).unwrap();
        press(&mut app, KeyCode::Down, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Right, KeyModifiers::NONE).await;
        for _ in 1..budget {
            press(&mut app, KeyCode::Down, KeyModifiers::NONE).await;
        }
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        for c in "x5".chars() {
            press(&mut app, KeyCode::Char(c), KeyModifiers::NONE).await;
        }
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert!(matches!(&app.overlay, Overlay::Settings(m) if m.error.is_some()));
        press(&mut app, KeyCode::Backspace, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Backspace, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Char('5'), KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        assert!(matches!(app.overlay, Overlay::None));

        let saved = Config::load_from(&path).unwrap();
        assert_eq!(saved.theme, "mono_light");
        assert_eq!(saved.budget_usd, Some(5.0));
        assert_eq!(saved.model, "saved-model");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn spoken_words_land_at_the_cursor() {
        let mut app = test_app();
        app.input.set("fix  now");
        for _ in 0..4 {
            app.input.left();
        }
        app.begin_dictation(Instant::now());
        app.on_said(1, Said::Text("the lo".into()));
        app.on_said(1, Said::Text("the login".into()));
        assert_eq!((app.input.text().as_str(), app.input.cursor), ("fix the login now", 13));
        // Typing waits until the words are there.
        press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE).await;
        app.on_event(Event::Paste("paste".into())).await;
        app.on_said(1, Said::Done(Ok("The login page".into())));
        assert_eq!(app.input.text(), "fix The login page now");
        assert!(!app.voice.is_on());
        app.input.undo();
        assert_eq!(app.input.text(), "fix  now");

        // Esc takes the words back, also those still on their way.
        app.begin_dictation(Instant::now());
        app.on_said(2, Said::Text("nonsense".into()));
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        app.on_said(2, Said::Done(Ok("nonsense".into())));
        assert_eq!(app.input.text(), "fix  now");

        // Enter sends as soon as the last words are there.
        app.input.clear();
        app.begin_dictation(Instant::now());
        let round = 4;
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        app.send_spoken().await;
        app.on_said(round, Said::Done(Ok("/lang it".into())));
        assert_eq!(app.input.text(), "/lang it");
        app.input.set("/keys");
        app.send_spoken().await;
        assert!(matches!(&app.overlay, Overlay::Picker(p) if p.kind == PickKind::Shortcut));
    }

    #[tokio::test]
    async fn a_shortcut_moves_to_another_key() {
        let mut app = test_app();
        press(&mut app, KeyCode::F(4), KeyModifiers::NONE).await;
        assert!(matches!(app.overlay, Overlay::VoiceOffer(_)), "nothing is downloaded unasked");
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;

        app.command("keys", "").await;
        for _ in 0..10 {
            press(&mut app, KeyCode::Down, KeyModifiers::NONE).await;
        }
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert!(matches!(&app.overlay, Overlay::Rebind(r) if SHORTCUTS[r.shortcut].0 == "help"));
        // Taken by another one, and by typing.
        for code in [KeyCode::F(2), KeyCode::Char('h')] {
            press(&mut app, code, KeyModifiers::NONE).await;
            assert!(matches!(&app.overlay, Overlay::Rebind(r) if r.problem.is_some()));
        }
        press(&mut app, KeyCode::Char('р'), KeyModifiers::ALT).await;
        assert_eq!(app.cfg.keys["help"], "alt+h");
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::F(1), KeyModifiers::NONE).await;
        assert!(matches!(app.overlay, Overlay::None));
        press(&mut app, KeyCode::Char('h'), KeyModifiers::ALT).await;
        assert!(matches!(&app.overlay, Overlay::Text { body, .. } if body.contains("alt+h / f2")));
    }

    #[tokio::test]
    async fn two_letters_choose_what_was_meant() {
        let mut app = test_app();
        let words = async |app: &mut App, text: &str| {
            for c in text.chars() {
                press(app, KeyCode::Char(c), KeyModifiers::NONE).await;
            }
            press(app, KeyCode::Enter, KeyModifiers::NONE).await;
        };
        for (typed, want) in [("/effort me", "medium"), ("/effort ma", "max"), ("/ef hi", "high"), ("/effort ul", "ultracode"), ("/effort xh", "xhigh")] {
            words(&mut app, typed).await;
            assert_eq!(app.status.effort, want, "{typed}");
            assert!(app.input.is_empty());
        }
        // What nobody knows changes nothing.
        words(&mut app, "/effort zz").await;
        assert_eq!(app.status.effort, "xhigh");
        // The command alone shows the list, with the current one selected.
        words(&mut app, "/effort").await;
        assert_eq!((app.input.text().as_str(), app.suggestions().len(), app.suggest_sel), ("/effort ", 6, 3));
        press(&mut app, KeyCode::Up, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert_eq!(app.status.effort, "high");
        words(&mut app, "/mode pl").await;
        assert_eq!(app.status.mode, PermissionMode::Plan);

        app.cfg.providers.get_mut("lmstudio").unwrap().models = vec!["qwen/qwen4-35b".into()];
        words(&mut app, "/model qw").await;
        assert_eq!((app.status.provider.as_str(), app.status.model.as_str()), ("lmstudio", "qwen/qwen4-35b"));
        assert_eq!(app.meant_model("new-7b"), Some(("lmstudio".into(), "new-7b".into())));
        assert_eq!(app.meant_model("zz"), None);
    }

    #[tokio::test]
    async fn a_picked_model_and_its_price_are_there_at_the_next_start() {
        let dir = std::env::temp_dir().join(format!("nyxar-picked-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "provider = \"ollama\"\nmodel = \"first\"\n").unwrap();
        let mut app = test_app();
        app.config_path = Some(path.clone());
        let item = PickItem { key: "maker/second".into(), label: String::new(), detail: String::new(), group: "lmstudio\0LM Studio".into() };
        app.pick(PickKind::Model, item).await;
        let _alone = crate::recount::tests::PRICES.lock().await;
        app.apply_setting(settings::Id::PriceIn, "0.048").unwrap();
        app.apply_setting(settings::Id::PriceOut, "0.288").unwrap();
        app.apply_setting(settings::Id::PriceCached, "0.0045").unwrap();

        let next = Config::load_from(&path).unwrap();
        assert_eq!((next.provider.as_str(), next.model.as_str()), ("lmstudio", "maker/second"));
        assert_eq!((settings::Id::PriceIn.get(&next), settings::Id::PriceOut.get(&next)), ("0.048".into(), "0.288".into()));
        assert_eq!(settings::Id::PriceCached.get(&next), "0.0045");

        // New chats and old ones go on with it.
        let old = app.store.create_session("", "", "ollama", "first").unwrap();
        app.command("new", "").await;
        assert_eq!(app.status.model, "maker/second");
        app.resume(&old).await;
        assert_eq!((app.status.provider.as_str(), app.status.model.as_str()), ("lmstudio", "maker/second"));
        assert_eq!(app.agent.lock().await.model, "maker/second");
        assert_eq!(Config::load_from(&path).unwrap().model, "maker/second");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn settings_from_an_editor_apply_once_saved() {
        let dir = std::env::temp_dir().join(format!("nyxar-editor-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "model = \"saved-model\"\nbudget_usd = 1.0\n").unwrap();
        let mut app = test_app();
        app.config_path = Some(path.clone());
        app.cfg.model = "only-this-session".into();
        // Given on the command line, so not in the file.
        app.cfg.budget_usd = Some(9.0);
        app.opened = app.config_state();
        let wait = || std::thread::sleep(Duration::from_millis(30));

        // A change made in the menu meanwhile is not news.
        wait();
        app.apply_setting(settings::Id::Answer, "8k").unwrap();
        assert!(!app.reread_config());
        let mut saved = Config::load_from(&path).unwrap();
        assert_eq!((saved.max_tokens.get("only-this-session"), saved.model.as_str()), (Some(&8_000), "saved-model"));

        saved.max_tokens.insert("only-this-session".into(), 4_096);
        saved.temperature = Some(0.5);
        saved.theme = "mono_light".into();
        wait();
        saved.save_to(&path).unwrap();
        assert!(app.reread_config());
        assert!(!app.reread_config());
        assert_eq!(settings::Id::Answer.get(&app.cfg), "4096");
        assert_eq!((app.cfg.temperature, app.cfg.budget_usd), (Some(0.5), Some(9.0)));
        assert_eq!((app.cfg.theme.as_str(), app.cfg.model.as_str()), ("mono_light", "only-this-session"));

        // A slip in the file changes nothing.
        wait();
        std::fs::write(&path, "temperature = = 1").unwrap();
        assert!(app.reread_config());
        assert!(matches!(app.entries.last(), Some(Entry::Error(_))));
        assert_eq!(app.cfg.temperature, Some(0.5));
        assert!(!app.reread_config());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn rewinding_brings_the_image_back() {
        let mut app = test_app();
        app.input.insert_str("what is on");
        app.attach_image(picture());
        let raw = app.input.text();
        let (message, _) = attach::message(&app.cwd, &raw, &app.input.chips);
        app.input.clear();
        {
            let mut a = app.agent.lock().await;
            a.messages = vec![message];
            a.rebuild_checkpoints();
        }
        app.open_rewind();
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        let text = app.input.text();
        assert!(text.contains(attach::is_chip));
        assert_eq!(app.input.chips.expand(&text), "what is on [Image #2] ");
    }

    #[tokio::test]
    async fn an_update_restarts_only_when_nothing_gets_lost() {
        let installed = || UiMsg::Update(Ok(Update::Installed("9.9.9".into())));
        let mut app = test_app();
        app.on_msg(installed());
        assert!(app.restart);

        let mut app = test_app();
        app.input.insert_str("half a thought");
        app.on_msg(installed());
        assert!(!app.restart);
        // A later look for updates in the background does not undo it.
        app.on_msg(UiMsg::Update(Ok(Update::Available("9.9.9".into()))));
        assert_eq!(app.update, Update::Installed("9.9.9".into()));
        app.input.set("/update");
        app.submit().await;
        assert!(app.restart);

        // After a failure the new version is still on offer.
        let mut app = test_app();
        app.on_msg(UiMsg::Update(Ok(Update::Loading("9.9.9".into(), 40))));
        app.on_msg(UiMsg::Update(Err("no network".into())));
        assert_eq!(app.update, Update::Available("9.9.9".into()));

        let mut app = test_app();
        app.entries.push(Entry::Shell { command: "make".into(), output: None });
        app.on_msg(installed());
        app.input.set("/update");
        app.submit().await;
        assert!(!app.restart);
    }

    #[tokio::test]
    async fn a_restart_keeps_the_session() {
        let mut app = test_app();
        app.session_id = Some("abc".into());
        app.status.model = "some model".into();
        app.set_mode(PermissionMode::Plan);
        let args = app.restart_args();
        assert_eq!(args, ["--permission-mode=plan", "--provider=ollama", "--model=some model", "--effort=high", "--resume=abc"]);
    }

    #[tokio::test]
    async fn a_team_is_picked_and_then_called() {
        let mut app = test_app();
        app.input.set("/team fix it");
        app.submit().await;
        // Nobody is in the team yet: the list opens and the task is kept.
        assert!(!app.is_running());
        assert_eq!(app.input.text(), "/team fix it");
        let Overlay::Picker(p) = &app.overlay else { panic!("no list") };
        assert!(p.kind == PickKind::Team && p.items.len() > 2);
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Down, KeyModifiers::NONE).await;
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert_eq!(app.cfg.team.len(), 2);
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE).await;
        assert_eq!(app.cfg.team, ["anthropic/claude-opus-5-5"]);

        // A model that the provider does not list stays with its provider.
        app.cfg.team.push("ollama/mine".into());
        app.open_models(PickKind::Team);
        let models = vec![ModelInfo { id: "llama".into(), provider: "ollama".into(), note: String::new(), context: String::new(), tier: String::new() }];
        app.on_msg(UiMsg::Models { provider: "ollama".into(), result: Ok(models) });
        let Overlay::Picker(p) = &app.overlay else { panic!("no list") };
        let ollama: Vec<&str> = p.items.iter().filter(|i| i.group.starts_with("ollama")).map(|i| i.key.as_str()).collect();
        assert_eq!(ollama, ["llama", "mine"]);
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE).await;

        // The active model leads, so it is not its own teammate.
        app.cfg.provider = "ollama".into();
        app.cfg.model = "mine".into();
        app.cfg.team.push("openrouter".into());
        let (mates, problems) = make_team(&app.cfg);
        assert_eq!(mates.iter().map(|m| m.model.as_str()).collect::<Vec<_>>(), ["claude-opus-5-5"]);
        assert_eq!(problems.len(), 1);

        app.submit().await;
        assert!(app.is_running());
        assert!(app.entries.iter().any(|e| matches!(e, Entry::User { text, .. } if text == "/team fix it")));
        app.input.set("/team and then this");
        app.submit().await;
        assert_eq!(app.queue, ["/team and then this"]);
        app.interrupt();
        assert_eq!(app.input.text(), "/team and then this");
    }

    #[tokio::test]
    async fn the_team_takes_the_place_of_its_call() {
        let mut app = test_app();
        let mate = |done| MateState { name: "one".into(), done, ..Default::default() };
        let events = [
            AgentEvent::ToolStart { id: "t".into(), name: TEAM_TOOL.into(), summary: "one".into() },
            AgentEvent::Team { id: "t".into(), mates: vec![mate(None)] },
            AgentEvent::Team { id: "t".into(), mates: vec![mate(Some(true))] },
            AgentEvent::ToolEnd { id: "t".into(), name: TEAM_TOOL.into(), ok: true, summary: "1/1 done".into(), diff: None },
            // Another provider may count its calls from the same number.
            AgentEvent::Team { id: "u".into(), mates: vec![mate(None)] },
        ];
        events.into_iter().for_each(|e| app.on_agent(e));
        app.interrupt();
        let teams: Vec<Option<bool>> = app.entries.iter().filter_map(|e| if let Entry::Team { mates, .. } = e { Some(mates[0].done) } else { None }).collect();
        assert_eq!(teams, [Some(true), Some(false)]);
        assert!(!app.entries.iter().any(|e| matches!(e, Entry::Tool { .. })));
    }

    #[test]
    fn finds_the_last_code_block() {
        assert_eq!(last_code_block("a\n```rs\none\n```\nb\n```\ntwo\n  three\n```\nc").as_deref(), Some("two\n  three"));
        assert_eq!(last_code_block("no code"), None);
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
