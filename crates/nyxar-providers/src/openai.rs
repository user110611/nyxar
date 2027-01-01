//! Any OpenAI-compatible `/chat/completions` endpoint: OpenAI, Gemini,
//! OpenRouter, Ollama, LM Studio, vLLM and others.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::limits::{is_limit, is_window_known, learn_context_window, report_answer_limit, report_context_window, room_for_answer};
use crate::search::{from_gemini, from_openrouter, from_pages, from_responses, gemini_body, openrouter_body, pages_body, read_json, read_json_from_model, responses_body, try_models};
use crate::{ChatRequest, ChatResponse, Found, ModelInfo, Provider, SearchRequest, StopReason, StreamEvent, Usage};

/// Who searches the web behind an endpoint. Each has a way of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Engine {
    OpenAi,
    Gemini,
    OpenRouter,
    DeepSeek,
    Zai,
}

impl Engine {
    fn of(base_url: &str) -> Option<Self> {
        let url = reqwest::Url::parse(base_url).ok()?;
        Some(match url.host_str()? {
            "api.openai.com" => Self::OpenAi,
            "generativelanguage.googleapis.com" => Self::Gemini,
            "openrouter.ai" => Self::OpenRouter,
            "api.deepseek.com" => Self::DeepSeek,
            "api.z.ai" => Self::Zai,
            _ => return None,
        })
    }
}

pub struct OpenAiProvider {
    id: String,
    base_url: String,
    engine: Option<Engine>,
    api_key: Option<String>,
    fallback_models: Vec<String>,
    http: reqwest::Client,
    /// Models that want `max_completion_tokens` in place of `max_tokens`.
    renamed: Mutex<BTreeSet<String>>,
    /// The effort a model took in place of the one asked for; empty for
    /// models that do not take any.
    efforts: Mutex<BTreeMap<(String, String), String>>,
    /// Whether the server may say how it has loaded a model: a local one that
    /// has not shown yet that it does not know such questions.
    tells_window: AtomicBool,
    /// How often the list of models has been asked for the window, and whether
    /// it ever came.
    asked_models: AtomicUsize,
    listed: AtomicBool,
    /// Models that Ollama does not show as loaded, even when they are.
    unlisted: Mutex<BTreeSet<String>>,
}

/// A server that is down must not hold up every step.
const LIST_TRIES: usize = 3;

/// What a local server says about the window of a model that it has loaded.
#[derive(Debug, PartialEq, Eq)]
enum Loaded {
    With(u64),
    /// The server knows such questions, but has not loaded the model.
    Not,
    /// The same for Ollama, which loads it when asked to.
    NotInOllama,
}

/// Reads the list of running models of Ollama: `/api/ps`.
fn loaded_in_ollama(list: &Value, model: &str) -> Option<Loaded> {
    // Without a tag a name means the latest one.
    let full = if model.rsplit('/').next().is_some_and(|n| n.contains(':')) { model.to_string() } else { format!("{model}:latest") };
    let is_it = |m: &&Value| ["name", "model"].iter().any(|k| m[*k].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&full)));
    let found = list["models"].as_array()?.iter().find(is_it).and_then(|m| m["context_length"].as_u64());
    Some(found.map_or(Loaded::NotInOllama, Loaded::With))
}

/// Reads the list of models of LM Studio: `/api/v1/models`. A model can be
/// loaded more than once; the smallest counts.
fn loaded_in_lm_studio(list: &Value, model: &str) -> Option<Loaded> {
    let copies = |m: &Value| m["loaded_instances"].as_array().cloned().unwrap_or_default();
    let size = |c: &Value| c["config"]["context_length"].as_u64();
    let mut all = Vec::new();
    for m in list["models"].as_array()? {
        let whole = m["key"] == model;
        all.extend(copies(m).iter().filter(|c| whole || c["id"] == model).filter_map(size));
    }
    Some(all.into_iter().min().map_or(Loaded::Not, Loaded::With))
}

/// The efforts to try for the one asked for: services know different levels,
/// and many know none.
pub(crate) fn lower_efforts(asked: &str) -> Vec<&str> {
    let known = ["max", "xhigh", "high"];
    match known.iter().position(|k| *k == asked) {
        Some(at) => known[at..].iter().copied().chain([""]).collect(),
        None if asked.is_empty() => vec![""],
        None => vec![asked, ""],
    }
}

