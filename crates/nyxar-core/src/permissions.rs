//! Who decides whether a tool call runs.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionMode {
    /// Ask before edits, shell commands and network access.
    Ask,
    /// Apply file edits without asking; still ask for shell commands.
    AcceptEdits,
    /// Read only: the agent explores and proposes a plan.
    Plan,
    /// Run everything without asking.
    Bypass,
}

impl PermissionMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "accept_edits" | "acceptEdits" | "auto" => Self::AcceptEdits,
            "plan" => Self::Plan,
            "bypass" | "yolo" => Self::Bypass,
            _ => Self::Ask,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AcceptEdits => "accept_edits",
            Self::Plan => "plan",
            Self::Bypass => "bypass",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AcceptEdits => "auto-edit",
            Self::Plan => "plan",
            Self::Bypass => "auto-accept",
        }
    }

    /// The next mode for the shift+tab cycle:
    /// ask → auto-edit → auto-accept → plan → ask.
    pub fn next(self) -> Self {
        match self {
            Self::Ask => Self::AcceptEdits,
            Self::AcceptEdits => Self::Bypass,
            Self::Bypass => Self::Plan,
            Self::Plan => Self::Ask,
        }
    }
}

/// The permission mode, shared between the interface and a running agent, so
/// a switch made in the middle of a turn applies to the next tool call.
#[derive(Debug, Clone)]
pub struct SharedMode(Arc<AtomicU8>);

impl SharedMode {
    const ALL: [PermissionMode; 4] =
        [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::Bypass];

    pub fn new(mode: PermissionMode) -> Self {
        let shared = Self(Arc::new(AtomicU8::new(0)));
        shared.set(mode);
        shared
    }

    pub fn get(&self) -> PermissionMode {
        Self::ALL[self.0.load(Ordering::Relaxed) as usize]
    }

    pub fn set(&self, mode: PermissionMode) {
        let i = Self::ALL.iter().position(|m| *m == mode).unwrap_or(0);
        self.0.store(i as u8, Ordering::Relaxed);
    }
}

/// What kind of effect a tool has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Edit,
    Shell,
    Network,
    External,
}

#[derive(Debug)]
pub enum Verdict {
    Allow,
    Ask,
    Deny(String),
}

/// The user's answer to a permission prompt.
#[derive(Debug, Clone)]
pub enum Decision {
    AllowOnce,
    AllowSession,
    Deny(Option<String>),
}

#[derive(Debug, Default, Clone)]
pub struct SessionRules {
    /// Tool names allowed for the rest of the session.
    pub tools: HashSet<String>,
    /// Shell command prefixes allowed for the rest of the session.
    pub commands: HashSet<String>,
}

/// The first two words of a command, used as its allow-list key.
pub fn command_prefix(command: &str) -> String {
    command.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
}

pub fn decide(
    mode: PermissionMode,
    kind: ToolKind,
    tool: &str,
    command: Option<&str>,
    configured: &[String],
    session: &SessionRules,
) -> Verdict {
    if kind == ToolKind::Read {
        return Verdict::Allow;
    }
    if mode == PermissionMode::Plan {
        return match kind {
            ToolKind::Network => Verdict::Ask,
            _ => Verdict::Deny("Plan mode is on: make no changes. Finish the plan and present it to the user.".into()),
        };
    }
    if mode == PermissionMode::Bypass {
        return Verdict::Allow;
    }
    match kind {
        ToolKind::Edit if mode == PermissionMode::AcceptEdits => Verdict::Allow,
        ToolKind::Shell => {
            let cmd = command.unwrap_or_default().trim();
            let chained = cmd.contains("&&") || cmd.contains("||") || cmd.contains(';') || cmd.contains('|');
            if !chained
                && (configured.iter().any(|p| !p.is_empty() && cmd.starts_with(p.as_str()))
                    || session.commands.contains(&command_prefix(cmd)))
            {
                Verdict::Allow
            } else {
                Verdict::Ask
            }
        }
        _ if session.tools.contains(tool) => Verdict::Allow,
        _ => Verdict::Ask,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_always_pass() {
        let s = SessionRules::default();
        assert!(matches!(decide(PermissionMode::Plan, ToolKind::Read, "read_file", None, &[], &s), Verdict::Allow));
    }

    #[test]
    fn a_shared_mode_changes_for_every_holder() {
        let agent = SharedMode::new(PermissionMode::Ask);
        let ui = agent.clone();
        for m in [PermissionMode::AcceptEdits, PermissionMode::Bypass, PermissionMode::Plan, PermissionMode::Ask] {
            ui.set(m);
            assert_eq!(agent.get(), m);
        }
    }

    #[test]
    fn plan_mode_blocks_edits() {
        let s = SessionRules::default();
        assert!(matches!(decide(PermissionMode::Plan, ToolKind::Edit, "edit_file", None, &[], &s), Verdict::Deny(_)));
    }

    #[test]
    fn allow_list_skips_chained_commands() {
        let s = SessionRules::default();
        let allow = vec!["cargo test".to_string()];
        assert!(matches!(decide(PermissionMode::Ask, ToolKind::Shell, "bash", Some("cargo test -q"), &allow, &s), Verdict::Allow));
        assert!(matches!(
            decide(PermissionMode::Ask, ToolKind::Shell, "bash", Some("cargo test && rm -rf /"), &allow, &s),
            Verdict::Ask
        ));
    }
}
