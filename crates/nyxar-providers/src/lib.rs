//! Model providers for nyxar.
//!
//! Conversation history is kept in one canonical shape: the JSON of the
//! Claude Messages API (`{"role": ..., "content": [blocks]}`). The Anthropic
//! provider sends it as is; the OpenAI-compatible provider translates it.

mod anthropic;
mod catalog;
pub mod chatgpt;
mod limits;
mod openai;
mod search;

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

pub use anthropic::AnthropicProvider;
pub use catalog::{ModelInfo, anthropic_models, cache_price_per_mtok, own_price, price_per_mtok, set_prices};
pub use limits::{WindowFrom, answer_tokens, asked_wait, context_window, for_model, is_limit, is_temporary, is_too_long, own_window, forget_real_windows, set_limits, window_and_source};
pub use openai::OpenAiProvider;
pub use search::{Found, SearchRequest, Source, search_exa};

/// A tool the model may call.
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    /// Canonical (Messages API) messages.
    pub messages: Vec<Value>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: u32,
    /// low, medium, high, xhigh or max.
    pub effort: String,
    /// Sent to OpenAI-compatible providers only.
    pub temperature: Option<f64>,
}

/// Something that happened while a reply streamed in.
#[derive(Debug, Clone)]
pub enum StreamEvent {
    Text(String),
    Thinking(String),
    /// The model started writing a tool call.
    ToolCall { name: String },
    /// The provider fell back to another model.
    Notice(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    PauseTurn,
    Refusal(String),
    Other(String),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    /// Without those read from or written to the cache.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl Usage {
    pub fn add(&mut self, other: &Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
    }

    /// Tokens in the context window for the last request.
    pub fn context_tokens(&self) -> u64 {
        self.input_tokens + self.cache_read_tokens + self.cache_write_tokens + self.output_tokens
    }
}

#[derive(Debug, Clone)]
pub struct ChatResponse {
    /// Canonical content blocks of the assistant turn.
    pub content: Vec<Value>,
    pub stop_reason: StopReason,
    pub usage: Usage,
    /// The model that actually answered (it can differ after a fallback).
    pub model: String,
}

/// A tool call taken out of an assistant turn.
#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

impl ChatResponse {
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("")
    }

    pub fn tool_calls(&self) -> Vec<ToolCall> {
        tool_calls_in(&self.content)
    }

    /// The assistant message to append to the history.
    pub fn to_message(&self) -> Value {
        json!({"role": "assistant", "content": self.content})
    }
}

pub fn tool_calls_in(content: &[Value]) -> Vec<ToolCall> {
    content
        .iter()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| ToolCall {
            id: b["id"].as_str().unwrap_or_default().to_string(),
            name: b["name"].as_str().unwrap_or_default().to_string(),
            input: b["input"].clone(),
        })
        .collect()
}

/// Builds a canonical user message holding tool results.
pub fn tool_result_block(id: &str, content: &str, is_error: bool) -> Value {
    json!({"type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error})
}

pub fn user_text(text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "text", "text": text}]})
}

/// A user message with an image (base64) and text.
pub fn user_image(media_type: &str, data_b64: &str, text: &str) -> Value {
    json!({"role": "user", "content": [
        {"type": "image", "source": {"type": "base64", "media_type": media_type, "data": data_b64}},
        {"type": "text", "text": text}
    ]})
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> &str;

    /// Like [`chat`](Self::chat), but when the provider says that the answer
    /// may not be as long as asked for, asks for a shorter one.
    async fn send(&self, req: &ChatRequest, events: &UnboundedSender<StreamEvent>) -> Result<ChatResponse> {
        let mut req = req.clone();
        req.max_tokens = limits::fit_answer(&req.model, req.max_tokens);
        for attempt in 0..4 {
            let error = match self.chat(&req, events).await {
                Ok(r) => return Ok(r),
                Err(e) => e,
            };
            let text = format!("{error:#}");
            match limits::room_for_answer(&text, &req.model, req.max_tokens) {
                None => {
                    if let Some(window) = limits::window_in(&text).filter(|_| is_too_long(&text)) {
                        limits::learn_context_window(self.id(), &req.model, window);
                    }
                    return Err(error);
                }
                Some(limits::Room::Beside { left, window }) => {
                    limits::learn_context_window(self.id(), &req.model, window);
                    req.max_tokens = left;
                }
                Some(limits::Room::Answer(n)) => {
                    limits::learn_answer_limit(&req.model, n);
                    // The list of models may know better what it can do.
                    if attempt == 0 {
                        let _ = tokio::time::timeout(std::time::Duration::from_secs(8), self.list_models()).await;
                    }
                    req.max_tokens = limits::fit_answer(&req.model, n);
                }
            }
        }
        self.chat(&req, events).await
    }

    /// Finds out what it takes to work with a model, such as its context
    /// window. Called before a turn and after every answer, so it has to be cheap.
    async fn prepare(&self, _model: &str) {}

    /// Streams one assistant turn, reporting progress on `events`.
    async fn chat(&self, req: &ChatRequest, events: &UnboundedSender<StreamEvent>) -> Result<ChatResponse>;

    /// Whether the provider can look things up on the web.
    fn can_search(&self) -> bool {
        false
    }

    /// Looks something up on the web, in a request next to the chat.
    async fn search(&self, _req: &SearchRequest) -> Result<Found> {
        anyhow::bail!("{} cannot search the web", self.id())
    }

    /// Lists the models the provider serves.
    async fn list_models(&self) -> Result<Vec<ModelInfo>>;
}

pub type SharedProvider = Arc<dyn Provider>;

/// Builds a provider from config.
pub fn build_provider(
    id: &str,
    entry: &nyxar_config::ProviderEntry,
    api_key: Option<String>,
) -> Result<SharedProvider> {
    Ok(match entry.kind {
        nyxar_config::ProviderKind::Anthropic => {
            Arc::new(AnthropicProvider::new(id, api_key, &entry.base_url)?)
        }
        nyxar_config::ProviderKind::ChatGpt => Arc::new(chatgpt::ChatGptProvider::new(id, &entry.base_url, api_key)?),
        nyxar_config::ProviderKind::OpenAi => Arc::new(OpenAiProvider::new(
            id,
            &entry.base_url,
            api_key,
            entry.models.clone(),
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tool_calls() {
        let content = vec![
            json!({"type": "text", "text": "hi"}),
            json!({"type": "tool_use", "id": "t1", "name": "read_file", "input": {"path": "a"}}),
        ];
        let calls = tool_calls_in(&content);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read_file");
    }
}
