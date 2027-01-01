//! Several models on one task. The active model leads: it hands out parts of
//! the work with the `team` tool, and the others do them at the same time.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use nyxar_providers::{SharedProvider, ToolSpec, user_text};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::{self, UnboundedSender};

use crate::agent::{Agent, AgentEvent};
use crate::diff::DiffSummary;
use crate::permissions::real;
use crate::tools::{ToolOutput, parse, truncate};

/// The name of the tool that the lead hands out work with.
pub const TEAM_TOOL: &str = "team";
/// The name of the tool that starts sub-agents: the same model, several times.
pub const AGENTS_TOOL: &str = "agents";

/// The effort above all others: the most thinking, and sub-agents that share
/// the work without being asked for.
pub const ULTRACODE: &str = "ultracode";

/// So many sub-agents work at once, and so many with ultracode.
const MAX_AGENTS: usize = 6;
const MAX_AGENTS_ULTRA: usize = 12;

const MAX_REPORT_CHARS: usize = 20_000;

/// A model that works along with the active one.
#[derive(Clone)]
pub struct Mate {
    pub provider: SharedProvider,
    pub provider_id: String,
    pub model: String,
}

/// How far a teammate has got with its part.
#[derive(Debug, Clone, Default)]
pub struct MateState {
    pub name: String,
    pub task: String,
    /// A sub-agent of the active model, not another model.
    pub sub: bool,
    /// The tool in use and what it works on.
    pub now: Option<(String, String)>,
    /// Waits for a rate limit to pass.
    pub paused: bool,
    pub calls: usize,
    pub tokens: u64,
    pub cost: f64,
    /// Every edit, in order.
    pub edits: Vec<(String, DiffSummary)>,
    /// None while it works, then whether it got through.
    pub done: Option<bool>,
    pub report: String,
}

impl MateState {
    /// The changed files with their added and removed lines.
    pub fn files(&self) -> Vec<(&str, usize, usize)> {
        let mut out: Vec<(&str, usize, usize)> = Vec::new();
        for (path, d) in &self.edits {
            match out.iter_mut().find(|f| f.0 == path) {
                Some(f) => (f.1, f.2) = (f.1 + d.added, f.2 + d.removed),
                None => out.push((path, d.added, d.removed)),
            }
        }
        out
    }

    fn end(&mut self, ok: bool, report: String) {
        self.done = Some(ok);
        self.now = None;
        self.paused = false;
        self.report = report;
    }
}

/// Which teammate changes which file while they work at the same time.
#[derive(Clone, Default)]
pub(crate) struct Claims(Arc<Mutex<HashMap<PathBuf, String>>>);

impl Claims {
    fn key(path: &Path) -> PathBuf {
        let path = real(path).unwrap_or_else(|| path.to_path_buf());
        // These systems take A.rs and a.rs for one file.
        if cfg!(any(windows, target_os = "macos")) { path.to_string_lossy().to_lowercase().into() } else { path }
    }

    /// Takes a file for `who`. Returns whether it was free until now, or who has it.
    pub fn take(&self, path: &Path, who: &str) -> Result<bool, String> {
        let mut files = self.0.lock().unwrap();
        match files.get(&Self::key(path)) {
            Some(owner) if owner != who => Err(owner.clone()),
            Some(_) => Ok(false),
            None => {
                files.insert(Self::key(path), who.to_string());
                Ok(true)
            }
        }
    }

    pub fn release(&self, path: &Path) {
        self.0.lock().unwrap().remove(&Self::key(path));
    }
}

#[derive(Deserialize)]
struct TeamIn {
    tasks: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    member: String,
    description: String,
    prompt: String,
}

#[derive(Deserialize)]
struct AgentsIn {
    tasks: Vec<SubTask>,
}

#[derive(Deserialize)]
struct SubTask {
    name: String,
    description: String,
    prompt: String,
    #[serde(default)]
    edits: bool,
}

