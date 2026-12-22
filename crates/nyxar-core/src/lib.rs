//! The nyxar agent: the loop, tools, permissions, checkpoints and prompts.

pub mod agent;
pub mod diff;
pub mod permissions;
pub mod prompt;
pub mod tools;

pub use agent::{Agent, AgentEvent, Checkpoint, PermissionRequest, cost_usd, generate_title};
pub use nyxar_providers::{context_window, is_limit, set_context_windows};
pub use permissions::{Decision, PermissionMode, SharedMode};
