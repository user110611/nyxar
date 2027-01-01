//! The agent loop: model → tools → results → model, until the turn ends.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use nyxar_mcp::McpHub;
use nyxar_providers::{
    ChatRequest, ChatResponse, Found, SearchRequest, SharedProvider, StopReason, StreamEvent, ToolCall, ToolSpec, Usage, answer_tokens, asked_wait,
    cache_price_per_mtok, is_temporary, is_too_long, price_per_mtok, search_exa,
    tool_calls_in, tool_result_block, user_text,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::diff::DiffSummary;
use crate::permissions::{Decision, PermissionMode, SessionRules, SharedMode, ToolKind, Verdict, beyond, command_key, decide};
use crate::prompt::{ASIDE_PROMPT, TITLE_PROMPT, search_prompt, system_prompt};
use crate::room::{Effort, weigh};
use crate::team::{AGENTS_TOOL, Claims, MateState, TEAM_TOOL, ULTRACODE, agents_tool};
use crate::tools::{self, Todo, ToolOutput, builtin_tools, call_summary, target_path, touched_path};

const MAX_STEPS: usize = 150;
const ASIDE_STEPS: usize = 40;

/// What a sub-agent that only looks can use.
const LOOKING: [&str; 5] = ["read_file", "glob", "grep", "web_search", "web_fetch"];

/// What the price of searches stands under, next to the models of a chat.
const SEARCH_FEE: &str = "web search";
/// How long a provider may search.
const SEARCH_SECS: u64 = 120;
/// Searches for free when the provider cannot.
const EXA: &str = "exa.ai";

/// Finds a connected provider that can search, other than the named one, at the
/// moment it is needed.
pub type FindSearcher = Arc<dyn Fn(&str) -> Option<SharedProvider> + Send + Sync>;
/// A search at Exa. Tests put their own in.
pub(crate) type ExaSearch = Arc<dyn Fn(String) -> futures::future::BoxFuture<'static, Result<Found>> + Send + Sync>;

/// A question to the user about one tool call.
#[derive(Debug)]
pub struct PermissionRequest {
    /// The teammate that asks; None for the active model.
    pub who: Option<String>,
    pub tool: String,
    pub summary: String,
    /// The full command or input, for the prompt.
    pub detail: String,
    /// The file or folder, when it lies outside the project.
    pub outside: Option<String>,
    pub reply: oneshot::Sender<Decision>,
}

#[derive(Debug)]
pub enum AgentEvent {
    Text(String),
    Thinking(String),
    /// The model is writing a call to this tool.
    ToolStreaming { name: String },
    ToolStart { id: String, name: String, summary: String },
    ToolEnd { id: String, name: String, ok: bool, summary: String, diff: Option<DiffSummary> },
    Permission(PermissionRequest),
    /// How the teammates of one `team` call are doing.
    Team { id: String, mates: Vec<MateState> },
    /// A message was added to the history (to persist).
    Message(Value),
    /// The history was replaced (after /compact or /rewind).
    HistoryReplaced(Vec<Value>),
    /// What a request used, and the model whose price it has.
    Usage { model: String, turn: Usage, cost_usd: f64, total_cost_usd: f64, context_tokens: u64 },
    /// About how many tokens the conversation has after it was compacted.
    Context(u64),
    Todos(Vec<Todo>),
    Notice(String),
    /// A limit was hit, or something went on in another way than asked.
    Warning(String),
    /// A limit that passes: the request goes out again after so many seconds.
    Waiting { secs: u64, reason: String },
    Error(String),
    /// The turn is over.
    Done,
}

/// Files as they were before a turn changed them; None: not there. Teammates
/// write into the same list.
pub type Files = Arc<Mutex<Vec<(PathBuf, Option<Vec<u8>>)>>>;

/// Where a turn began, for /rewind.
#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub message_index: usize,
    pub prompt: String,
    pub files: Files,
    /// The history before the turn and the message that began it, if the turn
    /// was compacted: its summary tells of work that /rewind takes back, and a
    /// long message may have been cut.
    pub before: Option<(Vec<Value>, Value)>,
}

/// Seconds to wait before each new try, unless the provider asks for another time.
const RETRY_WAITS: [u64; 6] = [5, 10, 20, 40, 60, 60];
/// A longer wait is up to the user.
const LONGEST_WAIT: u64 = 300;
/// Tokens to ask for when nothing is known about the model.
pub const MAX_ANSWER: u32 = 64_000;

pub struct Agent {
    pub provider: SharedProvider,
    pub provider_id: String,
    pub model: String,
    pub effort: String,
    pub messages: Vec<Value>,
    pub mode: SharedMode,
    pub rules: Arc<Mutex<SessionRules>>,
    /// Held while a question is open, so there is one at a time.
    pub(crate) asking: Arc<tokio::sync::Mutex<()>>,
    pub allow_commands: Vec<String>,
    /// Folders outside the project to treat as a part of it.
    pub allow_folders: Vec<String>,
    pub cwd: PathBuf,
    pub mcp: Arc<McpHub>,
    pub total_usage: Usage,
    pub total_cost: f64,
    /// What the last request and its answer took; 0 when the history has been
    /// changed since. It covers the first `counted` messages.
    pub context_tokens: u64,
    pub(crate) counted: usize,
    /// What the user has been warned about: the model, its window, and the one
    /// they had set for it.
    pub(crate) told: Option<(String, u64, Option<u64>)>,
    pub checkpoints: Vec<Checkpoint>,
    pub hooks: BTreeMap<String, Vec<String>>,
    pub todos: Vec<Todo>,
    pub budget_usd: Option<f64>,
    /// How long an answer may be, unless the config or the provider says otherwise.
    pub max_tokens: u32,
    pub temperature: Option<f64>,
    /// Provider and model to try when the active one fails.
    pub fallback: Option<(SharedProvider, String)>,
    /// Who searches the web when neither the active provider nor Exa can.
    pub searcher: Option<FindSearcher>,
    pub(crate) exa: ExaSearch,
    /// The other models of this turn, see `team`.
    pub(crate) team: Vec<Agent>,
    /// Set for a teammate: its name, its instructions, the files that are
    /// taken, and where the turn of the lead keeps the files as they were.
    pub(crate) name: Option<String>,
    pub(crate) role: String,
    /// A sub-agent that may look at things and nothing else.
    pub(crate) looks_only: bool,
    pub(crate) claims: Option<Claims>,
    pub(crate) journal: Option<Files>,
}