pub(crate) fn agents_tool(most: usize) -> ToolSpec {
    ToolSpec {
        name: AGENTS_TOOL.into(),
        description: format!(
            "Start sub-agents that do parts of the work for you. All tasks of one call run at the same time, at most {most}; you get every report when the last one is done. \
Use it to search widely without filling your own context, and for parts that do not depend on each other. Do small things yourself. \
A sub-agent sees nothing of your conversation and is gone after its report."
        ),
        input_schema: json!({"type": "object", "properties": {
            "tasks": {"type": "array", "maxItems": most, "items": {"type": "object", "properties": {
                "name": {"type": "string", "description": "One or two words for the user to tell them apart, such as tests"},
                "description": {"type": "string", "description": "Three to five words"},
                "prompt": {"type": "string", "description": "Everything the sub-agent needs to know: the goal, the files that are its own, constraints, what to report"},
                "edits": {"type": "boolean", "description": "true: it may change files and run commands, under the same permissions as you. false: it only looks"}
            }, "required": ["name", "description", "prompt", "edits"], "additionalProperties": false}}
        }, "required": ["tasks"], "additionalProperties": false}),
    }
}

fn sub_prompt(name: &str, edits: bool) -> String {
    let part = if edits {
        "- Others may change files at the same time. Leave their files alone; a build or test may fail because of their unfinished work.
- Finish with a short report: what you did and why, which files you changed, what you checked and what is still open."
    } else {
        "- You only look: change nothing.
- Finish with a concise report of what you found: file paths with line numbers, facts and open questions. Do not invent anything you did not see."
    };
    format!(
        "\n\n# Your part\nYou are the sub-agent \"{name}\". The agent that talks to the user started you and wrote the message you get. \
The user does not read your replies and cannot answer you: put open questions into your report.
- Do your part and nothing beyond it.\n{part}"
    )
}

fn ultra_prompt() -> String {
    format!(
        "\n\n# Ultracode\nThe user turned ultracode on: a thorough result matters more than time and tokens.
- Take the task apart first. Hand out with agents whatever can be done independently, up to {MAX_AGENTS_ULTRA} at once and in as many rounds as it takes: \
first to explore from several sides, then to build, then to check.
- Give every sub-agent that edits files of its own, and tell it all it needs to know.
- Before you finish, let new sub-agents that did not write the code look for mistakes in it. Check yourself what they report, fix what is real, and repeat until nothing real turns up.
- Run the build and the tests, and say what could not be checked.
- A small question or change still needs no sub-agents."
    )
}

fn team_tool(names: &[&str]) -> ToolSpec {
    ToolSpec {
        name: TEAM_TOOL.into(),
        description: "Give teammates parts of the work. All tasks of one call run at the same time; you get every report when the last one is done. \
At most one task per teammate in a call. A teammate remembers what it did earlier in this turn, but sees nothing of your conversation."
            .into(),
        input_schema: json!({"type": "object", "properties": {
            "tasks": {"type": "array", "items": {"type": "object", "properties": {
                "member": {"type": "string", "enum": names},
                "description": {"type": "string", "description": "Three to five words"},
                "prompt": {"type": "string", "description": "Everything the teammate needs to know: the goal, the files that are theirs, constraints, what to report"}
            }, "required": ["member", "description", "prompt"], "additionalProperties": false}}
        }, "required": ["tasks"], "additionalProperties": false}),
    }
}

/// Short names for the models: the last part of the id, or all of it where
/// two would be called the same.
fn names(mates: &[Mate]) -> Vec<String> {
    let short = |m: &Mate| m.model.rsplit('/').next().unwrap_or(&m.model).to_string();
    mates
        .iter()
        .map(|m| {
            let alone = mates.iter().filter(|o| short(o) == short(m)).count() == 1;
            if alone { short(m) } else { format!("{}/{}", m.provider_id, m.model) }
        })
        .collect()
}

fn mate_prompt(name: &str, lead: &str) -> String {
    format!(
        "\n\n# Your part\nYou are {name}, one of several models that work on one task. {lead} leads the team and wrote the messages you get. \
The user does not read your replies and cannot answer you: put open questions into your report.
- Do your part and nothing beyond it.
- Others change files at the same time. Leave their files alone; a build or test may fail because of their unfinished work.
- Files may have changed since you last read them. Read again before you change something.
- Finish with a short report: what you did and why, which files you changed, what you checked and what is still open."
    )
}

fn lead_prompt(names: &[&str]) -> String {
    format!(
        "\n\n# Your team\nThe user wants several models to do this task together (/team in front of a message calls them). \
You lead. Your teammates: {}. The team tool gives them work.
- First look at the task and the code, as far as you need to split the work well.
- Give every teammate a part that stands on its own, with files of its own: while a call runs, a file belongs to the one who changes it first. \
If the work cannot be split, let them judge the design, look for mistakes or write the tests.
- They know only what you write to them. In plan mode they can only read, like you.
- A report is not proof. Read what was changed, run the build or tests, and fix what does not fit together. For risky changes let one teammate review the work of another.
- At the end tell the user in a few words who did what.",
        names.join(", ")
    )
}