impl OpenAiProvider {
    pub fn new(id: &str, base_url: &str, api_key: Option<String>, models: Vec<String>) -> Self {
        Self {
            id: id.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            engine: Engine::of(base_url),
            api_key,
            fallback_models: models,
            http: reqwest::Client::new(),
            renamed: Mutex::default(),
            efforts: Mutex::default(),
            // Services on the internet are reached over https.
            tells_window: AtomicBool::new(base_url.starts_with("http://")),
            asked_models: AtomicUsize::new(0),
            listed: AtomicBool::new(false),
            unlisted: Mutex::default(),
        }
    }

    /// Asks a local server next to its `/v1`. Nothing when it did not answer.
    async fn ask_server(&self, path: &str) -> Option<Option<Value>> {
        let root = self.base_url.strip_suffix("/v1").unwrap_or(&self.base_url);
        let mut request = self.http.get(format!("{root}{path}")).timeout(std::time::Duration::from_secs(2));
        if let Some(k) = &self.api_key {
            request = request.bearer_auth(k);
        }
        let answer = request.send().await.ok()?;
        if !answer.status().is_success() {
            return Some(None);
        }
        Some(answer.json().await.ok())
    }

    /// A request without a prompt only loads the model. A large one takes its time.
    async fn load_in_ollama(&self, model: &str) {
        let root = self.base_url.strip_suffix("/v1").unwrap_or(&self.base_url);
        let mut request = self.http.post(format!("{root}/api/generate")).json(&json!({"model": model})).timeout(std::time::Duration::from_secs(180));
        if let Some(k) = &self.api_key {
            request = request.bearer_auth(k);
        }
        if let Ok(answer) = request.send().await {
            let _ = answer.bytes().await;
        }
    }

    /// How a local server has loaded a model. Ollama cuts a conversation that
    /// does not fit without a word, so this is the only way to know.
    async fn loaded(&self, model: &str) -> Option<Loaded> {
        if !self.tells_window.load(Ordering::Relaxed) {
            return None;
        }
        let (ollama, lm_studio) = tokio::join!(self.ask_server("/api/ps"), self.ask_server("/api/v1/models"));
        let answered = ollama.is_some() && lm_studio.is_some();
        let said = ollama.flatten().and_then(|v| loaded_in_ollama(&v, model)).or_else(|| lm_studio.flatten().and_then(|v| loaded_in_lm_studio(&v, model)));
        if said.is_none() && answered {
            // Some other server; it will not know it next time either.
            self.tells_window.store(false, Ordering::Relaxed);
        }
        said
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let mut rb = self.http.request(method, format!("{}{}", self.base_url, path));
        if let Some(k) = &self.api_key {
            rb = rb.bearer_auth(k);
        }
        rb.header("X-Title", "nyxar")
    }
}

/// Translates canonical (Messages API) messages to chat-completions messages.
pub(crate) fn to_openai_messages(system: &str, messages: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    if !system.is_empty() {
        out.push(json!({"role": "system", "content": system}));
    }
    for m in messages {
        let role = m["role"].as_str().unwrap_or("user");
        let blocks: Vec<Value> = match &m["content"] {
            Value::String(s) => vec![json!({"type": "text", "text": s})],
            Value::Array(a) => a.clone(),
            _ => vec![],
        };
        match role {
            "assistant" => {
                let text: String = blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("");
                let calls: Vec<Value> = blocks
                    .iter()
                    .filter(|b| b["type"] == "tool_use")
                    .map(|b| {
                        json!({
                            "id": b["id"],
                            "type": "function",
                            "function": {"name": b["name"], "arguments": b["input"].to_string()}
                        })
                    })
                    .collect();
                let mut msg = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { Value::String(text) }});
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                out.push(msg);
            }
            "system" => {
                let text: String = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
                out.push(json!({"role": "system", "content": text}));
            }
            _ => {
                let mut parts: Vec<Value> = Vec::new();
                for b in &blocks {
                    match b["type"].as_str() {
                        Some("tool_result") => {
                            let content = match &b["content"] {
                                Value::String(s) => s.clone(),
                                other => other.to_string(),
                            };
                            out.push(json!({"role": "tool", "tool_call_id": b["tool_use_id"], "content": content}));
                        }
                        Some("text") => parts.push(json!({"type": "text", "text": b["text"]})),
                        Some("image") => {
                            let src = &b["source"];
                            let url = format!(
                                "data:{};base64,{}",
                                src["media_type"].as_str().unwrap_or("image/png"),
                                src["data"].as_str().unwrap_or_default()
                            );
                            parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                        }
                        _ => {}
                    }
                }
                if !parts.is_empty() {
                    let only_text = parts.iter().all(|p| p["type"] == "text");
                    let content = if only_text {
                        Value::String(parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"))
                    } else {
                        Value::Array(parts)
                    };
                    out.push(json!({"role": "user", "content": content}));
                }
            }
        }
    }
    out
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    args: String,
}

