//! Who decides whether a tool call runs.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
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
    /// Shell commands allowed for the rest of the session, as `command_key` names them.
    pub commands: HashSet<String>,
    /// Files and folders outside the project that may be read.
    pub reads: HashSet<PathBuf>,
    /// Files outside the project that may be changed.
    pub edits: HashSet<PathBuf>,
}

/// Commands that stay what they are whatever arguments follow. One answer
/// covers them for the session; any other command is allowed word for word.
const FAMILIES: [(&str, &[&str]); 8] = [
    ("git", &["status", "diff", "log", "show", "blame", "add", "commit", "fetch", "ls-files"]),
    ("cargo", &["build", "test", "check", "clippy", "fmt", "doc", "tree"]),
    ("go", &["build", "test", "vet", "fmt"]),
    ("dotnet", &["build", "test"]),
    ("npm", &["test"]),
    ("pnpm", &["test"]),
    ("yarn", &["test"]),
    ("bun", &["test"]),
];

/// One command and nothing else: no second command, substitution or
/// redirection in sh or PowerShell. Quotes are not looked into, so a
/// harmless `;` inside them also leads to a question.
fn is_single(command: &str) -> bool {
    !command.chars().any(|c| matches!(c, '&' | '|' | ';' | '<' | '>' | '`' | '(' | ')' | '{' | '}') || (c.is_control() && c != '\t'))
}

/// What an answer "for this session" covers.
pub fn command_key(command: &str) -> String {
    let command = command.trim();
    let mut words = command.split_whitespace();
    if is_single(command)
        && let (Some(program), Some(sub)) = (words.next(), words.next())
        && FAMILIES.iter().any(|(p, subs)| *p == program && subs.contains(&sub))
    {
        return format!("{program} {sub}");
    }
    command.to_string()
}

/// Whether a command begins with an allowed one, word by word: `git status`
/// covers `git status -s` but not `git statusx`.
fn begins_with(command: &str, allowed: &str) -> bool {
    let allowed = allowed.trim();
    !allowed.is_empty() && command.strip_prefix(allowed).is_some_and(|rest| rest.is_empty() || (rest.starts_with([' ', '\t']) && is_single(command)))
}

/// A network share or a device. Even looking at one can send the user's
/// credentials to another machine.
fn is_remote(path: &Path) -> bool {
    use std::path::Prefix::{DeviceNS, UNC, Verbatim, VerbatimUNC};
    matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), UNC(..) | VerbatimUNC(..) | DeviceNS(_) | Verbatim(_)))
}

/// Where a path leads once links and `..` are followed, also when its end
/// does not exist yet. None for a link that leads nowhere.
pub(crate) fn real(path: &Path) -> Option<PathBuf> {
    let mut at = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                at.pop();
            }
            Component::Normal(_) => {
                at.push(c);
                match at.canonicalize() {
                    Ok(p) => at = p,
                    Err(_) if at.symlink_metadata().is_ok_and(|m| m.is_symlink()) => return None,
                    Err(_) => {}
                }
            }
            _ => at.push(c),
        }
    }
    // The root of a drive has no name to follow.
    if at.parent().is_none() {
        at = at.canonicalize().unwrap_or(at);
    }
    Some(at)
}

/// The path that needs a separate answer: one outside the project and the
/// folders from the config, or, for an edit, one inside `.git`, where a
/// changed file can make git run anything.
pub fn beyond(path: &Path, edit: bool, cwd: &Path, folders: &[String]) -> Option<PathBuf> {
    let Ok(path) = std::path::absolute(path) else { return Some(path.to_path_buf()) };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let roots = std::iter::once(cwd.to_path_buf()).chain(folders.iter().map(|f| f.trim()).filter(|f| !f.is_empty()).map(|f| {
        match (f.strip_prefix('~').map(|rest| rest.trim_start_matches(['/', '\\'])), &home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => cwd.join(f),
        }
    }));
    let roots: Vec<PathBuf> = roots.filter_map(|r| std::path::absolute(r).ok()).collect();
    if is_remote(&path) && !roots.iter().any(|r| path.starts_with(r)) {
        return Some(path);
    }
    let Some(target) = real(&path) else { return Some(path) };
    let inside = roots.iter().filter_map(|r| real(r)).find_map(|r| target.strip_prefix(r).ok().map(Path::to_path_buf));
    match inside {
        Some(rest) if !(edit && rest.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))) => None,
        _ => Some(target),
    }
}

