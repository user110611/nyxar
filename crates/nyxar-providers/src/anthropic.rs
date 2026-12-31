//! Claude, through the official Anthropic Rust SDK.

use anyhow::{Context, Result, anyhow};
use anthropic::types::beta::messages::{
    BetaFallbacksParam, BetaMessageParam, BetaToolUnion, MessageCreateParams,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::catalog::anthropic_models;
use crate::{ChatRequest, ChatResponse, ModelInfo, Provider, StopReason, StreamEvent, Usage};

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

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(anthropic_models(&self.id))
    }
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
