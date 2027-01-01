//! OpenAI at the expense of the user's ChatGPT plan, with the sign-in that
//! OpenAI offers to programs that run on the user's computer:
//! <https://developers.openai.com/siwc/token-sharing-open-source>.
//!
//! It takes the Responses API only, without anything stored on the server. An
//! access token lasts an hour; the refresh token that renews it works once.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use futures::StreamExt;
use nyxar_config::Secrets;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::limits::{is_window_known, report_context_window};
use crate::openai::lower_efforts;
use crate::search::{from_responses, responses_body};
use crate::{ChatRequest, ChatResponse, Found, ModelInfo, Provider, SearchRequest, StopReason, StreamEvent, Usage, tool_calls_in};

/// Who signs the user in.
pub const ISSUER: &str = "https://auth.openai.com";
/// What the tokens are for.
pub const RESOURCE: &str = "https://api.openai.com/v1";
/// Where the user sees what is left of the plan and limits each program.
pub const USAGE_PAGE: &str = "https://chatgpt.com/settings/usage";
/// Without this scope the user signed in but did not lend the plan.
pub const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
/// Goes before the names of models that the plan pays for.
pub(crate) const PLAN: &str = "chatgpt/";

/// The block of an answer that keeps what only this API understands, such as
/// the encrypted reasoning. Other providers leave it out.
pub(crate) const ITEMS: &str = "openai_items";
/// The API wants tools in a group.
const TOOLS: &str = "nyxar";

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// A sign-in, as it is kept in the keychain.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    /// The name that OpenAI gave to nyxar for this user.
    pub client_id: String,
    pub subject: String,
    pub email: String,
    pub access_token: String,
    /// Empty when signed out. The name stays for the next sign-in.
    pub refresh_token: String,
    /// In seconds since 1970.
    pub expires_at: u64,
    /// The user signed in but did not lend the plan: ask again next time.
    pub ask_consent: bool,
}

impl Account {
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str::<Self>(text).ok().filter(|a| !a.client_id.is_empty())
    }

    /// The account in the keychain.
    pub fn saved(id: &str) -> Option<Self> {
        Self::parse(&Secrets::get(id, None)?.0)
    }

    pub fn is_signed_in(&self) -> bool {
        !self.refresh_token.is_empty()
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Takes over the answer of the token endpoint.
    pub fn take_tokens(&mut self, v: &Value) -> Result<()> {
        let get = |name: &str| v[name].as_str().filter(|t| !t.is_empty()).map(String::from);
        self.access_token = get("access_token").context("OpenAI sent no access token")?;
        if let Some(t) = get("refresh_token") {
            self.refresh_token = t;
        }
        self.expires_at = now() + v["expires_in"].as_u64().unwrap_or(3600);
        Ok(())
    }

    fn is_fresh(&self, refused: Option<&str>) -> bool {
        self.expires_at > now() + 60 && refused != Some(self.access_token.as_str())
    }
}

fn signed_out() -> anyhow::Error {
    anyhow!("ChatGPT has signed you out. Sign in again with /login.")
}

/// Only one nyxar at a time may renew: the refresh token works once.
fn take_turn() -> Result<std::fs::File> {
    let dir = if cfg!(test) { std::env::temp_dir() } else { nyxar_config::Config::data_dir()? };
    std::fs::create_dir_all(&dir)?;
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("chatgpt.lock"))?;
    file.lock()?;
    Ok(file)
}

/// How many renewals are under way.
static RENEWING: AtomicUsize = AtomicUsize::new(0);

struct Renewing;

