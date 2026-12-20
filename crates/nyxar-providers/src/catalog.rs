//! Known models and their prices.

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

/// Input and output price in US dollars per million tokens, when known.
pub fn price_per_mtok(model: &str) -> Option<(f64, f64)> {
    Some(match model {
        "claude-fable-5-2" => (8.0, 40.0),
        "claude-opus-5-5" => (4.0, 20.0),
        "claude-sonnet-5-5" => (2.0, 10.0),
        "claude-haiku-5-5" => (0.10, 0.50),
        _ => return None,
    })
}
