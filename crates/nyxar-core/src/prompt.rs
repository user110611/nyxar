//! The system prompt and project instructions.

use std::path::Path;

use crate::permissions::PermissionMode;

/// The git branch of a folder, if it is a repository.
pub fn git_branch(cwd: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(cwd)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let b = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!b.is_empty()).then_some(b)
}

/// Instructions from `NYXAR.md` files: the user's global one, then the
/// project's, from the repository root down to the working directory.
pub fn project_instructions(cwd: &Path) -> String {
    let mut parts = Vec::new();
    if let Ok(dir) = nyxar_config::Config::dir() {
        let p = dir.join("NYXAR.md");
        if let Ok(t) = std::fs::read_to_string(&p) {
            parts.push(format!("<user_instructions path=\"{}\">\n{}\n</user_instructions>", p.display(), t.trim()));
        }
    }
    let mut dirs: Vec<&Path> = cwd.ancestors().collect();
    dirs.reverse();
    for d in dirs {
        for name in ["NYXAR.md", "AGENTS.md"] {
            let p = d.join(name);
            if let Ok(t) = std::fs::read_to_string(&p) {
                parts.push(format!("<project_instructions path=\"{}\">\n{}\n</project_instructions>", p.display(), t.trim()));
                break;
            }
        }
    }
    parts.join("\n\n")
}

pub fn system_prompt(cwd: &Path, mode: PermissionMode) -> String {
    let os = std::env::consts::OS;
    let shell = if cfg!(windows) { "PowerShell" } else { "sh" };
    let date = chrono::Local::now().format("%Y-%m-%d");
    let branch = git_branch(cwd).map(|b| format!("\nGit branch: {b}")).unwrap_or_default();
    let mut p = format!(
        "You are nyxar, a coding agent that works in the user's terminal. You help with software \
engineering: reading and changing code, running commands, debugging and explaining.

# Environment
Working directory: {cwd}
Platform: {os}; shell commands run in {shell}
Date: {date}{branch}

# How to work
- Read the relevant code before changing it. Use glob and grep to find things; use agents for broad research.
- When work splits into parts that do not depend on each other, or the user asks for sub-agents (a message that starts with /agents does), hand the parts out with agents. Check what comes back: a report is not proof.
- When the answer may be newer than your training (versions, changed APIs, news), look it up with web_search and give the links.
- Make the smallest change that does the job, in the style of the surrounding code.
- Use edit_file for changes to existing files; old_string must match the file exactly.
- After a change, run the project's build or tests when that is cheap, and fix what breaks.
- For work with several steps, keep a task list with todo_write.
- Ask the user when a decision is genuinely theirs; otherwise pick a sensible default and say which.
- Never invent file contents, command output or test results. If something failed or was not checked, say so.
- Keep replies short and concrete. The terminal shows Markdown: use it lightly. Refer to code as path:line.
- Do not commit, push or delete data unless the user asks.
- Stay in the working directory. The user has to approve every file outside it.",
        cwd = cwd.display()
    );
    if mode == PermissionMode::Plan {
        p.push_str(
            "\n\n# Plan mode\nPlan mode is on. Explore with read-only tools and make no changes. \
End with a concrete, numbered plan for the user to approve.",
        );
    }
    let extra = project_instructions(cwd);
    if !extra.is_empty() {
        p.push_str("\n\n# Instructions from the user and project\nFollow these where they apply:\n\n");
        p.push_str(&extra);
    }
    p
}

/// For the model that searches the web for another one.
pub fn search_prompt() -> String {
    format!(
        "Today is {}. You search the web for a coding agent. Search before you answer, even if you think you know. \
Report what the pages say on the query: facts, versions, dates, commands and short code samples that matter, \
and where the pages disagree. No introduction and no advice. If the pages do not answer it, say so.",
        chrono::Local::now().format("%Y-%m-%d")
    )
}

pub const ASIDE_PROMPT: &str = "<side_chat>\nFrom here on this is a side chat with the user, next to the \
work above. The work goes on by itself in the main chat: do not continue it and change \
nothing. Answer what the user asks here, briefly and in their language. What was done so far is \
above. If you need to look at the project, read_file, glob and grep work here; nothing else does.\n</side_chat>";

pub const COMPACT_PROMPT: &str = "Summarize the conversation so far so that work can continue from the \
summary alone. Include: the user's goals and constraints, decisions made, files read or changed (with \
paths), commands run and their results, open problems, and the next steps. Be complete but concise.";

pub const TITLE_PROMPT: &str = "Write a title of at most six words for a coding session that starts \
with the message below. Reply with the title only, no quotes or punctuation at the end.";