impl Renewing {
    fn start() -> Self {
        RENEWING.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Renewing {
    fn drop(&mut self) {
        RENEWING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Call this before nyxar ends: a refresh token that was used but not replaced
/// would sign the user out. Usually there is nothing to wait for.
pub fn finish_renewal() {
    let end = Instant::now() + Duration::from_secs(5);
    while RENEWING.load(Ordering::SeqCst) > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Gets a new access token, or the one that another nyxar got meanwhile.
async fn renew(issuer: String, id: String, own: Account, refused: Option<String>) -> Result<Account> {
    let _turn = tokio::task::spawn_blocking(take_turn).await??;
    let Some(mut account) = Account::saved(&id).filter(Account::is_signed_in) else { return Err(signed_out()) };
    let other = account.client_id != own.client_id || account.access_token != own.access_token;
    if other && account.is_fresh(refused.as_deref()) {
        return Ok(account);
    }
    let form = [("grant_type", "refresh_token"), ("client_id", &account.client_id), ("refresh_token", &account.refresh_token), ("resource", RESOURCE)];
    let resp = reqwest::Client::new().post(format!("{issuer}/api/accounts/oauth/token")).form(&form).timeout(Duration::from_secs(30)).send().await?;
    let status = resp.status();
    let v: Value = serde_json::from_str(&resp.text().await?).unwrap_or_default();
    if status.is_success() {
        account.take_tokens(&v)?;
        Secrets::set(&id, &account.to_text())?;
        return Ok(account);
    }
    let code = v["error"]["code"].as_str().or(v["error"].as_str()).or(v["code"].as_str()).unwrap_or_default();
    let over = ["invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired", "refresh_token_invalidated", "refresh_token_reused"];
    if over.contains(&code) {
        (account.access_token, account.refresh_token) = Default::default();
        Secrets::set(&id, &account.to_text())?;
        return Err(signed_out());
    }
    bail!("the ChatGPT sign-in could not be renewed: auth.openai.com returned {status} {code}")
}

/// Saves a new sign-in and ends the one with another account. If the new one
/// does not work, an old one that does stays. Returns whether it was replaced.
pub async fn sign_in(id: &str, account: &Account, works: bool) -> Result<bool> {
    sign_in_at(ISSUER, id, account, works).await
}

async fn sign_in_at(issuer: &str, id: &str, account: &Account, works: bool) -> Result<bool> {
    let _turn = tokio::task::spawn_blocking(take_turn).await??;
    let old = Account::saved(id).filter(Account::is_signed_in);
    let same = old.as_ref().is_some_and(|o| o.client_id == account.client_id);
    match old {
        Some(old) if same && !account.is_signed_in() => {
            Secrets::set(id, &Account { ask_consent: true, ..old }.to_text())?;
            Ok(false)
        }
        Some(_) if !same && !works => {
            if account.is_signed_in() {
                let _ = revoke(issuer, account).await;
            }
            Ok(false)
        }
        old => {
            Secrets::set(id, &account.to_text())?;
            if let Some(old) = old.filter(|_| !same) {
                let _ = revoke(issuer, &old).await;
            }
            Ok(true)
        }
    }
}

/// Forgets the tokens and ends the sign-in at OpenAI too. Returns whether
/// OpenAI confirmed that.
pub async fn sign_out(id: &str) -> Result<bool> {
    sign_out_at(ISSUER, id).await
}

async fn sign_out_at(issuer: &str, id: &str) -> Result<bool> {
    let _turn = tokio::task::spawn_blocking(take_turn).await??;
    let Some(old) = Account::saved(id) else { return Ok(true) };
    let left = Account { access_token: String::new(), refresh_token: String::new(), ..old.clone() };
    Secrets::set(id, &left.to_text())?;
    Ok(!old.is_signed_in() || revoke(issuer, &old).await.is_ok())
}

async fn revoke(issuer: &str, account: &Account) -> Result<()> {
    let form = [("token", account.refresh_token.as_str()), ("token_type_hint", "refresh_token"), ("client_id", &account.client_id)];
    let sent = reqwest::Client::new().post(format!("{issuer}/api/accounts/oauth/revoke")).form(&form).timeout(Duration::from_secs(10));
    sent.send().await?.error_for_status()?;
    Ok(())
}

pub struct ChatGptProvider {
    id: String,
    base_url: String,
    issuer: String,
    account: tokio::sync::Mutex<Account>,
    http: reqwest::Client,
    /// The effort a model took in place of the one asked for.
    efforts: Mutex<BTreeMap<(String, String), String>>,
    /// Whether summaries of the reasoning are to be had.
    no_summary: AtomicBool,
    asked_models: AtomicBool,
}

impl ChatGptProvider {
    /// `key` is what the sign-in saved.
    pub fn new(id: &str, base_url: &str, key: Option<String>) -> Result<Self> {
        let account = key.as_deref().and_then(Account::parse).filter(Account::is_signed_in).ok_or_else(signed_out)?;
        Ok(Self {
            id: id.into(),
            base_url: base_url.trim_end_matches('/').into(),
            issuer: ISSUER.into(),
            account: tokio::sync::Mutex::new(account),
            http: reqwest::Client::new(),
            efforts: Mutex::default(),
            no_summary: AtomicBool::new(false),
            asked_models: AtomicBool::new(false),
        })
    }

    /// A token that works, also after one was `refused`.
    async fn token(&self, refused: Option<&str>) -> Result<String> {
        let mut own = self.account.lock().await;
        if !own.is_fresh(refused) {
            // A thread and a runtime of its own: if the user stops the turn or
            // leaves nyxar halfway, the new refresh token must still be saved.
            let work = renew(self.issuer.clone(), self.id.clone(), own.clone(), refused.map(String::from));
            let busy = Renewing::start();
            let work = tokio::task::spawn_blocking(move || {
                let _busy = busy;
                tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(work)
            });
            *own = work.await??;
        }
        Ok(own.access_token.clone())
    }

    async fn send_with_token(&self, make: impl Fn() -> reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let token = self.token(None).await?;
        let resp = make().bearer_auth(&token).send().await?;
        if resp.status().as_u16() != 401 {
            return Ok(resp);
        }
        let token = self.token(Some(&token)).await?;
        Ok(make().bearer_auth(token).send().await?)
    }

    /// Follows an answer to its end: the finished items, the text and the last
    /// event.
    async fn read_stream(&self, resp: reqwest::Response, events: &UnboundedSender<StreamEvent>) -> Result<(Vec<Value>, String, Value)> {
        let (mut items, mut text) = (Vec::new(), String::new());
        let mut buf = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                let Some(v) = line.trim().strip_prefix("data:").and_then(|d| serde_json::from_str::<Value>(d).ok()) else { continue };
                let delta = || v["delta"].as_str().unwrap_or_default().to_string();
                match v["type"].as_str().unwrap_or_default() {
                    "response.output_text.delta" => {
                        text += &delta();
                        let _ = events.send(StreamEvent::Text(delta()));
                    }
                    "response.reasoning_summary_text.delta" => drop(events.send(StreamEvent::Thinking(delta()))),
                    "response.reasoning_summary_text.done" => drop(events.send(StreamEvent::Thinking("\n\n".into()))),
                    "response.output_item.added" if v["item"]["type"] == "function_call" => {
                        let name = v["item"]["name"].as_str().unwrap_or_default().to_string();
                        let _ = events.send(StreamEvent::ToolCall { name });
                    }
                    "response.output_item.done" => items.push(v["item"].clone()),
                    "response.completed" | "response.incomplete" => return Ok((items, text, v)),
                    "response.failed" | "error" => {
                        let e = [&v["response"]["error"], &v["error"], &v].into_iter().find(|e| e["code"].is_string() || e["message"].is_string()).unwrap_or(&v);
                        let (code, message) = (e["code"].as_str().unwrap_or_default(), e["message"].as_str().unwrap_or_default());
                        // As a status it says whether to try again.
                        let busy = matches!(code, "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable" | "server_is_overloaded" | "slow_down");
                        let busy = if busy { "returned 503" } else { "stopped" };
                        bail!("{}", explain(code).unwrap_or_else(|| format!("{} {busy}: {code} {message}", self.id)));
                    }
                    _ => {}
                }
            }
        }
        bail!("{}: the answer broke off", self.id)
    }
}

/// The tokens that an answer of the Responses API took.
pub(crate) fn usage_of(u: &Value) -> Usage {
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let cached = n(&u["input_tokens_details"]["cached_tokens"]).min(n(&u["input_tokens"]));
    Usage { input_tokens: n(&u["input_tokens"]) - cached, output_tokens: n(&u["output_tokens"]), cache_read_tokens: cached, cache_write_tokens: 0 }
}

/// What to tell the user about an error with a name of its own.
fn explain(code: &str) -> Option<String> {
    Some(match code {
        "subscription_sharing_usage_limit_exceeded" => format!("The usage limit of your ChatGPT plan is reached. What is left and the limit for nyxar: {USAGE_PAGE}"),
        "subscription_sharing_user_not_eligible" => "This ChatGPT account cannot lend its plan to nyxar: that takes Plus or Pro. With /login you can use an API key or OpenRouter.".into(),
        _ => return None,
    })
}

fn problem(id: &str, status: reqwest::StatusCode, wait: &str, text: &str) -> String {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    explain(v["error"]["code"].as_str().unwrap_or_default()).unwrap_or_else(|| {
        let said = v["error"]["message"].as_str().or(v["detail"].as_str()).unwrap_or(text);
        format!("{id} returned {status}{wait}: {}", said.chars().take(500).collect::<String>())
    })
}

/// Translates canonical messages to the input of the Responses API. What this
/// model answered to this user before goes back as it came.
fn to_input(messages: &[Value], model: &str, client: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for m in messages {
        let blocks: Vec<Value> = match &m["content"] {
            Value::String(s) => vec![json!({"type": "text", "text": s})],
            Value::Array(a) => a.clone(),
            _ => vec![],
        };
        let text = |b: &Value| b["text"].as_str().unwrap_or_default().to_string();
        match m["role"].as_str() {
            Some("assistant") => {
                let calls: Vec<String> = tool_calls_in(&blocks).into_iter().map(|c| c.id).collect();
                let kept = blocks.iter().find(|b| b["type"] == ITEMS && b["model"] == model && b["client"] == client);
                if let Some(items) = kept.and_then(|b| b["items"].as_array()) {
                    let same = items.iter().filter(|i| i["type"] == "function_call").filter_map(|i| i["call_id"].as_str()).eq(calls.iter().map(String::as_str));
                    if same {
                        out.extend(items.iter().cloned());
                        continue;
                    }
                }
                for b in &blocks {
                    match b["type"].as_str() {
                        Some("text") if !text(b).is_empty() => out.push(json!({"role": "assistant", "content": text(b)})),
                        Some("tool_use") => out.push(json!({
                            "type": "function_call", "call_id": b["id"], "namespace": TOOLS, "name": b["name"],
                            "arguments": b["input"].as_str().map_or_else(|| b["input"].to_string(), String::from),
                        })),
                        _ => {}
                    }
                }
            }
            Some("system") => out.push(json!({"role": "developer", "content": blocks.iter().map(text).collect::<String>()})),
            _ => {
                let mut parts = Vec::new();
                for b in &blocks {
                    match b["type"].as_str() {
                        Some("tool_result") => {
                            let said = b["content"].as_str().map_or_else(|| b["content"].to_string(), String::from);
                            out.push(json!({"type": "function_call_output", "call_id": b["tool_use_id"], "output": said}));
                        }
                        Some("text") => parts.push(json!({"type": "input_text", "text": text(b)})),
                        Some("image") => {
                            let (kind, data) = (b["source"]["media_type"].as_str().unwrap_or("image/png"), b["source"]["data"].as_str().unwrap_or_default());
                            parts.push(json!({"type": "input_image", "image_url": format!("data:{kind};base64,{data}")}));
                        }
                        _ => {}
                    }
                }
                if !parts.is_empty() {
                    out.push(json!({"role": "user", "content": parts}));
                }
            }
        }
    }
    out
}

/// Turns the finished items of an answer into canonical blocks.
fn to_content(mut items: Vec<Value>, model: &str, client: &str) -> (Vec<Value>, Option<String>) {
    let (mut content, mut refusal) = (Vec::new(), None);
    for item in &mut items {
        match item["type"].as_str() {
            Some("message") => {
                let mut text = String::new();
                for part in item["content"].as_array().into_iter().flatten() {
                    text += part["text"].as_str().unwrap_or_default();
                    if let Some(r) = part["refusal"].as_str() {
                        refusal = Some(r.to_string());
                    }
                }
                if !text.is_empty() {
                    content.push(json!({"type": "text", "text": text}));
                }
            }
            Some("function_call") => {
                let args = item["arguments"].as_str().unwrap_or_default();
                // Invalid JSON stays a string, so the agent can report it.
                let input = if args.trim().is_empty() { json!({}) } else { serde_json::from_str(args).unwrap_or_else(|_| args.into()) };
                content.push(json!({"type": "tool_use", "id": item["call_id"], "name": item["name"], "input": input}));
            }
            _ => {}
        }
        // Nothing is stored on the server, so it cannot look these up.
        if let Some(i) = item.as_object_mut() {
            i.remove("id");
            i.remove("status");
        }
    }
    if !content.is_empty() {
        content.push(json!({"type": ITEMS, "model": model, "client": client, "items": items}));
    }
    (content, refusal)
}

#[async_trait]
impl Provider for ChatGptProvider {
    fn id(&self) -> &str {
        &self.id
    }

    async fn chat(&self, req: &ChatRequest, events: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
        let client = self.account.lock().await.client_id.clone();
        let mut body = json!({
            "model": req.model,
            "input": to_input(&req.messages, &req.model, &client),
            "store": false,
            "stream": true,
        });
        if !req.system.is_empty() {
            body["instructions"] = json!(req.system);
        }
        if !req.tools.is_empty() {
            let tools = req.tools.iter().map(|t| json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.input_schema, "strict": false}));
            body["tools"] = json!([{
                "type": "namespace", "name": TOOLS, "description": "Tools that work on the user's computer.",
                "tools": tools.collect::<Vec<_>>(),
            }]);
        }

        let asked = (req.model.clone(), req.effort.clone());
        let known = self.efforts.lock().unwrap_or_else(|e| e.into_inner()).get(&asked).cloned();
        let mut efforts = known.as_deref().map_or_else(|| lower_efforts(&req.effort), |e| vec![e]);
        let resp = loop {
            let mut reasoning = json!({});
            if let Some(e) = efforts.first().filter(|e| !e.is_empty()) {
                reasoning["effort"] = json!(e);
            }
            if !self.no_summary.load(Ordering::Relaxed) {
                reasoning["summary"] = json!("auto");
            }
            body["reasoning"] = reasoning;
            let resp = self.send_with_token(|| self.http.post(format!("{}/responses", self.base_url)).json(&body)).await?;
            let status = resp.status();
            if status.is_success() {
                let took = efforts.first().copied().unwrap_or_default().to_string();
                self.efforts.lock().unwrap_or_else(|e| e.into_inner()).insert(asked, took);
                break resp;
            }
            let wait = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());
            let wait = wait.map(|s| format!(" (retry after {s})")).unwrap_or_default();
            let text = resp.text().await.unwrap_or_default();
            let said = text.to_lowercase();
            if status == 400 && said.contains("summary") && !self.no_summary.swap(true, Ordering::Relaxed) {
                continue;
            }
            if status == 400 && said.contains("effort") && efforts.len() > 1 {
                efforts.remove(0);
                continue;
            }
            bail!("{}", problem(&self.id, status, &wait, &text));
        };

        let (items, text, last) = self.read_stream(resp, events).await?;
        let end = &last["response"];

        let (mut content, refusal) = to_content(items, &req.model, &client);
        if !text.is_empty() && !content.iter().any(|b| b["type"] == "text") {
            content.insert(0, json!({"type": "text", "text": text}));
        }
        let why = end["incomplete_details"]["reason"].as_str().unwrap_or_default();
        let stop_reason = match (refusal, why) {
            (Some(r), _) => StopReason::Refusal(r),
            (_, "content_filter") => StopReason::Refusal("content filter".into()),
            (_, "max_output_tokens") => StopReason::MaxTokens,
            _ if last["type"] == "response.incomplete" => StopReason::Other(why.into()),
            _ if !tool_calls_in(&content).is_empty() => StopReason::ToolUse,
            _ => StopReason::EndTurn,
        };
        // The name says that the plan pays.
        Ok(ChatResponse { content, stop_reason, usage: usage_of(&end["usage"]), model: format!("{PLAN}{}", req.model) })
    }