pub fn cost_usd(model: &str, u: &Usage) -> f64 {
    let Some((pin, pout)) = price_per_mtok(model) else { return 0.0 };
    let cached = cache_price_per_mtok(model).unwrap_or(pin);
    // Writing to the cache costs a quarter more than plain input.
    (u.input_tokens as f64 * pin
        + u.output_tokens as f64 * pout
        + u.cache_read_tokens as f64 * cached
        + u.cache_write_tokens as f64 * pin * 1.25)
        / 1_000_000.0
}

/// What the user typed: the first text block. Attached files and shell output
/// follow it in blocks of their own.
fn prompt_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().find_map(|b| b["text"].as_str()).unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

impl Agent {
    pub fn new(provider: SharedProvider, provider_id: &str, model: &str, cwd: PathBuf) -> Self {
        Self {
            provider,
            provider_id: provider_id.to_string(),
            model: model.to_string(),
            effort: "high".into(),
            messages: Vec::new(),
            mode: SharedMode::new(PermissionMode::Ask),
            rules: Arc::default(),
            asking: Arc::default(),
            allow_commands: Vec::new(),
            allow_folders: Vec::new(),
            cwd,
            mcp: Arc::new(McpHub::default()),
            total_usage: Usage::default(),
            total_cost: 0.0,
            context_tokens: 0,
            counted: 0,
            told: None,
            checkpoints: Vec::new(),
            hooks: BTreeMap::new(),
            todos: Vec::new(),
            budget_usd: None,
            max_tokens: MAX_ANSWER,
            temperature: None,
            fallback: None,
            searcher: None,
            exa: Arc::new(|query| Box::pin(async move { search_exa(&query).await })),
            team: Vec::new(),
            name: None,
            role: String::new(),
            looks_only: false,
            claims: None,
            journal: None,
        }
    }

    /// Forgets a team that an interrupted turn left behind.
    pub fn dismiss_team(&mut self) {
        self.team.clear();
    }

    pub(crate) fn system(&self) -> String {
        system_prompt(&self.cwd, self.mode.get()) + &self.team_prompt()
    }

    /// Answers in the chat next to the work, with `messages` as the state of
    /// the work and `chat` as what was said there, up to the new question. It
    /// may look at files, but changes nothing.
    pub async fn aside(&mut self, chat: Vec<Value>, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<()> {
        self.join_aside(chat);
        // The same tools as in the work, so that the provider's cache still fits.
        let tools = self.tool_specs();
        for _ in 0..ASIDE_STEPS {
            let req = self.request(self.system(), tools.clone());
            let reply = self.call_model(req, tx).await?;
            self.record_usage(&reply, tx);
            if !reply.content.is_empty() {
                self.messages.push(reply.to_message());
            }
            if let StopReason::Refusal(why) = &reply.stop_reason {
                anyhow::bail!("The model declined this request ({why}).");
            }
            let calls = reply.tool_calls();
            if calls.is_empty() || reply.stop_reason != StopReason::ToolUse {
                return Ok(());
            }
            let results: Vec<Value> = calls
                .iter()
                .map(|c| {
                    let mut out = self.look(c);
                    if !out.is_error {
                        let summary = call_summary(&c.name, &c.input, &self.cwd);
                        let _ = tx.send(AgentEvent::ToolStart { id: c.id.clone(), name: c.name.clone(), summary: summary.clone() });
                        out = self.finish(c, tx, &summary, out);
                    }
                    tool_result_block(&c.id, &out.content, out.is_error)
                })
                .collect();
            self.messages.push(json!({"role": "user", "content": results}));
        }
        Ok(())
    }

    /// Puts the side chat behind the work, which may be in the middle of a step.
    fn join_aside(&mut self, chat: Vec<Value>) {
        let mut chat = chat.into_iter();
        let Some(first) = chat.next() else { return };
        let mut blocks: Vec<Value> = match self.messages.last() {
            Some(m) if m["role"] == "assistant" => tool_calls_in(m["content"].as_array().map(Vec::as_slice).unwrap_or(&[]))
                .iter()
                .map(|c| tool_result_block(&c.id, "Still running; there is no result yet.", false))
                .collect(),
            _ => Vec::new(),
        };
        blocks.push(json!({"type": "text", "text": ASIDE_PROMPT}));
        match &first["content"] {
            Value::Array(a) => blocks.extend(a.iter().cloned()),
            other => blocks.push(json!({"type": "text", "text": other.as_str().unwrap_or_default()})),
        }
        // Some models take no two messages of the user in a row.
        match self.messages.last_mut().filter(|m| m["role"] == "user").and_then(|m| m["content"].as_array_mut()) {
            Some(content) => content.extend(blocks),
            None => self.messages.push(json!({"role": "user", "content": blocks})),
        }
        self.messages.extend(chat);
    }

    /// Runs a call that only looks at the project; anything else is an error.
    fn look(&self, call: &ToolCall) -> ToolOutput {
        let run = match call.name.as_str() {
            "read_file" => tools::read_file,
            "glob" => tools::glob,
            "grep" => tools::grep,
            other => return ToolOutput::err(format!("{other} is not available in the side chat. Answer without it.")),
        };
        let outside = target_path(&call.name, &call.input, &self.cwd).and_then(|p| beyond(&p, false, &self.cwd, &self.allow_folders));
        if outside.is_some() && self.mode.get() != PermissionMode::Bypass {
            return ToolOutput::err("The side chat stays inside the project. Answer without this file.");
        }
        run(&call.input, &self.cwd).unwrap_or_else(|e| ToolOutput::err(format!("{e:#}")))
    }

    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        if self.looks_only {
            return builtin_tools().iter().filter(|t| LOOKING.contains(&t.name)).map(|t| t.spec()).collect();
        }
        // The task list on screen is the lead's.
        let mate = self.name.is_some();
        let mut specs: Vec<ToolSpec> = builtin_tools().iter().filter(|t| !(mate && t.name == "todo_write")).map(|t| t.spec()).collect();
        specs.extend((!mate).then(|| agents_tool(self.most_agents())));
        specs.extend(self.team_spec());
        for t in self.mcp.tools() {
            specs.push(ToolSpec {
                name: t.qualified_name(),
                description: format!("[MCP {}] {}", t.server, t.description),
                input_schema: t.input_schema.clone(),
            });
        }
        specs
    }