#[async_trait]
impl Provider for OpenAiProvider {
    fn id(&self) -> &str {
        &self.id
    }

    async fn prepare(&self, model: &str) {
        // Many services name the window in their list of models. Without it a
        // guess would stand until somebody opens that list.
        if !is_window_known(model) && !self.listed.load(Ordering::Relaxed) && self.asked_models.fetch_add(1, Ordering::Relaxed) < LIST_TRIES {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.list_models()).await;
        }
        let mut now = self.loaded(model).await;
        if now == Some(Loaded::NotInOllama) && !self.unlisted.lock().unwrap_or_else(|e| e.into_inner()).contains(model) {
            // It would load it for the next request anyway. This way its size
            // is known before the conversation goes out.
            self.load_in_ollama(model).await;
            now = self.loaded(model).await;
            if now == Some(Loaded::NotInOllama) {
                // One that runs in the cloud, or that does not exist.
                self.unlisted.lock().unwrap_or_else(|e| e.into_inner()).insert(model.to_string());
            }
        }
        // With a model that is not loaded the last size stays: it will most
        // likely get the same again.
        if let Some(Loaded::With(n)) = now {
            learn_context_window(&self.id, model, n);
        }
    }

    async fn chat(&self, req: &ChatRequest, events: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.input_schema}}))
            .collect();
        let mut body = json!({
            "model": req.model,
            "messages": to_openai_messages(&req.system, &req.messages),
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        if let Some(t) = req.temperature {
            body["temperature"] = json!(t);
        }
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }

        let asked = (req.model.clone(), req.effort.clone());
        let known = self.efforts.lock().unwrap_or_else(|e| e.into_inner()).get(&asked).cloned();
        let mut efforts = match &known {
            Some(e) => vec![e.as_str()],
            None => lower_efforts(&req.effort),
        };

        let resp = loop {
            match efforts.first() {
                Some(e) if !e.is_empty() => body["reasoning_effort"] = json!(e),
                _ => {
                    body.as_object_mut().and_then(|b| b.remove("reasoning_effort"));
                }
            }
            let renamed = self.renamed.lock().unwrap_or_else(|e| e.into_inner()).contains(&req.model);
            let (name, other) = if renamed { ("max_completion_tokens", "max_tokens") } else { ("max_tokens", "max_completion_tokens") };
            body[name] = json!(req.max_tokens);
            if let Some(b) = body.as_object_mut() {
                b.remove(other);
            }
            let resp = self.request(reqwest::Method::POST, "/chat/completions").json(&body).send().await?;
            if resp.status().is_success() {
                if known.is_none() {
                    let took = efforts.first().copied().unwrap_or_default().to_string();
                    self.efforts.lock().unwrap_or_else(|e| e.into_inner()).insert(asked, took);
                }
                break resp;
            }
            let status = resp.status();
            let wait = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());
            let wait = wait.map(|s| format!(" (retry after {s})")).unwrap_or_default();
            let text = resp.text().await.unwrap_or_default();
            // The newer OpenAI models know the field by its new name only.
            if !renamed && status == 400 && text.contains("nsupported parameter") && text.contains("max_completion_tokens") {
                self.renamed.lock().unwrap_or_else(|e| e.into_inner()).insert(req.model.clone());
                continue;
            }
            // The level may be the trouble: a lower one if the answer says so,
            // else none, which shows whether something else is wrong.
            if matches!(status.as_u16(), 400 | 404 | 422) && room_for_answer(&text, &req.model, req.max_tokens).is_none() && !is_limit(&text) && efforts.first().is_some_and(|e| !e.is_empty()) {
                let said = text.to_lowercase();
                if ["reasoning", "effort", "think"].iter().any(|w| said.contains(w)) && efforts.len() > 1 {
                    efforts.remove(0);
                } else {
                    efforts = vec![""];
                }
                continue;
            }
            bail!("{} returned {status}{wait}: {}", self.id, text.chars().take(500).collect::<String>());
        };

        let mut text = String::new();
        let mut calls: BTreeMap<u64, PartialCall> = BTreeMap::new();
        let mut finish = String::new();
        let mut usage = Usage::default();
        let mut model = req.model.clone();
        let mut buf = String::new();
        let mut stream = resp.bytes_stream();

        'outer: while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim().to_string();
                buf.drain(..=pos);
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data == "[DONE]" {
                    break 'outer;
                }
                let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                if let Some(err) = v.get("error") {
                    bail!("{}: {}", self.id, err);
                }
                if let Some(m) = v["model"].as_str() {
                    model = m.to_string();
                }
                if v["usage"].is_object() {
                    usage = usage_of(&v["usage"]);
                }
                let Some(choice) = v["choices"].get(0) else { continue };
                let delta = &choice["delta"];
                if let Some(t) = delta["content"].as_str()
                    && !t.is_empty()
                {
                    text.push_str(t);
                    let _ = events.send(StreamEvent::Text(t.to_string()));
                }
                if let Some(t) = delta["reasoning_content"].as_str().or(delta["reasoning"].as_str())
                    && !t.is_empty()
                {
                    let _ = events.send(StreamEvent::Thinking(t.to_string()));
                }
                if let Some(tc) = delta["tool_calls"].as_array() {
                    for c in tc {
                        let idx = c["index"].as_u64().unwrap_or(0);
                        let entry = calls.entry(idx).or_default();
                        if let Some(id) = c["id"].as_str() {
                            entry.id = id.to_string();
                        }
                        if let Some(n) = c["function"]["name"].as_str() {
                            if entry.name.is_empty() {
                                let _ = events.send(StreamEvent::ToolCall { name: n.to_string() });
                            }
                            entry.name.push_str(n);
                        }
                        if let Some(a) = c["function"]["arguments"].as_str() {
                            entry.args.push_str(a);
                        }
                    }
                }
                if let Some(f) = choice["finish_reason"].as_str() {
                    finish = f.to_string();
                }
            }
        }

        let mut content = Vec::new();
        if !text.is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
        for (i, c) in calls {
            let input: Value = if c.args.trim().is_empty() {
                json!({})
            } else {
                // Keep invalid JSON as a string so the agent can report it.
                serde_json::from_str(&c.args).unwrap_or(Value::String(c.args.clone()))
            };
            let id = if c.id.is_empty() { format!("call_{i}") } else { c.id };
            content.push(json!({"type": "tool_use", "id": id, "name": c.name, "input": input}));
        }
        let has_calls = content.iter().any(|b| b["type"] == "tool_use");
        let stop_reason = match finish.as_str() {
            "tool_calls" | "function_call" => StopReason::ToolUse,
            "length" => StopReason::MaxTokens,
            "content_filter" => StopReason::Refusal("content filter".into()),
            _ if has_calls => StopReason::ToolUse,
            _ => StopReason::EndTurn,
        };
        Ok(ChatResponse { content, stop_reason, usage, model })
    }

    fn can_search(&self) -> bool {
        self.engine.is_some() && self.api_key.is_some()
    }

    async fn search(&self, req: &SearchRequest) -> Result<Found> {
        let Some(engine) = self.engine else { bail!("{} cannot search the web", self.id) };
        // Some searches are not below the address of the chat.
        let beside = |path: &str| Ok::<_, anyhow::Error>(self.http.post(reqwest::Url::parse(&self.base_url)?.join(path)?));
        let key = self.api_key.as_deref().unwrap_or_default();
        let cheap = match engine {
            Engine::OpenAi => "gpt-6-luna",
            Engine::OpenRouter => "openai/gpt-6-luna",
            Engine::Gemini => "gemini-3.5-flash-lite",
            Engine::DeepSeek => {
                let request = beside("/v1/tools/search")?.bearer_auth(key).json(&pages_body(true, &req.query));
                return from_pages(&read_json(&self.id, request).await?, 0.00075);
            }
            Engine::Zai => {
                let request = beside("/api/paas/v4/web_search")?.bearer_auth(key).json(&pages_body(false, &req.query));
                return from_pages(&read_json(&self.id, request).await?, 0.01);
            }
        };
        let ask = |model: String| async move {
            match engine {
                Engine::Gemini => {
                    let path = format!("/v1beta/models/{}:generateContent", model.trim_start_matches("models/"));
                    let request = beside(&path)?.header("x-goog-api-key", key).json(&gemini_body(req));
                    from_gemini(&read_json(&self.id, request).await?, &model)
                }
                Engine::OpenRouter => {
                    let request = |body: &Value| self.request(reqwest::Method::POST, "/chat/completions").json(body);
                    let v = read_json_from_model(&self.id, openrouter_body(&model, req), request).await?;
                    Ok(from_openrouter(&v, &model))
                }
                _ => {
                    let mut body = responses_body(&model, req);
                    // Every one of them has its price.
                    body["max_tool_calls"] = json!(3);
                    let request = |body: &Value| self.request(reqwest::Method::POST, "/responses").json(body);
                    let v = read_json_from_model(&self.id, body, request).await?;
                    let items = v["output"].as_array().map(Vec::as_slice).unwrap_or_default();
                    let mut found = from_responses(items, &v, &model);
                    found.fee = found.searches as f64 * 0.01;
                    Ok(found)
                }
            }
        };
        try_models(Some(cheap), req, ask).await
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let fallback = || {
            self.fallback_models
                .iter()
                .map(|m| ModelInfo {
                    id: m.clone(),
                    provider: self.id.clone(),
                    note: String::new(),
                    context: String::new(),
                    tier: String::new(),
                })
                .collect::<Vec<_>>()
        };
        let resp = match self.request(reqwest::Method::GET, "/models").send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) if !self.fallback_models.is_empty() => {
                let _ = r;
                return Ok(fallback());
            }
            Ok(r) => return Err(anyhow!("{} returned {}", self.id, r.status())),
            Err(_) if !self.fallback_models.is_empty() => return Ok(fallback()),
            Err(e) => return Err(e.into()),
        };
        let v: Value = resp.json().await?;
        self.listed.store(true, Ordering::Relaxed);
        let mut models: Vec<ModelInfo> = v["data"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|m| {
                        let id = m["id"].as_str()?.trim_start_matches("models/").to_string();
                        // OpenRouter, vLLM and LM Studio each have their own name for it.
                        let window = ["context_length", "max_model_len", "max_context_length"].iter().find_map(|k| m[*k].as_u64());
                        if let Some(n) = window {
                            report_context_window(&id, n);
                        }
                        if let Some(n) = m["top_provider"]["max_completion_tokens"].as_u64().or_else(|| m["max_output_length"].as_u64()) {
                            report_answer_limit(&id, n);
                        }
                        let context = match window {
                            Some(n) if n >= 1_000_000 => format!("{}M", n / 1_000_000),
                            Some(n) => format!("{}k", n / 1000),
                            None => String::new(),
                        };
                        Some(ModelInfo { id, provider: self.id.clone(), note: String::new(), context, tier: String::new() })
                    })
                    .collect()
            })
            .unwrap_or_default();
        models.sort_by(|a, b| a.id.cmp(&b.id));
        if models.is_empty() {
            return Ok(fallback());
        }
        Ok(models)
    }
}

