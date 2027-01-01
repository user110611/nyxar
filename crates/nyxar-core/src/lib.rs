//! The nyxar agent: the loop, tools, permissions, checkpoints and prompts.

pub mod agent;
pub mod diff;
pub mod permissions;
pub mod prompt;
pub mod room;
pub mod team;
pub mod tools;

pub use agent::{MAX_ANSWER, Agent, AgentEvent, Checkpoint, FindSearcher, PermissionRequest, cost_usd, generate_title};
pub use nyxar_providers::{
    WindowFrom, answer_tokens, cache_price_per_mtok, context_window, for_model, forget_real_windows, is_limit, own_price, price_per_mtok, set_limits, set_prices, window_and_source,
};
pub use permissions::{Decision, PermissionMode, SharedMode};
pub use room::full_at;
pub use team::{AGENTS_TOOL, Mate, MateState, TEAM_TOOL, ULTRACODE};