    fn tool_kind(name: &str) -> ToolKind {
        // What teammates do is checked call by call.
        if name == TEAM_TOOL || name == AGENTS_TOOL {
            return ToolKind::Read;
        }
        builtin_tools().iter().find(|t| t.name == name).map(|t| t.kind).unwrap_or(ToolKind::External)
    }

    pub(crate) fn request(&self, system: String, tools: Vec<ToolSpec>) -> ChatRequest {
        ChatRequest {
            model: self.model.clone(),
            system,
            messages: self.messages.clone(),
            tools,
            max_tokens: self.answer_room(),
            effort: if self.effort == ULTRACODE { "max".into() } else { self.effort.clone() },
            temperature: self.temperature,
        }
    }

    /// Streams one request, forwarding progress, with one retry on the fallback provider.
    pub(crate) async fn call_model(&mut self, req: ChatRequest, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<ChatResponse> {
        let mut waits = RETRY_WAITS.iter();
        loop {
            let began = Arc::new(AtomicBool::new(false));
            let mut error = match stream_once(&self.provider, &req, tx, &began).await {
                Ok(r) => return Ok(r),
                // A shorter conversation helps here, not another model.
                Err(e) if is_too_long(&format!("{e:#}")) => return Err(e),
                Err(e) => e,
            };
            if let Some((fp, fm)) = self.fallback.clone() {
                let _ = tx.send(AgentEvent::Warning(format!("{error}. Retrying on {fm}.")));
                let mut req = req.clone();
                req.max_tokens = answer_tokens(&fm, self.max_tokens);
                req.model = fm;
                match stream_once(&fp, &req, tx, &began).await {
                    Ok(r) => return Ok(r),
                    // It holds less than the main model, and that one decides
                    // how long the conversation may be.
                    Err(e) if is_too_long(&format!("{e:#}")) => {}
                    Err(e) => error = e,
                }
            }
            // Half an answer is on the screen already; it would come twice.
            let text = format!("{error:#}");
            if began.load(Ordering::Relaxed) || !is_temporary(&text) {
                return Err(error);
            }
            let Some(wait) = waits.next() else { return Err(error) };
            let secs = asked_wait(&text).map_or(*wait, |s| s.max(1));
            if secs > LONGEST_WAIT {
                return Err(error);
            }
            let _ = tx.send(AgentEvent::Waiting { secs, reason: text });
            tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
        }
    }

    /// Counts an answer that is about to be added to the history.
    pub(crate) fn record_usage(&mut self, r: &ChatResponse, tx: &mpsc::UnboundedSender<AgentEvent>) {
        // Some providers answer under another name than the one asked for.
        let same = r.model.is_empty() || (self.fallback.is_none() && price_per_mtok(&r.model).is_none());
        let model = if same { self.model.clone() } else { r.model.clone() };
        let cost = cost_usd(&model, &r.usage);
        self.context_tokens = r.usage.context_tokens();
        self.counted = self.messages.len() + usize::from(!r.content.is_empty());
        self.spend(model, r.usage, cost, tx);
    }

    fn spend(&mut self, model: String, used: Usage, cost: f64, tx: &mpsc::UnboundedSender<AgentEvent>) {
        self.total_usage.add(&used);
        self.total_cost += cost;
        let _ = tx.send(AgentEvent::Usage {
            model,
            turn: used,
            cost_usd: cost,
            total_cost_usd: self.total_cost,
            context_tokens: self.context_tokens,
        });
    }

    /// Another connected provider that can search.
    fn spare_searcher(&self) -> Option<SharedProvider> {
        self.searcher.as_ref()?(&self.provider_id)
    }

    /// Who may get the query, in the order in which they are asked.
    fn searchers(&self) -> Vec<String> {
        let own = self.provider.can_search().then(|| self.provider_id.clone());
        own.into_iter().chain([EXA.to_string()]).chain(self.spare_searcher().map(|p| p.id().to_string())).collect()
    }

    /// Lets the provider search. When it cannot, Exa does for free, and when
    /// that is used up another connected provider.
    async fn web_search(&mut self, input: &Value, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<ToolOutput> {
        let query = input["query"].as_str().unwrap_or_default().trim().to_string();
        anyhow::ensure!(!query.is_empty(), "query is empty");
        let wasted = Arc::<Mutex<Vec<Found>>>::default();
        let ask = async |provider: &SharedProvider, model: &str| {
            let req = SearchRequest { model: model.into(), system: search_prompt(), query: query.clone(), wasted: wasted.clone() };
            let search = tokio::time::timeout(std::time::Duration::from_secs(SEARCH_SECS), provider.search(&req)).await;
            search.unwrap_or_else(|_| Err(anyhow::anyhow!("no answer within {SEARCH_SECS} seconds")))
        };
        let mut done = None;
        if self.provider.can_search() {
            match ask(&self.provider, &self.model).await {
                Ok(found) => done = Some((found, self.provider_id.clone())),
                Err(e) => drop(tx.send(AgentEvent::Warning(format!("{} could not search: {e:#}. Searching with Exa.", self.provider_id)))),
            }
        }
        let done = match done {
            Some(done) => Ok(done),
            None => match (self.exa)(query.clone()).await {
                Ok(found) => Ok((found, EXA.to_string())),
                Err(e) => match self.spare_searcher() {
                    Some(spare) => ask(&spare, "").await.map(|found| (found, spare.id().to_string())),
                    None => Err(e),
                },
            },
        };
        let wasted = std::mem::take(&mut *wasted.lock().unwrap());
        for found in wasted.iter().chain(done.as_ref().ok().map(|d| &d.0)) {
            self.pay_search(found, tx);
        }
        let (found, by) = done?;
        for page in &found.pages {
            let _ = tx.send(AgentEvent::Notice(format!("Google: {page}")));
        }
        Ok(tools::search_result(&found, &by))
    }

    fn pay_search(&mut self, found: &Found, tx: &mpsc::UnboundedSender<AgentEvent>) {
        let tokens = found.total.map_or_else(|| cost_usd(&found.model, &found.usage), |all| all - found.fee);
        if found.usage.context_tokens() > 0 {
            self.spend(found.model.clone(), found.usage, tokens, tx);
        }
        // On a line of its own, so that it stays when the tokens are counted again.
        if found.fee > 0.0 {
            self.spend(SEARCH_FEE.into(), Usage::default(), found.fee, tx);
        }
    }

    fn push(&mut self, m: Value, tx: &mpsc::UnboundedSender<AgentEvent>) {
        self.messages.push(m.clone());
        let _ = tx.send(AgentEvent::Message(m));
    }

    /// Gives every unanswered tool call a result, so the history stays valid
    /// after an interrupted turn. It only appends; it never edits.
    pub(crate) fn close_dangling_calls(&mut self, tx: &mpsc::UnboundedSender<AgentEvent>) {
        let Some(last) = self.messages.last() else { return };
        if last["role"] != "assistant" {
            return;
        }
        let calls = tool_calls_in(last["content"].as_array().map(Vec::as_slice).unwrap_or(&[]));
        if calls.is_empty() {
            return;
        }
        let results: Vec<Value> =
            calls.iter().map(|c| tool_result_block(&c.id, "Interrupted by the user before this call ran.", true)).collect();
        self.push(json!({"role": "user", "content": results}), tx);
    }

    /// Runs one user turn to the end.
    pub async fn run(&mut self, user_message: Value, tx: mpsc::UnboundedSender<AgentEvent>) {
        if let Err(e) = self.turn(user_message, &tx).await {
            let _ = tx.send(AgentEvent::Error(format!("{e:#}")));
        }
        self.run_hooks("stop", "", &Value::Null).await;
        let _ = tx.send(AgentEvent::Done);
    }

    pub(crate) async fn turn(&mut self, user_message: Value, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<()> {
        self.close_dangling_calls(tx);
        self.check_window(tx).await;
        let mut effort = Effort::default();
        if self.is_full(weigh(&user_message)) {
            self.make_room(None, &mut effort, tx).await;
        }
        self.checkpoints.push(Checkpoint {
            message_index: self.messages.len(),
            prompt: prompt_of(&user_message),
            files: self.journal.clone().unwrap_or_default(),
            before: None,
        });
        self.push(user_message.clone(), tx);

        let tools = self.tool_specs();
        for _ in 0..MAX_STEPS {
            effort.step();
            let req = self.request(self.system(), tools.clone());
            let reply = match self.call_model(req, tx).await {
                // The window is smaller than it seemed.
                Err(e) if is_too_long(&format!("{e:#}")) => {
                    effort.refused();
                    if !self.make_room(Some(&user_message), &mut effort, tx).await {
                        return Err(e);
                    }
                    let req = self.request(self.system(), tools.clone());
                    self.call_model(req, tx).await?
                }
                reply => reply?,
            };
            self.record_usage(&reply, tx);
            if !reply.content.is_empty() {
                self.push(reply.to_message(), tx);
            }
            // A local server loads the model with the first request.
            self.check_window(tx).await;
            match &reply.stop_reason {
                StopReason::EndTurn => break,
                StopReason::PauseTurn => continue,
                StopReason::MaxTokens => {
                    let _ = tx.send(AgentEvent::Warning("The reply reached the output limit and was cut off.".into()));
                    break;
                }
                StopReason::Refusal(why) => {
                    let _ = tx.send(AgentEvent::Error(format!("The model declined this request ({why}).")));
                    break;
                }
                StopReason::Other(s) => {
                    let _ = tx.send(AgentEvent::Warning(format!("Stopped: {s}")));
                    break;
                }
                StopReason::ToolUse => {
                    let calls = reply.tool_calls();
                    let mut outs = Vec::with_capacity(calls.len());
                    for call in &calls {
                        outs.push(self.execute(call, tx).await);
                    }
                    self.fit_results(&mut outs);
                    let results: Vec<Value> = calls.iter().zip(&outs).map(|(call, out)| tool_result_block(&call.id, &out.content, out.is_error)).collect();
                    self.push(json!({"role": "user", "content": results}), tx);
                    if let Some(b) = self.budget_usd
                        && self.total_cost >= b
                    {
                        let _ = tx.send(AgentEvent::Warning(format!("Budget of ${b:.2} reached; stopping.")));
                        break;
                    }
                    if self.is_full(0) {
                        self.make_room(Some(&user_message), &mut effort, tx).await;
                    }
                }
            }
        }
        Ok(())
    }

    async fn ask(&self, call: &ToolCall, summary: &str, outside: Option<&Path>, tx: &mpsc::UnboundedSender<AgentEvent>) -> Decision {
        let detail = match call.name.as_str() {
            "bash" => call.input["command"].as_str().unwrap_or_default().to_string(),
            "read_file" | "write_file" | "edit_file" => call.input["path"].as_str().unwrap_or_default().to_string(),
            // The query leaves this computer, so the user sees for where.
            "web_search" => format!("{}\n→ {}", call.input["query"].as_str().unwrap_or_default(), self.searchers().join(" / ")),
            "web_fetch" => call.input["url"].as_str().unwrap_or_default().to_string(),
            _ => serde_json::to_string_pretty(&call.input).unwrap_or_default(),
        };
        let (rtx, rrx) = oneshot::channel();
        let _ = tx.send(AgentEvent::Permission(PermissionRequest {
            who: self.name.clone(),
            tool: call.name.clone(),
            summary: summary.to_string(),
            detail,
            // Windows writes a followed path in a form that people do not use.
            outside: outside.map(|p| {
                let p = p.display().to_string();
                p.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}")).or_else(|| p.strip_prefix(r"\\?\").map(String::from)).unwrap_or(p)
            }),
            reply: rtx,
        }));
        rrx.await.unwrap_or(Decision::Deny(None))
    }

    /// Checks a call against the rules and asks the user if they leave it
    /// open. The error is what the model gets to read.
    async fn permit(&self, call: &ToolCall, summary: &str, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<(), String> {
        let kind = Self::tool_kind(&call.name);
        let command = call.input["command"].as_str();
        let outside = target_path(&call.name, &call.input, &self.cwd).and_then(|p| beyond(&p, kind == ToolKind::Edit, &self.cwd, &self.allow_folders));
        let check = || decide(self.mode.get(), kind, &call.name, command, &self.allow_commands, &self.rules.lock().unwrap(), outside.as_deref());
        let mut verdict = check();
        let mut _turn = None;
        if matches!(verdict, Verdict::Ask) {
            _turn = Some(self.asking.lock().await);
            // The answer to somebody else may have settled this one.
            verdict = check();
        }
        match verdict {
            Verdict::Allow => {}
            Verdict::Deny(why) => return Err(why),
            Verdict::Ask => match self.ask(call, summary, outside.as_deref(), tx).await {
                Decision::AllowOnce => {}
                Decision::AllowSession => {
                    let mut rules = self.rules.lock().unwrap();
                    match (outside, kind) {
                        (Some(p), ToolKind::Edit) => rules.edits.insert(p),
                        (Some(p), _) => rules.reads.insert(p),
                        (None, ToolKind::Shell) => rules.commands.insert(command_key(command.unwrap_or_default())),
                        (None, _) => rules.tools.insert(call.name.clone()),
                    };
                }
                Decision::Deny(note) => {
                    return Err(match note {
                        Some(n) if !n.trim().is_empty() => format!("The user declined this call and said: {n}"),
                        _ => "The user declined this call. Ask what they want instead.".to_string(),
                    });
                }
            },
        }
        Ok(())
    }

    async fn execute(&mut self, call: &ToolCall, tx: &mpsc::UnboundedSender<AgentEvent>) -> ToolOutput {
        let summary = call_summary(&call.name, &call.input, &self.cwd);
        if self.looks_only && !LOOKING.contains(&call.name.as_str()) {
            return self.finish(call, tx, &summary, ToolOutput::err(format!("{} is not available: you only look. Put what should be done into your report.", call.name)));
        }
        if let Some(reason) = self.run_hooks("pre_tool", &call.name, &call.input).await {
            return self.finish(call, tx, &summary, ToolOutput::err(format!("Blocked by a pre_tool hook: {reason}")));
        }

        let path = touched_path(&call.name, &call.input, &self.cwd);
        let mut taken = None;
        if let (Some(p), Some(claims), Some(me)) = (&path, &self.claims, &self.name) {
            match claims.take(p, me) {
                Ok(new) => taken = new.then_some((claims, p)),
                Err(who) => {
                    let why = format!("{who} is changing this file right now. Leave it to them and say in your report what it needs.");
                    return self.finish(call, tx, &summary, ToolOutput::err(why));
                }
            }
        }

        if let Err(why) = self.permit(call, &summary, tx).await {
            if let Some((claims, p)) = taken {
                claims.release(p);
            }
            return self.finish(call, tx, &summary, ToolOutput::err(why));
        }

        if let (Some(path), Some(cp)) = (path, self.checkpoints.last()) {
            let mut files = cp.files.lock().unwrap();
            if !files.iter().any(|(p, _)| p == &path) {
                match std::fs::read(&path) {
                    Ok(old) => files.push((path, Some(old))),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => files.push((path, None)),
                    // Nothing is known about it, so /rewind must not touch it.
                    Err(_) => {}
                }
            }
        }

        let _ = tx.send(AgentEvent::ToolStart { id: call.id.clone(), name: call.name.clone(), summary: summary.clone() });
        let out = self.run_tool(call, tx).await;
        self.run_hooks("post_tool", &call.name, &call.input).await;
        self.finish(call, tx, &summary, out)
    }

    fn finish(&self, call: &ToolCall, tx: &mpsc::UnboundedSender<AgentEvent>, _summary: &str, out: ToolOutput) -> ToolOutput {
        let _ = tx.send(AgentEvent::ToolEnd {
            id: call.id.clone(),
            name: call.name.clone(),
            ok: !out.is_error,
            summary: out.summary.clone(),
            diff: out.diff.clone(),
        });
        out
    }

    async fn run_tool(&mut self, call: &ToolCall, tx: &mpsc::UnboundedSender<AgentEvent>) -> ToolOutput {
        let cwd = self.cwd.clone();
        let res = match call.name.as_str() {
            "read_file" => tools::read_file(&call.input, &cwd),
            "write_file" => tools::write_file(&call.input, &cwd),
            "edit_file" => tools::edit_file(&call.input, &cwd),
            "glob" => tools::glob(&call.input, &cwd),
            "grep" => tools::grep(&call.input, &cwd),
            "bash" => tools::bash(&call.input, &cwd).await,
            "web_search" => self.web_search(&call.input, tx).await,
            "web_fetch" => tools::web_fetch(&call.input).await,
            "todo_write" => tools::todo_write(&call.input).map(|(out, todos)| {
                self.todos = todos.clone();
                let _ = tx.send(AgentEvent::Todos(todos));
                out
            }),
            AGENTS_TOOL if self.name.is_none() => self.send_agents(&call.id, &call.input, tx).await,
            TEAM_TOOL if !self.team.is_empty() => self.delegate(&call.id, &call.input, tx).await,
            name if name.starts_with("mcp__") => match self.mcp.call(name, call.input.clone()).await {
                Ok((text, is_error)) => Ok(ToolOutput {
                    summary: text.lines().next().unwrap_or("Done").chars().take(100).collect(),
                    content: text,
                    is_error,
                    diff: None,
                }),
                Err(e) => Err(e),
            },
            other => Ok(ToolOutput::err(format!("Unknown tool: {other}"))),
        };
        res.unwrap_or_else(|e| ToolOutput::err(format!("{e:#}")))
    }

    /// Runs hook commands. For pre_tool, a failing hook blocks the call and
    /// its output is returned as the reason.
    async fn run_hooks(&self, event: &str, tool: &str, input: &Value) -> Option<String> {
        let cmds = self.hooks.get(event)?;
        for c in cmds {
            let mut cmd = tools::shell(c);
            cmd.current_dir(&self.cwd)
                .env("NYXAR_EVENT", event)
                .env("NYXAR_TOOL", tool)
                .env("NYXAR_INPUT", input.to_string());
            if let Ok(Ok(out)) = tokio::time::timeout(std::time::Duration::from_secs(60), tools::output(cmd)).await
                && event == "pre_tool"
                && !out.status.success()
            {
                let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Some(if msg.is_empty() { format!("hook `{c}` failed") } else { msg });
            }
        }
        None
    }

    /// Restores files and history to how they were before checkpoint `index`.
    /// Returns the prompt of that turn.
    pub fn rewind(&mut self, index: usize, tx: &mpsc::UnboundedSender<AgentEvent>) -> Result<String> {
        anyhow::ensure!(index < self.checkpoints.len(), "no such checkpoint");
        for cp in self.checkpoints[index..].iter().rev() {
            for (path, content) in cp.files.lock().unwrap().iter() {
                match content {
                    Some(c) => std::fs::write(path, c)?,
                    None => {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
        }
        let prompt = self.checkpoints[index].prompt.clone();
        match self.checkpoints[index].before.take() {
            Some((before, _)) => self.messages = before,
            None => self.messages.truncate(self.checkpoints[index].message_index),
        }
        self.checkpoints.truncate(index);
        self.context_tokens = 0;
        let _ = tx.send(AgentEvent::HistoryReplaced(self.messages.clone()));
        Ok(prompt)
    }

    /// The message that began a turn, as the user sent it.
    pub fn sent(&self, index: usize) -> Option<&Value> {
        let c = self.checkpoints.get(index)?;
        c.before.as_ref().map(|(_, message)| message).or_else(|| self.messages.get(c.message_index))
    }

    /// Restores checkpoints recorded in the history after a resume.
    pub fn rebuild_checkpoints(&mut self) {
        self.checkpoints = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| m["role"] == "user" && m["content"].as_array().is_some_and(|a| a.iter().any(|b| b["type"] == "text")))
            .map(|(i, m)| Checkpoint { message_index: i, prompt: prompt_of(m), files: Files::default(), before: None })
            .collect();
    }
}

/// Streams one request and forwards its progress as agent events.
/// `began` is set once a part of the reply was shown.
async fn stream_once(
    provider: &SharedProvider,
    req: &ChatRequest,
    tx: &mpsc::UnboundedSender<AgentEvent>,
    began: &Arc<AtomicBool>,
) -> Result<ChatResponse> {
    let (stx, mut srx) = mpsc::unbounded_channel::<StreamEvent>();
    let out = tx.clone();
    let began = began.clone();
    let fwd = tokio::spawn(async move {
        while let Some(e) = srx.recv().await {
            began.store(true, Ordering::Relaxed);
            let ev = match e {
                StreamEvent::Text(t) => AgentEvent::Text(t),
                StreamEvent::Thinking(t) => AgentEvent::Thinking(t),
                StreamEvent::ToolCall { name } => AgentEvent::ToolStreaming { name },
                StreamEvent::Notice(n) => AgentEvent::Notice(n),
            };
            let _ = out.send(ev);
        }
    });
    let res = provider.send(req, &stx).await;
    drop(stx);
    let _ = fwd.await;
    res
}

/// Asks a model for a short session title.
pub async fn generate_title(provider: &SharedProvider, model: &str, first_prompt: &str) -> Option<String> {
    let req = ChatRequest {
        model: model.to_string(),
        system: TITLE_PROMPT.to_string(),
        messages: vec![user_text(&first_prompt.chars().take(2000).collect::<String>())],
        tools: Vec::new(),
        max_tokens: 2048,
        effort: "low".into(),
        temperature: None,
    };
    let quiet = mpsc::unbounded_channel::<StreamEvent>().0;
    let r = provider.send(&req, &quiet).await.ok()?;
    let t = r.text().trim().trim_matches('"').lines().next()?.trim().to_string();
    (!t.is_empty()).then(|| t.chars().take(60).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use nyxar_providers::{ModelInfo, Provider};
    use std::sync::Mutex;

    /// Replies with canned responses in order.
    struct Scripted(Mutex<Vec<ChatResponse>>);

    #[async_trait]
    impl Provider for Scripted {
        fn id(&self) -> &str {
            "test"
        }
        async fn chat(&self, _req: &ChatRequest, events: &mpsc::UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
            let r = self.0.lock().unwrap().remove(0);
            let _ = events.send(StreamEvent::Text(r.text()));
            Ok(r)
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>> {
            Ok(vec![])
        }
    }

    fn reply(content: Vec<Value>, stop: StopReason) -> ChatResponse {
        ChatResponse { content, stop_reason: stop, usage: Usage { input_tokens: 10, output_tokens: 5, ..Default::default() }, model: "claude-opus-5-5".into() }
    }

    #[tokio::test]
    async fn runs_tools_and_finishes() {
        let dir = std::env::temp_dir().join(format!("nyxar-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hello.txt"), "hi there\n").unwrap();
        let provider: SharedProvider = Arc::new(Scripted(Mutex::new(vec![
            reply(vec![json!({"type": "tool_use", "id": "t1", "name": "read_file", "input": {"path": "hello.txt"}})], StopReason::ToolUse),
            reply(vec![json!({"type": "text", "text": "It says hi."})], StopReason::EndTurn),
        ])));
        let mut agent = Agent::new(provider, "test", "claude-opus-5-5", dir.clone());
        let (tx, mut rx) = mpsc::unbounded_channel();
        agent.run(user_text("what is in hello.txt?"), tx).await;
        let mut saw_tool = false;
        let mut done = false;
        while let Ok(e) = rx.try_recv() {
            match e {
                AgentEvent::ToolEnd { ok, .. } => saw_tool = ok,
                AgentEvent::Done => done = true,
                _ => {}
            }
        }
        assert!(saw_tool && done);
        // user, assistant(tool_use), user(tool_result), assistant(text)
        assert_eq!(agent.messages.len(), 4);
        assert!(agent.messages[2]["content"][0]["content"].as_str().unwrap().contains("hi there"));
        assert!(agent.total_cost > 0.0);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Refuses the first request.
    struct Busy(AtomicBool);

    #[async_trait]
    impl Provider for Busy {
        fn id(&self) -> &str {
            "busy"
        }
        async fn chat(&self, _req: &ChatRequest, _events: &mpsc::UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
            anyhow::ensure!(self.0.swap(true, Ordering::Relaxed), "busy returned 429 (retry after 1): slow down");
            Ok(reply(vec![json!({"type": "text", "text": "Here."})], StopReason::EndTurn))
        }
        async fn list_models(&self) -> Result<Vec<nyxar_providers::ModelInfo>> {
            Ok(vec![])
        }
    }

    #[tokio::test]
    async fn a_side_chat_joins_work_in_progress_and_only_looks() {
        let dir = std::env::temp_dir().join(format!("nyxar-aside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "forty-two\n").unwrap();
        let outside = std::env::temp_dir().join(format!("nyxar-aside-{}.txt", std::process::id()));
        std::fs::write(&outside, "secret").unwrap();
        let call = |id: &str, name: &str, input: Value| json!({"type": "tool_use", "id": id, "name": name, "input": input});
        let provider: SharedProvider = Arc::new(Scripted(Mutex::new(vec![
            reply(
                vec![
                    call("r", "read_file", json!({"path": "a.txt"})),
                    call("w", "write_file", json!({"path": "b.txt", "content": "x"})),
                    call("o", "read_file", json!({"path": outside.display().to_string()})),
                ],
                StopReason::ToolUse,
            ),
            reply(vec![json!({"type": "text", "text": "42"})], StopReason::EndTurn),
        ])));
        let mut agent = Agent::new(provider, "test", "claude-opus-5-5", dir.clone());
        agent.messages = vec![user_text("build it"), json!({"role": "assistant", "content": [call("busy", "bash", json!({"command": "make"}))]})];
        let (tx, mut rx) = mpsc::unbounded_channel();
        let chat = vec![user_text("one?"), json!({"role": "assistant", "content": [{"type": "text", "text": "1"}]}), user_text("what is in a.txt?")];
        agent.aside(chat, &tx).await.unwrap();

        let m = &agent.messages;
        // The step that still runs has a result, so the history is valid.
        assert_eq!(m[2]["content"][0]["tool_use_id"], "busy");
        assert_eq!(m[2]["content"][2]["text"], "one?");
        let roles: Vec<&str> = m.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "user", "assistant", "user", "assistant", "user", "assistant"]);
        let results = &m[6]["content"];
        assert!(results[0]["content"].as_str().unwrap().contains("forty-two"));
        assert!(results[1]["is_error"].as_bool().unwrap() && results[2]["is_error"].as_bool().unwrap(), "{results}");
        assert!(!results.to_string().contains("secret") && !dir.join("b.txt").exists());
        let mut tools = 0;
        while let Ok(e) = rx.try_recv() {
            tools += matches!(e, AgentEvent::ToolEnd { ok: true, .. }) as u32;
        }
        assert_eq!(tools, 1);

        // After a finished step it goes into the message with the results.
        agent.messages = vec![user_text("build it")];
        agent.join_aside(vec![user_text("one?")]);
        assert_eq!(agent.messages.len(), 1);
        assert_eq!(agent.messages[0]["content"][2]["text"], "one?");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_file(&outside).ok();
    }

    /// Writes one call for a search, then an answer, and can search itself.
    struct Searching(Scripted);

    #[async_trait]
    impl Provider for Searching {
        fn id(&self) -> &str {
            "test"
        }
        async fn chat(&self, req: &ChatRequest, events: &mpsc::UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
            self.0.chat(req, events).await
        }
        fn can_search(&self) -> bool {
            true
        }
        async fn search(&self, req: &SearchRequest) -> Result<nyxar_providers::Found> {
            assert_eq!((req.model.as_str(), req.query.as_str()), ("claude-opus-5-5", "rust release"));
            assert!(req.system.contains(&chrono::Local::now().format("%Y").to_string()));
            Ok(nyxar_providers::Found {
                text: "It is 7.".into(),
                sources: vec![nyxar_providers::Source { title: "Blog".into(), url: "https://a.example/".into() }],
                model: "claude-haiku-5-5".into(),
                usage: Usage { input_tokens: 1_000_000, ..Default::default() },
                searches: 2,
                fee: 0.02,
                pages: vec!["https://www.google.com/search?q=rust".into()],
                ..Default::default()
            })
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>> {
            Ok(vec![])
        }
    }

    #[tokio::test]
    async fn searches_the_web_and_counts_the_price() {
        let steps = Scripted(Mutex::new(vec![
            reply(vec![json!({"type": "tool_use", "id": "t1", "name": "web_search", "input": {"query": " rust release "}})], StopReason::ToolUse),
            reply(vec![json!({"type": "text", "text": "7"})], StopReason::EndTurn),
        ]));
        let mut agent = Agent::new(Arc::new(Searching(steps)), "maker", "claude-opus-5-5", std::env::temp_dir());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let user = tokio::spawn(async move {
            let (mut used, mut pages, mut asked) = (Vec::new(), 0, String::new());
            while let Some(e) = rx.recv().await {
                match e {
                    AgentEvent::Permission(p) => {
                        asked = p.detail;
                        let _ = p.reply.send(Decision::AllowOnce);
                    }
                    AgentEvent::Usage { model, cost_usd, context_tokens, .. } => used.push((model, cost_usd, context_tokens)),
                    AgentEvent::Notice(n) => pages += n.contains("google.com") as u32,
                    AgentEvent::ToolEnd { ok, summary, .. } => assert!(ok && summary == "1 link · maker", "{summary}"),
                    _ => {}
                }
            }
            (used, pages, asked)
        });
        agent.run(user_text("which rust is the newest?"), tx).await;
        let (used, pages, asked) = user.await.unwrap();
        // The query leaves the computer, so the question says for where.
        assert!(asked.ends_with("→ maker / exa.ai"), "{asked}");
        assert_eq!(pages, 1);
        let result = agent.messages[2]["content"][0]["content"].as_str().unwrap();
        assert!(result.starts_with("It is 7.\n\nSources:\n- Blog: https://a.example/\n"), "{result}");
        // The context stays that of the chat.
        assert_eq!(used[1], ("claude-haiku-5-5".into(), 0.1, 15));
        assert_eq!(used[2], (SEARCH_FEE.into(), 0.02, 15));
        assert!((agent.total_cost - used.iter().map(|u| u.1).sum::<f64>()).abs() < 1e-12);
    }

    #[tokio::test]
    async fn exa_searches_for_a_model_that_cannot_and_then_another_provider() {
        /// Connected besides the active one.
        struct Spare;
        #[async_trait]
        impl Provider for Spare {
            fn id(&self) -> &str {
                "spare"
            }
            async fn chat(&self, _: &ChatRequest, _: &mpsc::UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
                unreachable!()
            }
            async fn search(&self, req: &SearchRequest) -> Result<Found> {
                // It does not have the model of the chat.
                assert_eq!(req.model, "");
                let used = Usage { input_tokens: 10, ..Default::default() };
                req.wasted.lock().unwrap().push(Found { model: "m".into(), usage: used, fee: 0.01, total: Some(0.04), ..Default::default() });
                Ok(Found { text: "from the spare".into(), searches: 1, ..Default::default() })
            }
            async fn list_models(&self) -> Result<Vec<ModelInfo>> {
                Ok(vec![])
            }
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut agent = Agent::new(Arc::new(Scripted(Mutex::default())), "local", "m", std::env::temp_dir());
        let query = json!({"query": "q"});
        agent.exa = Arc::new(|_| Box::pin(async { Ok(Found { text: "from exa".into(), ..Default::default() }) }));
        assert!(agent.web_search(&query, &tx).await.unwrap().content.starts_with("from exa"));
        agent.exa = Arc::new(|_| Box::pin(async { anyhow::bail!("used up") }));
        assert_eq!(agent.web_search(&query, &tx).await.unwrap_err().to_string(), "used up");
        agent.searcher = Some(Arc::new(|active| (active != "spare").then(|| Arc::new(Spare) as SharedProvider)));
        assert_eq!(agent.searchers(), ["exa.ai", "spare"]);
        let out = agent.web_search(&query, &tx).await.unwrap();
        assert!(out.content.starts_with("from the spare") && out.summary.ends_with("· spare"), "{}", out.summary);
        // The try that did not help costs money too, its tokens and its search apart.
        let mut paid = Vec::new();
        while let Ok(e) = rx.try_recv() {
            if let AgentEvent::Usage { model, cost_usd, .. } = e {
                paid.push((model, (cost_usd * 100.0).round()));
            }
        }
        assert_eq!(paid, [("m".to_string(), 3.0), (SEARCH_FEE.to_string(), 1.0)]);
        // The one that just failed is not asked twice.
        agent.provider_id = "spare".into();
        assert!(agent.web_search(&query, &tx).await.is_err());
    }

    #[tokio::test]
    async fn usage_names_the_model_that_has_the_price() {
        let mut answer = reply(vec![json!({"type": "text", "text": "ok"})], StopReason::EndTurn);
        answer.model = "answers-under-another-name".into();
        answer.usage = Usage { input_tokens: 1_000_000, output_tokens: 500_000, ..Default::default() };
        let mut agent = Agent::new(Arc::new(Scripted(Mutex::new(vec![answer]))), "test", "maker/priced-1", std::env::temp_dir());
        let (tx, mut rx) = mpsc::unbounded_channel();
        agent.run(user_text("hi"), tx).await;
        assert_eq!(agent.total_cost, 0.0);
        let mut named = None;
        while let Ok(e) = rx.try_recv() {
            if let AgentEvent::Usage { model, .. } = e {
                named = Some(model);
            }
        }
        assert_eq!(named.as_deref(), Some("maker/priced-1"));
        let prices = BTreeMap::from([("priced".to_string(), [3.0, 10.0])]);
        let mut cached = BTreeMap::new();
        nyxar_providers::set_prices(&prices, &cached);
        assert_eq!(cost_usd("maker/priced-1", &agent.total_usage), 8.0);

        // Input from the cache has a price of its own, a tenth unless it is set.
        let used = Usage { input_tokens: 1_000_000, cache_read_tokens: 10_000_000, ..Default::default() };
        let near = |usd: f64| assert!((cost_usd("maker/priced-1", &used) - usd).abs() < 1e-9, "{}", cost_usd("maker/priced-1", &used));
        near(3.0 + 3.0);
        cached.insert("priced".into(), 0.05);
        nyxar_providers::set_prices(&prices, &cached);
        near(3.0 + 0.5);
    }

    #[tokio::test]
    async fn waits_out_a_rate_limit() {
        let mut agent = Agent::new(Arc::new(Busy(AtomicBool::new(false))), "busy", "m", std::env::temp_dir());
        let (tx, mut rx) = mpsc::unbounded_channel();
        agent.run(user_text("hi"), tx).await;
        let mut waits = Vec::new();
        while let Ok(e) = rx.try_recv() {
            match e {
                AgentEvent::Waiting { secs, .. } => waits.push(secs),
                AgentEvent::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
        assert_eq!(waits, [1]);
        assert_eq!(agent.messages.len(), 2);
    }

    #[tokio::test]
    async fn plan_mode_blocks_writes_and_rewind_restores() {
        let dir = std::env::temp_dir().join(format!("nyxar-rewind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        let edit = json!({"type": "tool_use", "id": "e1", "name": "edit_file", "input": {"path": "a.txt", "old_string": "one", "new_string": "two"}});
        let provider: SharedProvider = Arc::new(Scripted(Mutex::new(vec![
            reply(vec![edit.clone()], StopReason::ToolUse),
            reply(vec![json!({"type": "text", "text": "done"})], StopReason::EndTurn),
            reply(vec![edit], StopReason::ToolUse),
            reply(vec![json!({"type": "text", "text": "done"})], StopReason::EndTurn),
        ])));
        let mut agent = Agent::new(provider, "test", "claude-opus-5-5", dir.clone());
        agent.mode.set(PermissionMode::Plan);
        let (tx, _rx) = mpsc::unbounded_channel();
        agent.run(user_text("change it"), tx.clone()).await;
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");

        agent.mode.set(PermissionMode::AcceptEdits);
        agent.run(user_text("now really"), tx.clone()).await;
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two\n");
        let prompt = agent.rewind(1, &tx).unwrap();
        assert_eq!(prompt, "now really");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Asks for a file next to the project, directly or through a sub-agent.
    #[tokio::test]
    async fn nothing_outside_is_read_or_changed_without_an_answer() {
        let top = std::env::temp_dir().join(format!("nyxar-outside-{}", std::process::id()));
        let project = top.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(top.join("secret.txt"), "secret\n").unwrap();
        let call = |name: &str, input: Value| reply(vec![json!({"type": "tool_use", "id": "c", "name": name, "input": input})], StopReason::ToolUse);
        let end = || reply(vec![json!({"type": "text", "text": "done"})], StopReason::EndTurn);
        let read = || call("read_file", json!({"path": "../secret.txt"}));
        let provider: SharedProvider = Arc::new(Scripted(Mutex::new(vec![
            read(),
            call("edit_file", json!({"path": "../secret.txt", "old_string": "secret", "new_string": "gone"})),
            call("agents", json!({"tasks": [{"name": "eyes", "description": "look", "prompt": "look", "edits": false}]})),
            read(),
            end(),
            end(),
        ])));
        let mut agent = Agent::new(provider, "test", "claude-opus-5-5", project);
        agent.mode.set(PermissionMode::AcceptEdits);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let user = tokio::spawn(async move {
            let mut asked = Vec::new();
            while let Some(e) = rx.recv().await {
                if let AgentEvent::Permission(p) = e {
                    assert!(p.outside.unwrap().ends_with("secret.txt"));
                    asked.push(p.tool);
                    let _ = p.reply.send(Decision::Deny(None));
                }
            }
            asked
        });
        agent.run(user_text("go"), tx).await;
        assert_eq!(user.await.unwrap(), ["read_file", "edit_file", "read_file"]);
        assert_eq!(std::fs::read_to_string(top.join("secret.txt")).unwrap(), "secret\n");
        assert!(!serde_json::to_string(&agent.messages).unwrap().contains("     1\\tsecret"));
        std::fs::remove_dir_all(&top).ok();
    }
}