pub fn decide(
    mode: PermissionMode,
    kind: ToolKind,
    tool: &str,
    command: Option<&str>,
    configured: &[String],
    session: &SessionRules,
    beyond: Option<&Path>,
) -> Verdict {
    if mode == PermissionMode::Plan && kind != ToolKind::Read {
        return match kind {
            ToolKind::Network => Verdict::Ask,
            _ => Verdict::Deny("Plan mode is on: make no changes. Finish the plan and present it to the user.".into()),
        };
    }
    if mode == PermissionMode::Bypass {
        return Verdict::Allow;
    }
    if let Some(path) = beyond {
        let known = |set: &HashSet<PathBuf>| set.iter().any(|p| path.starts_with(p));
        return if known(&session.edits) || (kind == ToolKind::Read && known(&session.reads)) { Verdict::Allow } else { Verdict::Ask };
    }
    match kind {
        ToolKind::Read => Verdict::Allow,
        ToolKind::Edit if mode == PermissionMode::AcceptEdits => Verdict::Allow,
        ToolKind::Shell => {
            let cmd = command.unwrap_or_default().trim();
            if configured.iter().any(|p| begins_with(cmd, p)) || session.commands.contains(&command_key(cmd)) {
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
        assert!(matches!(decide(PermissionMode::Plan, ToolKind::Read, "read_file", None, &[], &s, None), Verdict::Allow));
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
        assert!(matches!(decide(PermissionMode::Plan, ToolKind::Edit, "edit_file", None, &[], &s, None), Verdict::Deny(_)));
    }

    fn shell(command: &str, allow: &[&str], s: &SessionRules) -> bool {
        let allow: Vec<String> = allow.iter().map(|a| a.to_string()).collect();
        matches!(decide(PermissionMode::Ask, ToolKind::Shell, "bash", Some(command), &allow, s, None), Verdict::Allow)
    }

    #[test]
    fn an_allowed_command_lets_nothing_else_through() {
        let s = SessionRules::default();
        for ok in ["git status", " git status ", "git status -s", "git status\t--short"] {
            assert!(shell(ok, &["git status"], &s), "{ok}");
        }
        for bad in [
            "git status && x", "git status || x", "git status; x", "git status | x", "git status & x", "git status &",
            "git status $(x)", "git status `x`", "git status (x)", "git status @(x)", "git status {x}", "git status > file",
            "git status >> file", "git status < file", "git status\nx", "git status\r\nx", "git status\rx", "git statusx", "git stat", "x git status",
        ] {
            assert!(!shell(bad, &["git status"], &s), "{bad:?}");
        }
        assert!(!shell("git status", &["", " "], &s));
        // What the user wrote out in full is allowed as it stands.
        assert!(shell("cargo test | tee log", &["cargo test | tee log"], &s));
        assert!(!shell("cargo test | tee log x", &["cargo test | tee log"], &s));
    }

    #[test]
    fn an_answer_for_the_session_covers_what_was_shown() {
        let mut s = SessionRules::default();
        for c in ["cargo test -q", "rm -rf build", "python -c 1", "git push origin main", "cargo test && x"] {
            s.commands.insert(command_key(c));
        }
        for ok in ["cargo test", "cargo test --all", "rm -rf build", "python -c 1", "git push origin main", "cargo test && x"] {
            assert!(shell(ok, &[], &s), "{ok}");
        }
        for bad in ["rm -rf /", "rm -rf build /", "python -c 2", "git push --force", "cargo test && y", "cargo test; y", "cargo testx"] {
            assert!(!shell(bad, &[], &s), "{bad}");
        }
    }

    #[test]
    fn files_outside_the_project_need_an_answer() {
        let top = std::env::temp_dir().join(format!("nyxar-beyond-{}", std::process::id()));
        let (project, other) = (top.join("project"), top.join("project-2"));
        for d in [project.join("src"), project.join(".git"), other.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(other.join("secret"), "x").unwrap();
        let at = |p: &str, edit| beyond(&project.join(p), edit, &project, &[]);
        for inside in ["", ".", "src/a.rs", "new/deep/file", "src/../a", ".gitignore"] {
            assert_eq!(at(inside, true), None, "{inside}");
        }
        for outside in ["..", "../project-2/secret", "src/../../project-2/secret", "../new"] {
            assert!(at(outside, false).is_some(), "{outside}");
        }
        assert!(beyond(&std::env::temp_dir(), false, &project, &[]).is_some());
        // Git's own files can be read, but a change to them can run a program.
        assert_eq!(at(".git/config", false), None);
        assert!(at(".git/config", true).is_some());
        assert!(at(".GIT/hooks/pre-commit", true).is_some());
        // A folder from the config counts as the project.
        for f in [other.display().to_string(), "../project-2".into()] {
            assert_eq!(beyond(&other.join("secret"), true, &project, &[f]), None);
        }

        let secret = at("../project-2/secret", false).unwrap();
        let mut s = SessionRules::default();
        s.tools.insert("edit_file".into());
        let verdict = |mode, kind, s: &SessionRules| decide(mode, kind, "edit_file", None, &[], s, Some(&secret));
        for mode in [PermissionMode::Ask, PermissionMode::AcceptEdits] {
            assert!(matches!(verdict(mode, ToolKind::Read, &s), Verdict::Ask));
            assert!(matches!(verdict(mode, ToolKind::Edit, &s), Verdict::Ask));
        }
        assert!(matches!(verdict(PermissionMode::Plan, ToolKind::Read, &s), Verdict::Ask));
        assert!(matches!(verdict(PermissionMode::Plan, ToolKind::Edit, &s), Verdict::Deny(_)));
        assert!(matches!(verdict(PermissionMode::Bypass, ToolKind::Edit, &s), Verdict::Allow));
        // Leave to read is no leave to write.
        s.reads.insert(secret.parent().unwrap().to_path_buf());
        assert!(matches!(verdict(PermissionMode::Ask, ToolKind::Read, &s), Verdict::Allow));
        assert!(matches!(verdict(PermissionMode::Ask, ToolKind::Edit, &s), Verdict::Ask));
        std::fs::remove_dir_all(&top).ok();
    }

    #[test]
    fn a_link_leads_out_of_the_project() {
        let top = std::env::temp_dir().join(format!("nyxar-link-{}", std::process::id()));
        let (project, other) = (top.join("project"), top.join("other"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let link = project.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, &link).unwrap();
        // A junction needs no administrator rights, unlike a symbolic link.
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&other).output().unwrap().status.success());
        assert!(beyond(&link.join("file"), false, &project, &[]).is_some());
        std::fs::remove_dir(&other).unwrap();
        assert!(beyond(&link, true, &project, &[]).is_some());
        std::fs::remove_dir_all(&top).ok();
    }

    #[cfg(windows)]
    #[test]
    fn a_network_path_is_never_touched_before_the_answer() {
        let cwd = std::env::temp_dir();
        for p in [r"\\nyxar.invalid\share\x", "//nyxar.invalid/share/x", r"\\?\UNC\nyxar.invalid\share\x", r"\\.\PhysicalDrive0"] {
            let t = std::time::Instant::now();
            assert!(beyond(Path::new(p), false, &cwd, &[]).is_some(), "{p}");
            assert!(t.elapsed().as_millis() < 200, "{p}");
        }
    }
}