    fn can_search(&self) -> bool {
        true
    }

    async fn search(&self, req: &SearchRequest) -> Result<Found> {
        // Which of the models may search is not known, but the chat has one.
        let model = match req.model.as_str() {
            "" => self.list_models().await?.swap_remove(0).id,
            m => m.to_string(),
        };
        let mut body = responses_body(&model, req);
        body["stream"] = json!(true);
        let resp = loop {
            let resp = self.send_with_token(|| self.http.post(format!("{}/responses", self.base_url)).json(&body)).await?;
            let status = resp.status();
            if status.is_success() {
                break resp;
            }
            let text = resp.text().await.unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or_default();
            let param = v["error"]["param"].as_str().unwrap_or_default().split(['.', '[']).next().unwrap_or_default();
            // A plan may not take all that a key does.
            let extra = ["tool_choice", "include", "reasoning"].contains(&param);
            if status == 400 && extra && body.as_object_mut().and_then(|b| b.remove(param)).is_some() {
                continue;
            }
            bail!("{}", problem(&self.id, status, "", &text));
        };
        let quiet = tokio::sync::mpsc::unbounded_channel().0;
        let (items, _, last) = self.read_stream(resp, &quiet).await?;
        let found = from_responses(&items, &last["response"], &format!("{PLAN}{model}"));
        if found.problem.is_none() && found.searches > 0 {
            return Ok(found);
        }
        let problem = found.problem.clone().unwrap_or_else(|| format!("{model} answered without a web search"));
        req.wasted.lock().unwrap().push(found);
        bail!(problem)
    }

