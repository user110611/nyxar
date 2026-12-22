//! Any OpenAI-compatible `/chat/completions` endpoint: OpenAI, Gemini,
//! OpenRouter, Ollama, LM Studio, vLLM and others.

use std::collections::BTreeMap;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::limits::report_context_window;
use crate::{ChatRequest, ChatResponse, ModelInfo, Provider, StopReason, StreamEvent, Usage};

pub struct OpenAiProvider {
    id: String,
    base_url: String,
    api_key: Option<String>,
    fallback_models: Vec<String>,
    http: reqwest::Client,
}

impl OpenAiProvider {
    pub fn new(id: &str, base_url: &str, api_key: Option<String>, models: Vec<String>) -> Self {
        Self {
            id: id.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            fallback_models: models,
            http: reqwest::Client::new(),
        }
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
            "max_tokens": req.max_tokens,
        });
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }

        let resp = self.request(reqwest::Method::POST, "/chat/completions").json(&body).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let wait = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());
            let wait = wait.map(|s| format!(" (retry after {s})")).unwrap_or_default();
            let text = resp.text().await.unwrap_or_default();
            bail!("{} returned {status}{wait}: {}", self.id, text.chars().take(500).collect::<String>());
        }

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
                    usage.input_tokens = v["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
                    usage.output_tokens = v["usage"]["completion_tokens"].as_u64().unwrap_or(0);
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
