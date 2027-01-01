//! Claude, through the official Anthropic Rust SDK.

use anyhow::{Context, Result, anyhow};
use anthropic::types::beta::messages::{
    BetaFallbacksParam, BetaMessageParam, BetaToolUnion, MessageCreateParams,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::catalog::anthropic_models;
use crate::search::try_models;
use crate::{ChatRequest, ChatResponse, Found, ModelInfo, Provider, SearchRequest, StopReason, StreamEvent, Usage};

/// Models that accept server-side refusal fallbacks.
const FALLBACK_MODELS: &[&str] = &["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"];

pub struct AnthropicProvider {
    id: String,
    client: anthropic::Client,
}

impl AnthropicProvider {
    /// With no key, the SDK looks for `ANTHROPIC_API_KEY` or an `ant auth login` sign-in.
    pub fn new(id: &str, api_key: Option<String>, base_url: &str) -> Result<Self> {
        let client = match api_key {
            Some(key) => {
                let mut b = anthropic::Client::builder().api_key(key);
                if !base_url.is_empty() {
                    b = b.base_url(base_url);
                }
                b.build().map_err(|e| anyhow!("Anthropic client: {e}"))?
            }
            None => anthropic::Client::from_env().map_err(|e| anyhow!("Anthropic client: {e}"))?,
        };
        Ok(Self { id: id.to_string(), client })
    }

    fn params(&self, req: &ChatRequest) -> MessageCreateParams {
        let messages: Vec<BetaMessageParam> =
            req.messages.iter().filter_map(without_foreign_blocks).map(BetaMessageParam::from_raw).collect();
        let tools: Vec<BetaToolUnion> = req
            .tools
            .iter()
            .map(|t| {
                BetaToolUnion::from_raw(json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.input_schema,
                    // Large inputs (file contents) stream as they are written.
                    // The agent validates every input before running a tool.
                    "eager_input_streaming": true,
                }))
            })
            .collect();
        let mut params = MessageCreateParams::new(req.model.clone(), messages, i64::from(req.max_tokens))
            .system(req.system.clone())
            .thinking(anthropic::types::beta::messages::BetaThinkingConfigParam::from_raw(
                json!({"type": "adaptive", "display": "summarized"}),
            ))
            .output_config(anthropic::types::beta::messages::BetaOutputConfig::new().effort(
                anthropic::types::beta::messages::BetaEffortLevel::from_raw(&req.effort),
            ));
        if !tools.is_empty() {
            params = params.tools(tools);
        }
        if FALLBACK_MODELS.contains(&req.model.as_str()) {
            params = params
                .add_beta("server-side-fallback-2026-07-01")
                .fallbacks(BetaFallbacksParam::Default);
        }
        params
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn id(&self) -> &str {
        &self.id
    }

    async fn chat(&self, req: &ChatRequest, events: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
        let params = self.params(req);
        let mut stream = self
            .client
            .beta()
            .messages()
            .create_stream(params)
            .accumulate()
            .await
            .map_err(|e| anyhow!("{e}"))?;

        while let Some(event) = stream.try_next().await.map_err(|e| anyhow!("{e}"))? {
            let v = serde_json::to_value(&event).unwrap_or(Value::Null);
            match v["type"].as_str() {
                Some("content_block_start") => {
                    let block = &v["content_block"];
                    match block["type"].as_str() {
                        Some("tool_use") => {
                            let name = block["name"].as_str().unwrap_or_default().to_string();
                            let _ = events.send(StreamEvent::ToolCall { name });
                        }
                        Some("fallback") => {
                            let _ = events.send(StreamEvent::Notice(
                                "The model declined; a fallback model is answering.".into(),
                            ));
                        }
                        _ => {}
                    }
                }
                Some("content_block_delta") => {
                    let d = &v["delta"];
                    match d["type"].as_str() {
                        Some("text_delta") => {
                            if let Some(t) = d["text"].as_str() {
                                let _ = events.send(StreamEvent::Text(t.to_string()));
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(t) = d["thinking"].as_str() {
                                let _ = events.send(StreamEvent::Thinking(t.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        let message = stream.final_message().await.map_err(|e| anyhow!("{e}"))?;
        let v = serde_json::to_value(&message).context("reading the reply")?;
        Ok(parse_message(&v))
    }

    fn can_search(&self) -> bool {
        true
    }

    async fn search(&self, req: &SearchRequest) -> Result<Found> {
        try_models(Some("claude-haiku-5-5"), req, |model| self.search_with(model, req)).await
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(anthropic_models(&self.id))
    }
}

impl AnthropicProvider {
    async fn search_with(&self, model: String, req: &SearchRequest) -> Result<Found> {
        // The newest models cannot be made to use a tool, only asked to.
        let ask = format!("{}\n\nUse the web_search tool for this.", req.query);
        let mut messages = vec![json!({"role": "user", "content": ask})];
        let tool = json!({"type": "web_search_20250305", "name": "web_search", "max_uses": 3});
        let (mut content, mut usage, mut searches) = (Vec::new(), Usage::default(), 0);
        let mut problem = None;
        for _ in 0..3 {
            let sent: Vec<BetaMessageParam> = messages.iter().cloned().map(BetaMessageParam::from_raw).collect();
            let params = MessageCreateParams::new(model.clone(), sent, 8000).system(req.system.clone()).tools(vec![BetaToolUnion::from_raw(tool.clone())]);
            let message = match self.client.beta().messages().create(params).await {
                Ok(m) => m,
                // The rounds before have their price.
                Err(e) if !content.is_empty() => {
                    problem = Some(e.to_string());
                    break;
                }
                Err(e) => return Err(anyhow!("{e}")),
            };
            let v = serde_json::to_value(&message).context("reading the reply")?;
            usage.add(&parse_message(&v).usage);
            searches += v["usage"]["server_tool_use"]["web_search_requests"].as_u64().unwrap_or(0);
            content.extend(v["content"].as_array().cloned().unwrap_or_default());
            // A long search goes on with what there is so far.
            if v["stop_reason"] != "pause_turn" {
                break;
            }
            messages.push(json!({"role": "assistant", "content": v["content"]}));
        }
        let found = from_blocks(&content);
        let problem = problem.or(found.problem.clone());
        Ok(Found { model, usage, searches, fee: searches as f64 * 0.01, problem, ..found })
    }
}

/// The answer and its sources. What the model said before its last search is
/// not a part of it.
fn from_blocks(content: &[Value]) -> Found {
    let mut found = Found::default();
    let is_result = |b: &Value| b["type"] == "web_search_tool_result";
    let after = content.iter().rposition(is_result).map_or(0, |at| at + 1);
    for block in content[after..].iter().filter(|b| b["type"] == "text") {
        found.text += block["text"].as_str().unwrap_or_default();
        for c in block["citations"].as_array().into_iter().flatten() {
            found.add(&c["title"], &c["url"]);
        }
    }
    for page in content.iter().filter(|b| is_result(b)).filter_map(|b| b["content"].as_array()).flatten() {
        found.add(&page["title"], &page["url"]);
    }
    let error = content.iter().filter(|b| is_result(b)).find_map(|b| b["content"]["error_code"].as_str());
    found.problem = error.filter(|_| found.sources.is_empty()).map(|code| format!("the web search of Anthropic failed: {code}"));
    found
}

/// A message without what only OpenAI understands, if anything is left of it.
fn without_foreign_blocks(m: &Value) -> Option<Value> {
    let mut m = m.clone();
    if let Some(blocks) = m["content"].as_array_mut() {
        let before = blocks.len();
        blocks.retain(|b| b["type"] != crate::chatgpt::ITEMS);
        if blocks.is_empty() && before > 0 {
            return None;
        }
    }
    Some(m)
}

/// Turns a Messages API reply into a canonical response.
fn parse_message(v: &Value) -> ChatResponse {
    let mut content: Vec<Value> = v["content"].as_array().cloned().unwrap_or_default();

    // Blocks before a `fallback` block came from the model that declined:
    // drop its thinking and tool calls, keep the fallback block itself.
    if let Some(pos) = content.iter().position(|b| b["type"] == "fallback") {
        let (before, after) = content.split_at(pos);
        let mut kept: Vec<Value> = before
            .iter()
            .filter(|b| b["type"] != "thinking" && b["type"] != "redacted_thinking" && b["type"] != "tool_use")
            .cloned()
            .collect();
        kept.extend_from_slice(after);
        content = kept;
    }
    // The API rejects empty text blocks in a request.
    content.retain(|b| !(b["type"] == "text" && b["text"].as_str().is_some_and(str::is_empty)));

    let stop_reason = match v["stop_reason"].as_str() {
        Some("end_turn") | Some("stop_sequence") | None => StopReason::EndTurn,
        Some("tool_use") => StopReason::ToolUse,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("pause_turn") => StopReason::PauseTurn,
        Some("refusal") => {
            let d = &v["stop_details"];
            let why = d["explanation"]
                .as_str()
                .or(d["category"].as_str())
                .unwrap_or("no details")
                .to_string();
            StopReason::Refusal(why)
        }
        Some(other) => StopReason::Other(other.to_string()),
    };
    let u = &v["usage"];
    let usage = Usage {
        input_tokens: u["input_tokens"].as_u64().unwrap_or(0),
        output_tokens: u["output_tokens"].as_u64().unwrap_or(0),
        cache_read_tokens: u["cache_read_input_tokens"].as_u64().unwrap_or(0),
        cache_write_tokens: u["cache_creation_input_tokens"].as_u64().unwrap_or(0),
    };
    ChatResponse {
        content,
        stop_reason,
        usage,
        model: v["model"].as_str().unwrap_or_default().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_openai_keeps_for_itself_stays_out() {
        let text = json!({"type": "text", "text": "ok"});
        let own = json!({"type": crate::chatgpt::ITEMS, "items": []});
        let m = |blocks: Value| json!({"role": "assistant", "content": blocks});
        assert_eq!(without_foreign_blocks(&m(json!([text, own]))), Some(m(json!([text]))));
        assert_eq!(without_foreign_blocks(&m(json!([own]))), None);
        assert_eq!(without_foreign_blocks(&json!({"role": "user", "content": "hi"})), Some(json!({"role": "user", "content": "hi"})));
    }

    #[test]
    fn reads_what_claude_found() {
        let page = |t: &str, u: &str| json!({"type": "web_search_result", "title": t, "url": u, "encrypted_content": "x"});
        let content = [
            json!({"type": "text", "text": "I'll look."}),
            json!({"type": "server_tool_use", "name": "web_search", "input": {"query": "q"}}),
            json!({"type": "web_search_tool_result", "content": [page("A", "https://a.example/"), page("B", "https://b.example/")]}),
            json!({"type": "text", "text": "It is "}),
            json!({"type": "text", "text": "7.", "citations": [{"type": "web_search_result_location", "title": "B", "url": "https://b.example/"}]}),
        ];
        let f = from_blocks(&content);
        assert_eq!(f.text, "It is 7.");
        // What the answer rests on comes first.
        assert_eq!(f.sources.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["B", "A"]);
        let failed = [json!({"type": "web_search_tool_result", "content": {"type": "web_search_tool_result_error", "error_code": "too_many_requests"}})];
        assert!(from_blocks(&failed).problem.unwrap().contains("too_many_requests"));
    }

    #[tokio::test]
    async fn a_long_search_goes_on_where_it_stopped() {
        let (url, seen) = crate::chatgpt::tests::server(|_, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            let first = v["messages"].as_array().unwrap().len() == 1;
            let content = if first {
                json!([{"type": "server_tool_use", "id": "srvtoolu_1", "name": "web_search", "input": {"query": "q"}},
                    {"type": "web_search_tool_result", "tool_use_id": "srvtoolu_1", "content": [{"type": "web_search_result", "title": "A", "url": "https://a.example/", "encrypted_content": "keep", "page_age": null}]}])
            } else {
                json!([{"type": "text", "text": "seven", "citations": null}])
            };
            let usage = json!({"input_tokens": 100, "output_tokens": 10, "server_tool_use": {"web_search_requests": u8::from(first), "web_fetch_requests": 0}});
            (200, json!({
                "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-haiku-5-5", "content": content,
                "stop_reason": if first { "pause_turn" } else { "end_turn" }, "stop_sequence": null, "usage": usage,
            }).to_string())
        })
        .await;
        let p = AnthropicProvider::new("anthropic", Some("test".into()), &url).unwrap();
        let req = SearchRequest { model: "claude-opus-5-5".into(), system: "Search.".into(), query: "q".into(), ..Default::default() };
        let f = p.search(&req).await.unwrap();
        assert_eq!((f.text.as_str(), f.searches, f.fee, f.usage.input_tokens, f.model.as_str()), ("seven", 1, 0.01, 200, "claude-haiku-5-5"));
        assert_eq!(f.sources[0].url, "https://a.example/");
        let bodies: Vec<Value> = seen.lock().unwrap().iter().map(|(_, b)| serde_json::from_str(b).unwrap()).collect();
        assert_eq!(bodies[0]["tools"], json!([{"type": "web_search_20250305", "name": "web_search", "max_uses": 3}]));
        // What it found so far goes back as it came.
        assert_eq!(bodies[1]["messages"][1]["content"][1]["content"][0]["encrypted_content"], "keep");
    }

    #[test]
    fn drops_blocks_before_fallback() {
        let v = json!({
            "content": [
                {"type": "thinking", "thinking": "x"},
                {"type": "tool_use", "id": "a", "name": "bash", "input": {}},
                {"type": "fallback"},
                {"type": "text", "text": "ok"}
            ],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 3, "output_tokens": 4},
            "model": "claude-opus-5-5"
        });
        let r = parse_message(&v);
        assert_eq!(r.content.len(), 2);
        assert_eq!(r.text(), "ok");
        assert_eq!(r.usage.output_tokens, 4);
    }
}