/// What an answer used. `prompt_tokens` counts the cached ones too, and those
/// cost less. DeepSeek has its own name for them.
pub(crate) fn usage_of(u: &Value) -> Usage {
    let n = |v: &Value| v.as_u64();
    let prompt = n(&u["prompt_tokens"]).unwrap_or(0);
    let cached = n(&u["prompt_tokens_details"]["cached_tokens"]).or(n(&u["prompt_cache_hit_tokens"])).unwrap_or(0).min(prompt);
    Usage {
        input_tokens: prompt - cached,
        output_tokens: n(&u["completion_tokens"]).unwrap_or(0),
        cache_read_tokens: cached,
        cache_write_tokens: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_input_is_counted_apart() {
        let of = |u: Value| {
            let u = usage_of(&u);
            (u.input_tokens, u.cache_read_tokens, u.output_tokens, u.context_tokens())
        };
        assert_eq!(of(json!({"prompt_tokens": 1000, "completion_tokens": 50, "prompt_tokens_details": {"cached_tokens": 900}})), (100, 900, 50, 1050));
        assert_eq!(of(json!({"prompt_tokens": 1000, "completion_tokens": 50, "prompt_cache_hit_tokens": 640})), (360, 640, 50, 1050));
        assert_eq!(of(json!({"prompt_tokens": 1000, "completion_tokens": 50, "prompt_tokens_details": null})), (1000, 0, 50, 1050));
        assert_eq!(of(json!({"prompt_tokens": 10, "prompt_tokens_details": {"cached_tokens": 99}})), (0, 10, 0, 10));
    }

    #[test]
    fn translates_tool_round_trip() {
        let msgs = vec![
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}]}),
            json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "..."},
                {"type": "tool_use", "id": "c1", "name": "read_file", "input": {"path": "a.rs"}}
            ]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "c1", "content": "fn main(){}"}]}),
        ];
        let out = to_openai_messages("sys", &msgs);
        assert_eq!(out[0]["role"], "system");
        assert_eq!(out[1]["content"], "hi");
        assert_eq!(out[2]["tool_calls"][0]["function"]["name"], "read_file");
        assert_eq!(out[3]["role"], "tool");
        assert_eq!(out[3]["tool_call_id"], "c1");
    }

    #[tokio::test]
    async fn a_local_server_says_how_much_a_model_holds() {
        let ollama = json!({"models": [{"name": "gemma4:latest", "model": "gemma4:latest", "context_length": 4096}, {"name": "me/qwen:7b", "model": "me/qwen:7b", "context_length": 32768}]});
        assert_eq!(loaded_in_ollama(&ollama, "gemma4"), Some(Loaded::With(4096)));
        assert_eq!(loaded_in_ollama(&ollama, "me/qwen:7b"), Some(Loaded::With(32768)));
        assert_eq!(loaded_in_ollama(&ollama, "qwen"), Some(Loaded::NotInOllama));
        assert_eq!(loaded_in_ollama(&json!({"error": "?"}), "qwen"), None);

        let studio = json!({"models": [
            {"key": "google/gemma-4", "max_context_length": 262_144, "loaded_instances": [
                {"id": "google/gemma-4", "config": {"context_length": 65_536}}, {"id": "google/gemma-4:2", "config": {"context_length": 8192}},
            ]},
            {"key": "deepseek-r1", "max_context_length": 131_072, "loaded_instances": []},
        ]});
        assert_eq!(loaded_in_lm_studio(&studio, "google/gemma-4"), Some(Loaded::With(8192)));
        assert_eq!(loaded_in_lm_studio(&studio, "google/gemma-4:2"), Some(Loaded::With(8192)));
        assert_eq!(loaded_in_lm_studio(&studio, "deepseek-r1"), Some(Loaded::Not));

        let text = studio.to_string();
        let (url, _) = crate::chatgpt::tests::server(move |head, _| if head.starts_with("GET /api/v1/models ") { (200, text.clone()) } else { (404, String::new()) }).await;
        let p = OpenAiProvider::new("x", &format!("{url}/v1/"), None, vec![]);
        assert_eq!(p.loaded("google/gemma-4").await, Some(Loaded::With(8192)));

        // A server that does not know the question hears it only once.
        let (url, seen) = crate::chatgpt::tests::server(|_, _| (404, String::new())).await;
        let p = OpenAiProvider::new("x", &format!("{url}/v1"), None, vec![]);
        assert_eq!((p.loaded("m").await, p.loaded("m").await, seen.lock().unwrap().len()), (None, None, 2));
        // The list of models says it too, and nobody has to open it for that.
        // It fails at first, and one failure does not count as an answer.
        let list = json!({"data": [{"id": "listed-model", "context_length": 200_000}]}).to_string();
        let tries = AtomicUsize::new(0);
        let (url, seen) = crate::chatgpt::tests::server(move |head, _| match head.starts_with("GET /v1/models ") {
            true if tries.fetch_add(1, Ordering::Relaxed) == 0 => (500, String::new()),
            true => (200, list.clone()),
            false => (404, String::new()),
        })
        .await;
        let p = OpenAiProvider::new("x", &format!("{url}/v1"), None, vec!["spare".into()]);
        for model in ["listed-model", "listed-model", "listed-model", "not-on-the-list", "not-on-the-list"] {
            p.prepare(model).await;
        }
        assert_eq!(crate::context_window("x", "listed-model"), 200_000);
        assert_eq!(seen.lock().unwrap().iter().filter(|(head, _)| head.starts_with("GET /v1/models ")).count(), 2);

        // Ollama loads the model before the first request, so the size is known
        // in time, also after a restart with more of it.
        let size = std::sync::Arc::new(AtomicUsize::new(0));
        let next = size.clone();
        let (url, seen) = crate::chatgpt::tests::server(move |head, body| {
            if head.starts_with("POST /api/generate ") && body.contains("sleepy:1b") {
                next.store(next.load(Ordering::Relaxed) % 10 * 1_000, Ordering::Relaxed);
            }
            match (head.starts_with("GET /api/ps "), next.load(Ordering::Relaxed)) {
                (true, n) if n >= 1_000 => (200, json!({"models": [{"name": "sleepy:1b", "context_length": n}]}).to_string()),
                (true, _) => (200, json!({"models": []}).to_string()),
                _ => (404, String::new()),
            }
        })
        .await;
        let p = OpenAiProvider::new("y", &format!("{url}/v1"), None, vec![]);
        for thousands in [4, 8] {
            size.store(thousands, Ordering::Relaxed);
            p.prepare("sleepy:1b").await;
            p.prepare("sleepy:1b").await;
            assert_eq!(crate::context_window("y", "sleepy:1b"), thousands as u64 * 1_000);
        }
        assert_eq!(crate::context_window("x", "sleepy:1b"), 128_000);
        // One that never shows up is tried once.
        p.prepare("in-the-cloud").await;
        p.prepare("in-the-cloud").await;
        assert_eq!(seen.lock().unwrap().iter().filter(|(head, _)| head.starts_with("POST ")).count(), 3);
        // A server on the internet is not asked what it has loaded.
        assert!(!OpenAiProvider::new("x", "https://api.openai.com/v1", None, vec![]).tells_window.load(Ordering::Relaxed));
    }

    #[test]
    fn knows_who_can_search() {
        for (url, engine) in [
            ("https://api.openai.com/v1", Some(Engine::OpenAi)),
            ("https://generativelanguage.googleapis.com/v1beta/openai/", Some(Engine::Gemini)),
            ("https://openrouter.ai/api/v1", Some(Engine::OpenRouter)),
            ("https://api.deepseek.com", Some(Engine::DeepSeek)),
            ("https://api.z.ai/api/coding/paas/v4", Some(Engine::Zai)),
            ("http://localhost:11434/v1", None),
            ("https://api.openai.com.evil.example/v1", None),
            ("", None),
        ] {
            assert_eq!(Engine::of(url), engine, "{url}");
            assert!(!OpenAiProvider::new("x", url, None, vec![]).can_search());
            assert_eq!(OpenAiProvider::new("x", url, Some("k".into()), vec![]).can_search(), engine.is_some());
        }
    }

    #[tokio::test]
    async fn every_engine_gets_its_own_request() {
        let (url, seen) = crate::chatgpt::tests::server(|head, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            let answer = match head.split_whitespace().nth(1).unwrap() {
                "/v1/responses" if v["model"] == "gpt-6-luna" => return (404, json!({"error": {"message": "no such model"}}).to_string()),
                "/v1/responses" => json!({"error": null, "output": [
                    {"type": "web_search_call", "status": "completed", "action": {"type": "search", "query": "q"}},
                    {"type": "message", "content": [{"type": "output_text", "text": "seven"}]},
                ]}),
                "/v1beta/models/gemini-3.5-flash-lite:generateContent" => json!({"candidates": [{
                    "content": {"parts": [{"text": "seven"}]},
                    "groundingMetadata": {"groundingChunks": [{"web": {"uri": "https://a.example/"}}]},
                }]}),
                "/v1/chat/completions" => json!({
                    "choices": [{"message": {"content": "seven"}}],
                    "usage": {"cost": 0.007, "server_tool_use_details": {"web_search_requests": 1}},
                }),
                "/v1/tools/search" => json!({"results": [{"title": "seven", "url": "https://a.example/"}]}),
                "/api/paas/v4/web_search" => json!({"search_result": [{"title": "seven", "link": "https://a.example/"}]}),
                other => panic!("{other}"),
            };
            (200, answer.to_string())
        })
        .await;
        let req = SearchRequest { model: "chat".into(), system: "Search.".into(), query: "q".into(), ..Default::default() };
        for (engine, fee, tool) in [
            (Engine::OpenAi, 0.01, "\"web_search\""),
            (Engine::Gemini, 0.0, "google_search"),
            (Engine::OpenRouter, 0.007, "openrouter:web_search"),
            (Engine::DeepSeek, 0.00075, "\"query\":\"q\""),
            (Engine::Zai, 0.01, "\"search_query\":\"q\""),
        ] {
            let mut p = OpenAiProvider::new("x", &format!("{url}/v1"), Some("secret".into()), vec![]);
            p.engine = Some(engine);
            let found = p.search(&req).await.unwrap();
            assert!(found.text.contains("seven") && found.searches == 1, "{engine:?}");
            assert_eq!(found.fee, fee, "{engine:?}");
            let (head, body) = seen.lock().unwrap().last().cloned().unwrap();
            assert!(body.contains(tool), "{engine:?} {body}");
            let key = if engine == Engine::Gemini { "x-goog-api-key: secret" } else { "authorization: bearer secret" };
            assert!(head.to_lowercase().contains(key), "{engine:?} {head}");
        }
        // The cheap model was not to be had, so the one of the chat searched.
        let models: Vec<Value> = seen.lock().unwrap()[..2].iter().map(|(_, b)| serde_json::from_str::<Value>(b).unwrap()["model"].clone()).collect();
        assert_eq!(models, ["gpt-6-luna", "chat"]);
    }

    /// A server that answers `max_tokens` over `most` as AI Horde and OpenAI do.
    async fn picky(most: u64, listed: u64) -> (String, std::sync::Arc<Mutex<Vec<Value>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", server.local_addr().unwrap());
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = server.accept().await {
                let mut raw = Vec::new();
                let body = loop {
                    let mut buf = [0; 4096];
                    let n = s.read(&mut buf).await.unwrap();
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let len = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                    if body.len() >= len || n == 0 {
                        break body.to_string();
                    }
                };
                let bad = |m: String| ("400 Bad Request", json!({"error": {"message": m}}).to_string());
                let (status, answer) = if raw.starts_with(b"GET") {
                    ("200 OK", json!({"data": [{"id": "listed", "top_provider": {"max_completion_tokens": listed}}]}).to_string())
                } else {
                    let v: Value = serde_json::from_str(&body).unwrap();
                    log.lock().unwrap().push(v.clone());
                    let new = v["model"] == "new";
                    let effort = v["reasoning_effort"].as_str().unwrap_or_default();
                    match v["model"].as_str().unwrap_or_default() {
                        // Knows three levels; knows none and says it; knows none and does not say why.
                        "levels" if !["", "low", "medium", "high"].contains(&effort) => {
                            let (status, answer) = bad(format!("Invalid value: '{effort}'. Supported values for reasoning_effort are: 'low', 'medium', and 'high'."));
                            let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).as_bytes()).await;
                            continue;
                        }
                        "silent" if !effort.is_empty() => {
                            let (status, answer) = bad("Extra inputs are not permitted".into());
                            let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).as_bytes()).await;
                            continue;
                        }
                        _ => {}
                    }
                    match (v["max_tokens"].as_u64(), v["max_completion_tokens"].as_u64()) {
                        (Some(_), _) if new => bad("Unsupported parameter: 'max_tokens' is not supported with this model. Use 'max_completion_tokens' instead.".into()),
                        (Some(n), None) | (None, Some(n)) if n > most => bad(format!("max_tokens: The token limit must be between 16 and {most}.")),
                        _ => ("200 OK", "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".into()),
                    }
                };
                let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).as_bytes()).await;
            }
        });
        (url, seen)
    }

    #[tokio::test]
    async fn thinks_as_hard_as_the_model_can() {
        let (url, seen) = picky(16_384, 512).await;
        let p = OpenAiProvider::new("picky", &url, None, vec![]);
        let quiet = tokio::sync::mpsc::unbounded_channel().0;
        for (model, effort, first, later) in [
            ("plain", "max", vec!["max"], "max"),
            ("levels", "max", vec!["max", "xhigh", "high"], "high"),
            ("levels", "low", vec!["low"], "low"),
            ("silent", "high", vec!["high", ""], ""),
        ] {
            let req = ChatRequest {
                model: model.into(),
                system: String::new(),
                messages: vec![crate::user_text("hi")],
                tools: vec![],
                max_tokens: 1000,
                effort: effort.into(),
                temperature: None,
            };
            for want in [first, vec![later]] {
                assert_eq!(p.send(&req, &quiet).await.unwrap().text(), "hi");
                let sent: Vec<_> = std::mem::take(&mut *seen.lock().unwrap()).iter().map(|v| v["reasoning_effort"].as_str().unwrap_or_default().to_string()).collect();
                assert_eq!(sent, want, "{model} {effort}");
            }
        }
    }

    #[tokio::test]
    async fn asks_for_as_much_as_the_model_takes() {
        let (url, seen) = picky(16_384, 512).await;
        let p = OpenAiProvider::new("picky", &url, None, vec![]);
        let quiet = tokio::sync::mpsc::unbounded_channel().0;
        let mut req = ChatRequest {
            model: "plain".into(),
            system: String::new(),
            messages: vec![crate::user_text("hi")],
            tools: vec![],
            max_tokens: 64_000,
            effort: "low".into(),
            temperature: None,
        };
        let asked = |key: &str| std::mem::take(&mut *seen.lock().unwrap()).iter().map(|v| v[key].as_u64()).collect::<Vec<_>>();
        for want in [vec![Some(64_000), Some(16_384)], vec![Some(16_384)]] {
            assert_eq!(p.send(&req, &quiet).await.unwrap().text(), "hi");
            assert_eq!(asked("max_tokens"), want);
        }
        // The refusal made it look at the list of models, which knows this one.
        req.model = "listed".into();
        p.send(&req, &quiet).await.unwrap();
        assert_eq!(asked("max_tokens"), [Some(512)]);
        // The new name of the field, then the limit.
        (req.model, req.temperature) = ("new".into(), Some(0.5));
        p.send(&req, &quiet).await.unwrap();
        assert_eq!(seen.lock().unwrap().last().unwrap()["temperature"], 0.5);
        assert_eq!(asked("max_completion_tokens"), [None, Some(64_000), Some(16_384)]);
    }
}