    async fn prepare(&self, model: &str) {
        // The plan may give a model less room than a key does.
        if !is_window_known(model) && !self.asked_models.swap(true, Ordering::Relaxed) {
            let _ = tokio::time::timeout(Duration::from_secs(5), self.list_models()).await;
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let resp = self.send_with_token(|| self.http.get(format!("{}/models", self.base_url))).await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            bail!("{}", problem(&self.id, status, "", &text));
        }
        let v: Value = serde_json::from_str(&text)?;
        let shown = v["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list");
        let models: Vec<ModelInfo> = shown
            .filter_map(|m| {
                let id = m["slug"].as_str()?.to_string();
                let window = m["context_window"].as_u64();
                if let Some(n) = window {
                    report_context_window(&id, n);
                }
                let context = window.map(|n| if n >= 1_000_000 { format!("{}M", n / 1_000_000) } else { format!("{}k", n / 1000) });
                let note = m["display_name"].as_str().unwrap_or_default().to_string();
                Some(ModelInfo { id, provider: self.id.clone(), note, context: context.unwrap_or_default(), tier: "plan".into() })
            })
            .collect();
        if models.is_empty() {
            bail!("ChatGPT offers this account no models");
        }
        Ok(models)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Keys go to memory from here on, not to the keychain of this computer.
    fn mock_keychain() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // The first use of the keychain picks the real one, so it comes first.
            let _ = Secrets::get("nyxar-test", None);
            keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
        });
    }

    pub(crate) type Seen = Arc<Mutex<Vec<(String, String)>>>;

    /// A server that answers with what `reply` makes of the head and the body.
    pub(crate) async fn server(reply: impl Fn(&str, &str) -> (u16, String) + Send + 'static) -> (String, Seen) {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let seen = Seen::default();
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = server.accept().await {
                let mut raw = Vec::new();
                let (head, body) = loop {
                    let mut buf = [0; 4096];
                    let n = s.read(&mut buf).await.unwrap();
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let len = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                    if body.len() >= len || n == 0 {
                        break (head.to_string(), body.to_string());
                    }
                };
                log.lock().unwrap().push((head.clone(), body.clone()));
                let (status, text) = reply(&head, &body);
                let _ = s.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).as_bytes()).await;
            }
        });
        (url, seen)
    }

    fn provider(id: &str, url: &str, expires_at: u64) -> ChatGptProvider {
        mock_keychain();
        let account = Account { client_id: "oaiapp_1".into(), access_token: "old".into(), refresh_token: "r1".into(), expires_at, ..Default::default() };
        Secrets::set(id, &account.to_text()).unwrap();
        let mut p = ChatGptProvider::new(id, url, Some(account.to_text())).unwrap();
        p.issuer = url.into();
        p
    }

    fn request(messages: Vec<Value>) -> ChatRequest {
        let tools = vec![crate::ToolSpec { name: "read_file".into(), description: "Reads".into(), input_schema: json!({"type": "object"}) }];
        ChatRequest { model: "gpt-x".into(), system: "Be brief.".into(), messages, tools, max_tokens: 100, effort: "max".into(), temperature: Some(0.5) }
    }

    fn sse(events: &[Value]) -> String {
        events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap())).collect()
    }

    #[tokio::test]
    async fn the_plan_pays_for_searches() {
        let (url, seen) = server(|_, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            if v.get("include").is_some() {
                return (400, json!({"error": {"code": "subscription_sharing_unsupported_capability", "param": "include[0]", "message": "no"}}).to_string());
            }
            (200, sse(&[
                json!({"type": "response.output_item.done", "item": {"type": "web_search_call", "status": "completed", "action": {"type": "search", "query": "q"}}}),
                json!({"type": "response.output_item.done", "item": {"type": "message", "content": [{"type": "output_text", "text": "seven", "annotations": [{"type": "url_citation", "title": "A", "url": "https://a.example/"}]}]}}),
                json!({"type": "response.completed", "response": {"usage": {"input_tokens": 10, "output_tokens": 2}}}),
            ]))
        })
        .await;
        let p = provider("nyxar-test-search", &url, now() + 3600);
        let f = p.search(&SearchRequest { model: "gpt-x".into(), system: "Search.".into(), query: "q".into(), ..Default::default() }).await.unwrap();
        assert_eq!((f.text.as_str(), f.fee, f.model.as_str(), f.sources.len()), ("seven", 0.0, "chatgpt/gpt-x", 1));
        let last: Value = serde_json::from_str(&seen.lock().unwrap().last().unwrap().1).unwrap();
        assert_eq!((&last["stream"], &last["store"], &last["tools"][0]["type"]), (&json!(true), &json!(false), &json!("web_search")));
    }

    #[tokio::test]
    async fn a_tool_round_trip_keeps_the_reasoning() {
        let (url, seen) = server(|_, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            if v["reasoning"]["effort"] == "max" {
                return (400, json!({"error": {"code": "unsupported_value", "message": "Unsupported value for reasoning.effort"}}).to_string());
            }
            (200, sse(&[
                json!({"type": "response.reasoning_summary_text.delta", "delta": "hm"}),
                json!({"type": "response.output_item.done", "item": {"type": "reasoning", "id": "rs_1", "encrypted_content": "secret", "summary": []}}),
                json!({"type": "response.output_text.delta", "delta": "Смотрю"}),
                json!({"type": "response.output_item.done", "item": {"type": "message", "id": "m_1", "status": "completed", "role": "assistant", "phase": "commentary", "content": [{"type": "output_text", "text": "Смотрю"}]}}),
                json!({"type": "response.output_item.added", "item": {"type": "function_call", "name": "read_file"}}),
                json!({"type": "response.output_item.done", "item": {"type": "function_call", "id": "fc_1", "call_id": "c1", "namespace": "nyxar", "name": "read_file", "arguments": "{\"path\":\"a\"}"}}),
                json!({"type": "response.completed", "response": {"usage": {"input_tokens": 100, "output_tokens": 7, "input_tokens_details": {"cached_tokens": 80}}}}),
            ]))
        })
        .await;
        let p = provider("round", &url, now() + 3000);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let ask = crate::user_text("hi");
        let r = p.chat(&request(vec![ask.clone()]), &tx).await.unwrap();
        assert_eq!((r.text().as_str(), &r.stop_reason, r.model.as_str()), ("Смотрю", &StopReason::ToolUse, "chatgpt/gpt-x"));
        assert_eq!((r.usage.input_tokens, r.usage.cache_read_tokens, r.usage.output_tokens), (20, 80, 7));
        assert_eq!(r.tool_calls()[0].input["path"], "a");
        assert_eq!(crate::price_per_mtok(&r.model), Some((0.0, 0.0)));
        let mut told = Vec::new();
        while let Ok(e) = rx.try_recv() {
            told.push(format!("{e:?}"));
        }
        assert!(told.iter().any(|t| t.contains("Thinking(\"hm\")")) && told.iter().any(|t| t.contains("ToolCall")), "{told:?}");

        let history = vec![ask, r.to_message(), json!({"role": "user", "content": [crate::tool_result_block("c1", "fn main(){}", false)]})];
        p.chat(&request(history.clone()), &tx).await.unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen[0].0.to_lowercase().contains("authorization: bearer old") && seen[0].0.starts_with("POST /responses "));
        let body = |i: usize| serde_json::from_str::<Value>(&seen[i].1).unwrap();
        // The first try showed which effort the model takes; the next knows it.
        assert_eq!(seen.len(), 3);
        assert_eq!(body(2)["reasoning"]["effort"], "xhigh");
        assert!(body(2)["store"] == false && body(2)["stream"] == true && body(2)["instructions"] == "Be brief.");
        assert!(body(2).get("max_output_tokens").is_none() && body(2).get("temperature").is_none());
        assert_eq!(body(2)["tools"][0]["type"], "namespace");
        assert_eq!(body(2)["tools"][0]["tools"][0]["name"], "read_file");
        let input = body(2)["input"].clone();
        assert_eq!(input[1], json!({"type": "reasoning", "encrypted_content": "secret", "summary": []}));
        assert_eq!(input[2]["phase"], "commentary");
        assert_eq!((&input[3]["call_id"], &input[3]["namespace"]), (&json!("c1"), &json!("nyxar")));
        assert_eq!(input[4], json!({"type": "function_call_output", "call_id": "c1", "output": "fn main(){}"}));

        // Another model or account gets the words and the call, not the secret.
        let other = to_input(&history, "gpt-y", "oaiapp_1");
        assert_eq!(other[1], json!({"role": "assistant", "content": "Смотрю"}));
        assert_eq!((other[2]["type"].as_str(), other[2]["arguments"].as_str(), other.len()), (Some("function_call"), Some("{\"path\":\"a\"}"), 4));
        assert_eq!(to_input(&history, "gpt-x", "oaiapp_2"), other);
    }

    #[tokio::test]
    async fn an_old_token_is_renewed_once_for_everyone() {
        let (url, seen) = server(|head, body| {
            if head.starts_with("POST /api/accounts/oauth/token") {
                assert!(body.contains("grant_type=refresh_token") && body.contains("client_id=oaiapp_1") && body.contains("refresh_token=r1") && body.contains("resource=https%3A%2F%2Fapi.openai.com%2Fv1"), "{body}");
                return (200, json!({"access_token": "new", "refresh_token": "r2", "expires_in": 3600}).to_string());
            }
            if !head.to_lowercase().contains("bearer new") {
                return (401, json!({"detail": "no"}).to_string());
            }
            (200, json!({"models": [{"slug": "gpt-x", "display_name": "GPT X", "visibility": "list"}, {"slug": "hidden", "visibility": "hide"}]}).to_string())
        })
        .await;
        // Two sessions with the same sign-in: one is past its hour, for the
        // other the server says so.
        let (a, b) = (provider("renew", &url, 0), provider("renew", &url, now() + 3000));
        let (x, y) = tokio::join!(a.list_models(), b.list_models());
        assert_eq!((x.unwrap()[0].id.as_str(), y.unwrap().len()), ("gpt-x", 1));
        let renewed = seen.lock().unwrap().iter().filter(|(h, _)| h.contains("oauth/token")).count();
        let saved = Account::saved("renew").unwrap();
        assert_eq!((renewed, saved.access_token.as_str(), saved.refresh_token.as_str(), saved.client_id.as_str()), (1, "new", "r2", "oaiapp_1"));
    }

    #[tokio::test]
    async fn problems_say_what_to_do() {
        let (url, _) = server(|head, body| match body {
            _ if head.contains("oauth/token") => (400, json!({"error": "invalid_grant"}).to_string()),
            b if b.contains("spent") => (429, json!({"error": {"code": "subscription_sharing_usage_limit_exceeded", "message": "x"}}).to_string()),
            b if b.contains("later") => (200, sse(&[json!({"type": "response.failed", "response": {"error": {"code": "subscription_sharing_usage_unavailable", "message": "x"}}})])),
            b if b.contains("half") => (200, sse(&[json!({"type": "response.output_text.delta", "delta": "Hal"})])),
            b if b.contains("long") => (200, sse(&[
                json!({"type": "response.output_text.delta", "delta": "Hal"}),
                json!({"type": "response.incomplete", "response": {"incomplete_details": {"reason": "max_output_tokens"}}}),
            ])),
            _ => (403, json!({"detail": "Region"}).to_string()),
        })
        .await;
        let p = provider("problems", &url, now() + 3000);
        let tx = tokio::sync::mpsc::unbounded_channel().0;
        let mut said = Vec::new();
        for word in ["spent", "later", "half", "other"] {
            said.push(p.chat(&request(vec![crate::user_text(word)]), &tx).await.unwrap_err().to_string());
        }
        assert!(said[0].contains(USAGE_PAGE) && crate::is_limit(&said[0]) && !crate::is_temporary(&said[0]), "{said:?}");
        assert!(crate::is_temporary(&said[1]) && said[2].contains("broke off") && said[3].contains("403") && said[3].contains("Region"), "{said:?}");
        let r = p.chat(&request(vec![crate::user_text("long")]), &tx).await.unwrap();
        assert_eq!((r.text().as_str(), r.stop_reason), ("Hal", StopReason::MaxTokens));

        // The end of the sign-in is remembered, along with whose it was.
        let p = provider("ended", &url, 0);
        let e = p.list_models().await.unwrap_err().to_string();
        let saved = Account::saved("ended").unwrap();
        assert!(e.contains("/login") && !saved.is_signed_in() && saved.client_id == "oaiapp_1", "{e}");
        assert!(ChatGptProvider::new("ended", &url, Some(saved.to_text())).is_err());
    }

    #[tokio::test]
    async fn signing_out_keeps_the_name_for_the_next_time() {
        let (url, seen) = server(|_, body| (if body.contains("token=r1") { 200 } else { 500 }, String::new())).await;
        provider("out", &url, now() + 3000);
        assert!(sign_out_at(&url, "out").await.unwrap());
        let left = Account::saved("out").unwrap();
        assert!(!left.is_signed_in() && left.access_token.is_empty() && left.client_id == "oaiapp_1");
        assert!(seen.lock().unwrap()[0].0.starts_with("POST /api/accounts/oauth/revoke ") && seen.lock().unwrap()[0].1.contains("client_id=oaiapp_1"));
        // There is nothing left to end.
        assert!(sign_out_at(&url, "out").await.unwrap() && seen.lock().unwrap().len() == 1);

        assert!(sign_in_at(&url, "out", &Account { refresh_token: "r9".into(), ..left }, true).await.unwrap());
        assert!(Account::saved("out").unwrap().is_signed_in() && !sign_out_at(&url, "out").await.unwrap());
        assert!(!Account::saved("out").unwrap().is_signed_in());
    }

    #[tokio::test]
    async fn an_account_that_does_not_work_leaves_the_old_one_alone() {
        let (url, seen) = server(|_, _| (200, String::new())).await;
        provider("two", &url, now() + 3000);
        let other = |refresh: &str| Account { client_id: "oaiapp_2".into(), refresh_token: refresh.into(), ..Default::default() };
        let revoked = || seen.lock().unwrap().iter().map(|(_, body)| body.split('&').next().unwrap().to_string()).collect::<Vec<_>>();
        // Without the plan, and with one that is not good enough.
        assert!(!sign_in_at(&url, "two", &other(""), false).await.unwrap() && revoked().is_empty());
        assert!(!sign_in_at(&url, "two", &other("r7"), false).await.unwrap());
        // The same account without the plan keeps its tokens and asks next time.
        let same = Account { client_id: "oaiapp_1".into(), ask_consent: true, ..Default::default() };
        assert!(!sign_in_at(&url, "two", &same, false).await.unwrap());
        let kept = Account::saved("two").unwrap();
        assert_eq!((kept.client_id.as_str(), kept.refresh_token.as_str(), kept.ask_consent), ("oaiapp_1", "r1", true));
        assert_eq!(revoked(), ["token=r7"]);

        assert!(sign_in_at(&url, "two", &other("r8"), true).await.unwrap());
        assert_eq!(Account::saved("two").unwrap().client_id, "oaiapp_2");
        assert_eq!(revoked(), ["token=r7", "token=r1"]);
        // With nothing to lose, what came is kept for the next try.
        Secrets::delete("two").unwrap();
        assert!(sign_in_at(&url, "two", &other(""), false).await.unwrap());
        assert_eq!(Account::saved("two").unwrap().client_id, "oaiapp_2");
    }

    #[tokio::test]
    async fn a_renewal_ends_even_if_nobody_waits_for_it() {
        let (url, _) = server(|_, _| {
            std::thread::sleep(Duration::from_millis(300));
            (200, json!({"access_token": "new", "refresh_token": "r2"}).to_string())
        })
        .await;
        let p = Arc::new(provider("left", &url, 0));
        let q = p.clone();
        let turn = tokio::spawn(async move { q.token(None).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        turn.abort();
        let _ = turn.await;
        tokio::task::spawn_blocking(finish_renewal).await.unwrap();
        assert_eq!(Account::saved("left").unwrap().refresh_token, "r2");
        assert_eq!(p.token(None).await.unwrap(), "new");
    }

    #[tokio::test]
    async fn the_room_of_a_model_is_known_before_the_first_turn() {
        let (url, seen) = server(|_, _| (200, json!({"models": [{"slug": "gpt-roomy", "visibility": "list", "context_window": 272_000}]}).to_string())).await;
        let p = provider("room", &url, now() + 3000);
        for model in ["gpt-roomy", "gpt-roomy", "gpt-unlisted"] {
            p.prepare(model).await;
        }
        assert_eq!((crate::context_window("chatgpt", "gpt-roomy"), seen.lock().unwrap().len()), (272_000, 1));
    }
}
