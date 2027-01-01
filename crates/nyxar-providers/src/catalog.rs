//! Known models and their prices.

use std::collections::BTreeMap;
use std::sync::RwLock;

/// Set in the config: input and output price, by the start of the model name.
static PRICES: RwLock<BTreeMap<String, [f64; 2]>> = RwLock::new(BTreeMap::new());

/// Set in the config: the price of input from the cache, found the same way.
static CACHE_PRICES: RwLock<BTreeMap<String, f64>> = RwLock::new(BTreeMap::new());

#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub id: String,
    pub provider: String,
    pub note: String,
    /// Context window, such as "1M" or "128k". Empty when unknown.
    pub context: String,
    /// Relative price: $, $$, $$$, $$$$ or "free". Empty when unknown.
    pub tier: String,
}

impl ModelInfo {
    fn new(id: &str, provider: &str, note: &str, context: &str, tier: &str) -> Self {
        Self {
            id: id.into(),
            provider: provider.into(),
            note: note.into(),
            context: context.into(),
            tier: tier.into(),
        }
    }
}

/// Current Claude models.
pub fn anthropic_models(provider: &str) -> Vec<ModelInfo> {
    vec![
        ModelInfo::new("claude-opus-5-5", provider, "deep reasoning", "1M", "$$$"),
        ModelInfo::new("claude-sonnet-5-5", provider, "balanced", "1M", "$$"),
        ModelInfo::new("claude-haiku-5-5", provider, "fast and cheap", "1M", "$"),
        ModelInfo::new("claude-fable-5-2", provider, "most capable", "1M", "$$$$"),
    ]
}

/// Takes over the prices from the config.
pub fn set_prices(prices: &BTreeMap<String, [f64; 2]>, cache_prices: &BTreeMap<String, f64>) {
    *PRICES.write().unwrap_or_else(|e| e.into_inner()) = prices.clone();
    *CACHE_PRICES.write().unwrap_or_else(|e| e.into_inner()) = cache_prices.clone();
}

/// The configured price of a model: the longest key that its name starts with.
pub fn own_price<T: Copy>(prices: &BTreeMap<String, T>, model: &str) -> Option<T> {
    let bare = model.rsplit('/').next().unwrap_or(model);
    let own = prices.iter().filter(|(k, _)| model.starts_with(k.as_str()) || bare.starts_with(k.as_str()));
    own.max_by_key(|(k, _)| k.len()).map(|(_, p)| *p)
}

/// Input and output price in US dollars per million tokens, when known. The
/// config comes first.
pub fn price_per_mtok(model: &str) -> Option<(f64, f64)> {
    // The ChatGPT plan pays, whatever the model costs with a key.
    if model.starts_with(crate::chatgpt::PLAN) {
        return Some((0.0, 0.0));
    }
    if let Some([input, output]) = own_price(&PRICES.read().unwrap_or_else(|e| e.into_inner()), model) {
        return Some((input, output));
    }
    // OpenRouter marks the models that cost nothing.
    if model.ends_with(":free") || model == "openrouter/free" {
        return Some((0.0, 0.0));
    }
    Some(match model {
        "claude-fable-5-2" => (8.0, 40.0),
        "claude-opus-5-5" => (4.0, 20.0),
        "claude-sonnet-5-5" => (2.0, 10.0),
        "claude-haiku-5-5" => (0.10, 0.50),
        // These two search the web, whatever the model of the chat is.
        "gpt-6-luna" | "openai/gpt-6-luna" => (0.10, 0.50),
        "gemini-3.5-flash-lite" => (0.30, 2.50),
        _ => return None,
    })
}

/// The price of a million input tokens that the provider had in its cache.
/// Without one in the config it is a share of the input price: most providers
/// ask for about a tenth.
pub fn cache_price_per_mtok(model: &str) -> Option<f64> {
    if model.starts_with(crate::chatgpt::PLAN) {
        return Some(0.0);
    }
    if let Some(own) = own_price(&CACHE_PRICES.read().unwrap_or_else(|e| e.into_inner()), model) {
        return Some(own);
    }
    let share = match model {
        "claude-fable-5-2" => 0.025,
        "claude-opus-5-5" | "claude-sonnet-5-5" => 0.05,
        _ => 0.1,
    };
    price_per_mtok(model).map(|(input, _)| input * share)
}