impl Agent {
    /// Runs one user turn with other models at hand.
    pub async fn run_with_team(&mut self, message: Value, mates: Vec<Mate>, tx: UnboundedSender<AgentEvent>) {
        self.gather(mates);
        self.run(message, tx).await;
        self.team.clear();
    }

    fn gather(&mut self, mates: Vec<Mate>) {
        let lead = self.model.clone();
        self.team = names(&mates)
            .into_iter()
            .zip(mates)
            .map(|(name, m)| {
                let role = mate_prompt(&name, &lead);
                self.helper(m, name, role)
            })
            .collect();
    }

    /// An agent that works for this one, under the same rules.
    fn helper(&self, m: Mate, name: String, role: String) -> Agent {
        let mut a = Agent::new(m.provider, &m.provider_id, &m.model, self.cwd.clone());
        a.role = role;
        a.name = Some(name);
        a.effort = self.effort.clone();
        a.mode = self.mode.clone();
        a.rules = self.rules.clone();
        a.asking = self.asking.clone();
        a.allow_commands = self.allow_commands.clone();
        a.allow_folders = self.allow_folders.clone();
        a.mcp = self.mcp.clone();
        a.hooks = self.hooks.clone();
        a.searcher = self.searcher.clone();
        a.max_tokens = self.max_tokens;
        a.temperature = self.temperature;
        a
    }

    fn mate_names(&self) -> Vec<&str> {
        self.team.iter().filter_map(|a| a.name.as_deref()).collect()
    }

    /// What the system prompt says about working with others.
    pub(crate) fn team_prompt(&self) -> String {
        let mut p = if self.team.is_empty() { self.role.clone() } else { lead_prompt(&self.mate_names()) };
        if self.effort == ULTRACODE && self.name.is_none() {
            p.push_str(&ultra_prompt());
        }
        p
    }

    /// How many sub-agents may work at once.
    pub(crate) fn most_agents(&self) -> usize {
        if self.effort == ULTRACODE { MAX_AGENTS_ULTRA } else { MAX_AGENTS }
    }

    pub(crate) fn team_spec(&self) -> Option<ToolSpec> {
        (!self.team.is_empty()).then(|| team_tool(&self.mate_names()))
    }

    /// Does one part and returns the report. Events go out with its number.
    fn work<'a>(&'a mut self, part: usize, prompt: String, out: UnboundedSender<(usize, AgentEvent)>) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
        Box::pin(async move {
            let (tx, mut rx) = mpsc::unbounded_channel();
            {
                let mut turn = Box::pin(self.turn(user_text(&prompt), &tx));
                loop {
                    tokio::select! {
                        biased;
                        Some(e) = rx.recv() => {
                            let _ = out.send((part, e));
                            // The lead looks at it before the work goes on: it may be over budget.
                            tokio::task::yield_now().await;
                        }
                        end = &mut turn => break end?,
                    }
                }
            }
            while let Ok(e) = rx.try_recv() {
                let _ = out.send((part, e));
            }
            let last = self.messages.last().filter(|m| m["role"] == "assistant");
            let texts = last.and_then(|m| m["content"].as_array()).into_iter().flatten().filter_map(|b| b["text"].as_str());
            Ok(texts.collect::<Vec<_>>().join("\n").trim().to_string())
        })
    }

    /// Runs the parts of one `team` call side by side.
    pub(crate) async fn delegate(&mut self, id: &str, input: &Value, tx: &UnboundedSender<AgentEvent>) -> Result<ToolOutput> {
        let TeamIn { tasks } = parse(input)?;
        if tasks.is_empty() {
            bail!("tasks is empty");
        }
        for (i, t) in tasks.iter().enumerate() {
            if !self.mate_names().contains(&t.member.as_str()) {
                bail!("There is no teammate {}. The team: {}", t.member, self.mate_names().join(", "));
            }
            if tasks[..i].iter().any(|o| o.member == t.member) {
                bail!("{} got two tasks in one call. Put them into one, or send the second in the next call.", t.member);
            }
        }

        // Taken out, so that this agent stays free to count what they spend.
        let mut team = std::mem::take(&mut self.team);
        let out = self.side_by_side(id, &mut team, tasks, false, tx).await;
        self.team = team;
        Ok(out)
    }

    /// Runs the tasks of one `agents` call, each in an agent of its own.
    pub(crate) async fn send_agents(&mut self, id: &str, input: &Value, tx: &UnboundedSender<AgentEvent>) -> Result<ToolOutput> {
        let AgentsIn { tasks } = parse(input)?;
        if tasks.is_empty() {
            bail!("tasks is empty");
        }
        let most = self.most_agents();
        if tasks.len() > most {
            bail!("At most {most} sub-agents work at once. Send the rest in the next call.");
        }
        let (mut agents, mut parts): (Vec<Agent>, Vec<Part>) = (Vec::new(), Vec::new());
        for (i, t) in tasks.into_iter().enumerate() {
            let mut name = t.name.lines().next().unwrap_or_default().trim().to_string();
            if name.is_empty() || parts.iter().any(|p| p.member == name) {
                name = format!("{name} {}", i + 1).trim().to_string();
            }
            let same = Mate { provider: self.provider.clone(), provider_id: self.provider_id.clone(), model: self.model.clone() };
            let mut a = self.helper(same, name.clone(), sub_prompt(&name, t.edits));
            a.looks_only = !t.edits;
            a.fallback = self.fallback.clone();
            agents.push(a);
            parts.push(Part { member: name, description: t.description, prompt: t.prompt });
        }
        Ok(self.side_by_side(id, &mut agents, parts, true, tx).await)
    }

    /// Lets agents do their parts at the same time and gathers the reports.
    async fn side_by_side(&mut self, id: &str, team: &mut [Agent], tasks: Vec<Part>, sub: bool, tx: &UnboundedSender<AgentEvent>) -> ToolOutput {
        let mut states: Vec<MateState> =
            tasks.iter().map(|t| MateState { name: t.member.clone(), task: t.description.clone(), sub, ..Default::default() }).collect();
        let show = |states: &[MateState]| {
            let _ = tx.send(AgentEvent::Team { id: id.to_string(), mates: states.to_vec() });
        };
        show(&states);

        let claims = Claims::default();
        let files = self.checkpoints.last().map(|c| c.files.clone());
        let (etx, mut erx) = mpsc::unbounded_channel();
        {
            let mut running = FuturesUnordered::new();
            for mate in team.iter_mut() {
                let Some(n) = tasks.iter().position(|t| Some(t.member.as_str()) == mate.name.as_deref()) else { continue };
                mate.claims = Some(claims.clone());
                mate.journal = files.clone();
                let work = mate.work(n, tasks[n].prompt.clone(), etx.clone());
                running.push(async move { (n, work.await) });
            }
            drop(etx);
            let mut failed: Vec<Option<String>> = vec![None; tasks.len()];
            loop {
                // Events come first, so none is left when a part is done.
                tokio::select! {
                    biased;
                    Some((n, e)) = erx.recv() => {
                        if let AgentEvent::Error(why) = &e {
                            failed[n] = Some(why.clone());
                        }
                        if self.follow(&mut states[n], e, tx) {
                            show(&states);
                        }
                        if self.budget_usd.is_some_and(|b| self.total_cost >= b) {
                            break;
                        }
                    }
                    Some((n, end)) = running.next() => {
                        match (end, failed[n].take()) {
                            (Err(e), _) => states[n].end(false, format!("{e:#}")),
                            (Ok(_), Some(why)) => states[n].end(false, why),
                            (Ok(report), None) if report.is_empty() => states[n].end(true, "No report.".into()),
                            (Ok(report), None) => states[n].end(true, report),
                        }
                        show(&states);
                    }
                    else => break,
                }
            }
        }
        for s in states.iter_mut().filter(|s| s.done.is_none()) {
            s.end(false, "Stopped before the end: the budget is used up.".into());
        }
        show(&states);

        let ok = states.iter().filter(|s| s.done == Some(true)).count();
        let reports = states.iter().map(|s| {
            let files: Vec<&str> = s.files().into_iter().map(|f| f.0).collect();
            let changed = if files.is_empty() { "none".into() } else { files.join(", ") };
            let state = if s.done == Some(true) { "done" } else { "FAILED" };
            format!("## {} · {state}\nChanged files: {changed}\n\n{}", s.name, truncate(s.report.clone(), MAX_REPORT_CHARS))
        });
        let content = reports.collect::<Vec<_>>().join("\n\n");
        ToolOutput { is_error: ok == 0, ..ToolOutput::ok(content, format!("{ok}/{} done", states.len())) }
    }

    /// Takes over what a teammate reports while it works. Returns whether
    /// its state looks different now.
    fn follow(&mut self, s: &mut MateState, e: AgentEvent, tx: &UnboundedSender<AgentEvent>) -> bool {
        let was_paused = std::mem::take(&mut s.paused);
        match e {
            AgentEvent::ToolStreaming { name } => s.now = Some((name, String::new())),
            AgentEvent::ToolStart { name, summary, .. } => {
                s.calls += 1;
                s.now = Some((name, summary));
            }
            AgentEvent::ToolEnd { diff, .. } => {
                if let (Some((_, path)), Some(d)) = (s.now.take(), diff) {
                    s.edits.push((path, d));
                }
            }
            AgentEvent::Waiting { .. } => s.paused = true,
            AgentEvent::Usage { model, turn, cost_usd, .. } => {
                s.tokens += turn.context_tokens();
                s.cost += cost_usd;
                self.total_usage.add(&turn);
                self.total_cost += cost_usd;
                // The context shown stays that of the lead.
                let _ = tx.send(AgentEvent::Usage { model, turn, cost_usd, total_cost_usd: self.total_cost, context_tokens: self.context_tokens });
            }
            AgentEvent::Permission(p) => {
                let _ = tx.send(AgentEvent::Permission(p));
                return was_paused;
            }
            // Who got the query, and the links that Google wants shown.
            AgentEvent::Notice(_) | AgentEvent::Warning(_) if s.now.as_ref().is_some_and(|n| n.0 == "web_search") => {
                let _ = tx.send(e);
                return was_paused;
            }
            _ => return was_paused,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{Decision, PermissionMode};
    use async_trait::async_trait;
    use nyxar_providers::{ChatRequest, ChatResponse, ModelInfo, Provider, StopReason, StreamEvent, Usage};
    use std::time::Duration;

    /// Answers every request with the next step of its script. A step may
    /// wait at a barrier until the others have got there too.
    struct Actor {
        steps: Mutex<Vec<Vec<Value>>>,
        seen: Mutex<Vec<ChatRequest>>,
        meet: Option<Arc<tokio::sync::Barrier>>,
    }

    impl Actor {
        fn new(meet: Option<&Arc<tokio::sync::Barrier>>, steps: Vec<Vec<Value>>) -> Arc<Self> {
            Arc::new(Self { steps: Mutex::new(steps), seen: Mutex::default(), meet: meet.cloned() })
        }
    }

    #[async_trait]
    impl Provider for Actor {
        fn id(&self) -> &str {
            "test"
        }
        async fn chat(&self, req: &ChatRequest, _events: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
            self.seen.lock().unwrap().push(req.clone());
            if let Some(b) = &self.meet {
                b.wait().await;
            }
            let mut steps = self.steps.lock().unwrap();
            anyhow::ensure!(!steps.is_empty(), "test returned 400: out of steps");
            let content = steps.remove(0);
            let calls = content.iter().any(|b| b["type"] == "tool_use");
            Ok(ChatResponse {
                content,
                stop_reason: if calls { StopReason::ToolUse } else { StopReason::EndTurn },
                usage: Usage { input_tokens: 1000, ..Default::default() },
                model: "claude-opus-5-5".into(),
            })
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>> {
            Ok(vec![])
        }
    }

    fn call(name: &str, input: Value) -> Vec<Value> {
        vec![json!({"type": "tool_use", "id": format!("{name}-1"), "name": name, "input": input})]
    }

    fn say(text: &str) -> Vec<Value> {
        vec![json!({"type": "text", "text": text})]
    }

    fn write(path: &str, content: &str) -> Vec<Value> {
        call("write_file", json!({"path": path, "content": content}))
    }

    fn hand_out(tasks: &[(&str, &str)]) -> Vec<Value> {
        let tasks: Vec<Value> = tasks.iter().map(|(m, p)| json!({"member": m, "description": *p, "prompt": *p})).collect();
        call(TEAM_TOOL, json!({"tasks": tasks}))
    }

    fn mate(actor: &Arc<Actor>, model: &str) -> Mate {
        Mate { provider: actor.clone(), provider_id: "test".into(), model: model.into() }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("nyxar-team-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn read(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.0.join(name)).ok()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn lead(dir: &Folder, steps: Vec<Vec<Value>>) -> (Agent, Arc<Actor>) {
        let actor = Actor::new(None, steps);
        let a = Agent::new(actor.clone(), "test", "claude-opus-5-5", dir.0.clone());
        a.mode.set(PermissionMode::AcceptEdits);
        (a, actor)
    }

    async fn run(a: &mut Agent, mates: Vec<Mate>) -> Vec<AgentEvent> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        // Parts that wait for each other would hang if they ran in turn.
        tokio::time::timeout(Duration::from_secs(20), a.run_with_team(user_text("/team go"), mates, tx)).await.expect("the team hangs");
        let mut out = Vec::new();
        while let Ok(e) = rx.try_recv() {
            out.push(e);
        }
        out
    }

    fn last_states(events: &[AgentEvent]) -> Vec<MateState> {
        events.iter().rev().find_map(|e| if let AgentEvent::Team { mates, .. } = e { Some(mates.clone()) } else { None }).unwrap()
    }

    fn result(a: &Agent, message: usize) -> String {
        a.messages[message]["content"][0]["content"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn teammates_work_at_the_same_time_and_rewind_takes_it_all_back() {
        let dir = Folder::new("together");
        std::fs::write(dir.0.join("a.txt"), "old\n").unwrap();
        let meet = Arc::new(tokio::sync::Barrier::new(2));
        let one = Actor::new(Some(&meet), vec![write("a.txt", "one\n"), say("wrote a")]);
        let two = Actor::new(Some(&meet), vec![write("b.txt", "two\n"), say("wrote b")]);
        let (mut a, boss) = lead(&dir, vec![hand_out(&[("one", "do a"), ("two", "do b")]), say("all done")]);
        let events = run(&mut a, vec![mate(&one, "x/one"), mate(&two, "two")]).await;

        assert_eq!((dir.read("a.txt").as_deref(), dir.read("b.txt").as_deref()), (Some("one\n"), Some("two\n")));
        let report = result(&a, 2);
        assert!(report.contains("## one · done\nChanged files: a.txt\n\nwrote a"), "{report}");
        assert!(report.contains("## two · done\nChanged files: b.txt\n\nwrote b"), "{report}");
        let states = last_states(&events);
        assert_eq!(states[0].files(), [("a.txt", 1, 1)]);
        assert_eq!((states[1].calls, states[1].tokens, states[1].done), (1, 2000, Some(true)));

        // Only the lead's messages are the conversation; everybody's cost counts.
        assert_eq!(events.iter().filter(|e| matches!(e, AgentEvent::Message(_))).count(), a.messages.len());
        assert_eq!(a.total_usage.input_tokens, 6000);
        assert_eq!(a.context_tokens, 1000);
        assert!(matches!(events.last(), Some(AgentEvent::Done)));

        // The lead can call the team, the teammates cannot call further ones.
        let tools = |actor: &Actor| actor.seen.lock().unwrap()[0].tools.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        assert!(tools(&boss).contains(&TEAM_TOOL.to_string()));
        assert!(!tools(&one).iter().any(|t| t == TEAM_TOOL || t == "todo_write"));
        assert!(boss.seen.lock().unwrap()[0].system.contains("one, two"));
        assert!(one.seen.lock().unwrap()[0].system.contains("You are one"));
        assert!(a.team_spec().is_none());

        let (tx, _rx) = mpsc::unbounded_channel();
        a.rewind(0, &tx).unwrap();
        assert_eq!((dir.read("a.txt").as_deref(), dir.read("b.txt")), (Some("old\n"), None));
    }

    #[tokio::test]
    async fn a_file_belongs_to_the_one_who_changes_it_first() {
        let dir = Folder::new("claims");
        let meet = Arc::new(tokio::sync::Barrier::new(2));
        let one = Actor::new(Some(&meet), vec![write("same.txt", "x\n"), say("ok")]);
        let two = Actor::new(Some(&meet), vec![write("./sub/../same.txt", "x\n"), say("ok")]);
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        let again = Actor::new(None, vec![]);
        let (mut a, _) = lead(&dir, vec![hand_out(&[("one", "w"), ("two", "w")]), say("end")]);
        let events = run(&mut a, vec![mate(&one, "one"), mate(&two, "two"), mate(&again, "idle")]).await;
        let edits: usize = last_states(&events).iter().map(|s| s.edits.len()).sum();
        assert_eq!(edits, 1);
        let refused = |x: &Actor| x.seen.lock().unwrap()[1].messages[2].to_string().contains("is changing this file");
        assert!(refused(&one) != refused(&two));
        assert!(again.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn one_answer_for_the_session_is_enough_for_all() {
        let dir = Folder::new("ask");
        let meet = Arc::new(tokio::sync::Barrier::new(2));
        let fetch = |n: u32| call("bash", json!({"command": format!("git status {}", "-s ".repeat(n as usize))}));
        let one = Actor::new(Some(&meet), vec![fetch(1), say("ok")]);
        let two = Actor::new(Some(&meet), vec![fetch(2), say("ok")]);
        let (mut a, _) = lead(&dir, vec![hand_out(&[("one", "w"), ("two", "w")]), say("end")]);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let user = tokio::spawn(async move {
            let mut asked = Vec::new();
            while let Some(e) = rx.recv().await {
                if let AgentEvent::Permission(p) = e {
                    asked.push(p.who.clone().unwrap());
                    // The second one must not ask while the first waits.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    assert!(!matches!(rx.try_recv(), Ok(AgentEvent::Permission(_))));
                    let _ = p.reply.send(Decision::AllowSession);
                }
            }
            asked
        });
        a.run_with_team(user_text("/team go"), vec![mate(&one, "one"), mate(&two, "two")], tx).await;
        let asked = user.await.unwrap();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(a.rules.lock().unwrap().commands.contains("git status"));
    }

    #[tokio::test]
    async fn a_failure_stays_with_its_teammate() {
        let dir = Folder::new("failure");
        let good = Actor::new(None, vec![say("fine"), say("again")]);
        let bad = Actor::new(None, vec![]);
        let steps = vec![
            hand_out(&[("nobody", "w")]),
            hand_out(&[("good", "w"), ("good", "w")]),
            hand_out(&[("good", "w"), ("bad", "w")]),
            hand_out(&[("good", "more")]),
            say("end"),
        ];
        let (mut a, _) = lead(&dir, steps);
        let events = run(&mut a, vec![mate(&good, "good"), mate(&bad, "bad")]).await;
        assert!(result(&a, 2).contains("no teammate nobody"));
        assert!(result(&a, 4).contains("two tasks"));
        let mixed = result(&a, 6);
        assert!(mixed.contains("## good · done") && mixed.contains("## bad · FAILED") && mixed.contains("out of steps"), "{mixed}");
        assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error(_))));
        // The second task goes on in the same conversation.
        assert_eq!(good.seen.lock().unwrap()[1].messages.len(), 3);
    }

    #[tokio::test]
    async fn plan_mode_and_budget_hold_for_everyone() {
        let dir = Folder::new("limits");
        let one = Actor::new(None, vec![write("a.txt", "x\n"), say("could not")]);
        let (mut a, _) = lead(&dir, vec![hand_out(&[("one", "w")]), say("end")]);
        a.mode.set(PermissionMode::Plan);
        run(&mut a, vec![mate(&one, "one")]).await;
        assert_eq!(dir.read("a.txt"), None);

        // Each reply costs 0.4 cents: the lead's and the first one of the mate use it up.
        let one = Actor::new(None, vec![write("a.txt", "x\n"), write("b.txt", "x\n"), say("done")]);
        let (mut a, boss) = lead(&dir, vec![hand_out(&[("one", "w")]), say("end")]);
        a.budget_usd = Some(0.007);
        let events = run(&mut a, vec![mate(&one, "one")]).await;
        assert_eq!(last_states(&events)[0].done, Some(false));
        assert_eq!(boss.seen.lock().unwrap().len(), 1);
        assert_eq!(dir.read("b.txt"), None);
    }

    /// Answers by what it is asked, since sub-agents share one provider.
    struct Boss(Mutex<Vec<ChatRequest>>, tokio::sync::Barrier);

    #[async_trait]
    impl Provider for Boss {
        fn id(&self) -> &str {
            "test"
        }
        async fn chat(&self, req: &ChatRequest, _events: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
            self.0.lock().unwrap().push(req.clone());
            let first = req.messages[0]["content"][0]["text"].as_str().unwrap().to_string();
            let content = match (first.as_str(), req.messages.len()) {
                ("go", 1) => call(
                    AGENTS_TOOL,
                    json!({"tasks": [
                        {"name": "maker", "description": "make a", "prompt": "make", "edits": true},
                        {"name": "maker", "description": "look", "prompt": "peek", "edits": false}
                    ]}),
                ),
                ("go", _) => say("all done"),
                (_, 1) => {
                    // Both are here at once, or neither gets on.
                    self.1.wait().await;
                    write(&format!("{first}.txt"), "x\n")
                }
                _ => say(&format!("report of {first}")),
            };
            let stop_reason = if content[0]["type"] == "tool_use" { StopReason::ToolUse } else { StopReason::EndTurn };
            Ok(ChatResponse { content, stop_reason, usage: Usage { input_tokens: 1000, ..Default::default() }, model: "claude-opus-5-5".into() })
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>> {
            Ok(vec![])
        }
    }

    #[tokio::test]
    async fn sub_agents_work_at_the_same_time_and_only_the_allowed_ones_change_files() {
        let dir = Folder::new("sub");
        let boss = Arc::new(Boss(Mutex::default(), tokio::sync::Barrier::new(2)));
        let mut a = Agent::new(boss.clone(), "test", "claude-opus-5-5", dir.0.clone());
        a.mode.set(PermissionMode::AcceptEdits);
        let (tx, mut rx) = mpsc::unbounded_channel();
        tokio::time::timeout(Duration::from_secs(20), a.run(user_text("go"), tx)).await.expect("they hang");
        let mut events = Vec::new();
        while let Ok(e) = rx.try_recv() {
            events.push(e);
        }
        let states = last_states(&events);
        assert!(states.iter().all(|s| s.sub && s.done == Some(true)));
        assert_eq!((states[0].name.as_str(), states[1].name.as_str()), ("maker", "maker 2"));
        assert_eq!((dir.read("make.txt").as_deref(), dir.read("peek.txt")), (Some("x\n"), None));
        let report = result(&a, 2);
        assert!(report.contains("Changed files: make.txt\n\nreport of make") && report.contains("report of peek"), "{report}");
        // Their work counts, and they start no further ones.
        assert_eq!(a.total_usage.input_tokens, 6000);
        for r in boss.0.lock().unwrap().iter() {
            let has = |n: &str| r.tools.iter().any(|t| t.name == n);
            let looks = r.system.contains("You only look");
            assert_eq!(has(AGENTS_TOOL), !r.system.contains("You are the sub-agent"));
            assert_eq!(has("write_file") && has("bash"), !looks);
        }
        let (tx, _rx) = mpsc::unbounded_channel();
        a.rewind(0, &tx).unwrap();
        assert_eq!(dir.read("make.txt"), None);
    }

    #[tokio::test]
    async fn ultracode_thinks_most_and_shares_the_work() {
        let dir = Folder::new("ultra");
        let boss = Arc::new(Boss(Mutex::default(), tokio::sync::Barrier::new(2)));
        let mut a = Agent::new(boss.clone(), "test", "claude-opus-5-5", dir.0.clone());
        a.mode.set(PermissionMode::AcceptEdits);
        a.effort = ULTRACODE.into();
        let (tx, _rx) = mpsc::unbounded_channel();
        tokio::time::timeout(Duration::from_secs(20), a.run(user_text("go"), tx)).await.expect("they hang");
        for r in boss.0.lock().unwrap().iter() {
            // No provider knows the word.
            assert_eq!(r.effort, "max");
            let lead = !r.system.contains("You are the sub-agent");
            assert_eq!(r.system.contains("# Ultracode"), lead);
            let agents = r.tools.iter().find(|t| t.name == AGENTS_TOOL);
            assert_eq!(agents.map(|t| t.input_schema["properties"]["tasks"]["maxItems"].clone()), lead.then(|| json!(MAX_AGENTS_ULTRA)));
        }
        assert_eq!(boss.0.lock().unwrap().len(), 6);
    }

    #[test]
    fn models_with_one_name_get_their_provider_along() {
        let actor = Actor::new(None, vec![]);
        let mut mates = vec![mate(&actor, "google/gemini"), mate(&actor, "gemini"), mate(&actor, "a/b")];
        mates[1].provider_id = "gemini".into();
        assert_eq!(names(&mates), ["test/google/gemini", "gemini/gemini", "b"]);
    }
}
