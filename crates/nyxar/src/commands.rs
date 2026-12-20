//! Slash commands, built in and custom.

use std::path::Path;

pub struct Command {
    pub name: String,
    pub description: String,
    /// For custom commands: the prompt template.
    pub template: Option<String>,
}

const BUILTIN: &[(&str, &str)] = &[
    ("help", "Keys and commands"),
    ("login", "Connect a provider and its API key"),
    ("logout", "Remove the active provider's key"),
    ("model", "Switch model and effort"),
    ("effort", "Set reasoning effort: low, medium, high, xhigh, max"),
    ("mode", "Permission mode: ask, auto, plan, bypass"),
    ("plan", "Toggle plan mode (read only)"),
    ("resume", "Open a past session"),
    ("new", "Start a new session"),
    ("fork", "Copy this session and continue in the copy"),
    ("rewind", "Undo files and conversation to an earlier prompt"),
    ("compact", "Summarize the conversation to free context"),
    ("btw", "Ask a side question without adding it to the context"),
    ("compare", "Ask the same question to two models"),
    ("cost", "Tokens and cost of this session"),
    ("usage", "Usage by day and model"),
    ("todos", "Show the task list"),
    ("diff", "Show uncommitted git changes"),
    ("commit", "Commit changes with a written message"),
    ("init", "Write a NYXAR.md for this project"),
    ("title", "Rename this session"),
    ("export", "Save this session as Markdown"),
    ("mcp", "MCP servers and their tools"),
    ("permissions", "Allowed tools and commands"),
    ("profile", "Switch to a named profile"),
    ("theme", "Switch between dark and light"),
    ("lang", "Interface language: en, ru"),
    ("doctor", "Check keys, network and MCP"),
    ("config", "Show the config file path"),
    ("clear", "Clear the screen"),
    ("quit", "Exit nyxar"),
];

/// Built-in commands plus Markdown files from `.nyxar/commands` in the
/// project and `commands` in the config folder.
pub fn all(cwd: &Path) -> Vec<Command> {
    let mut out: Vec<Command> = BUILTIN
        .iter()
        .map(|(n, d)| Command { name: (*n).into(), description: (*d).into(), template: None })
        .collect();
    let mut dirs = vec![cwd.join(".nyxar").join("commands")];
    if let Ok(d) = nyxar_config::Config::dir() {
        dirs.push(d.join("commands"));
    }
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let Some(name) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            if out.iter().any(|c| c.name == name) {
                continue;
            }
            let Ok(body) = std::fs::read_to_string(&p) else { continue };
            let description = body
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim_start_matches('#').trim().chars().take(60).collect())
                .unwrap_or_else(|| "Custom command".into());
            out.push(Command { name: name.to_string(), description, template: Some(body) });
        }
    }
    out
}

/// Commands whose name starts with what was typed after `/`.
pub fn matching<'a>(cmds: &'a [Command], typed: &str) -> Vec<&'a Command> {
    let t = typed.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_lowercase();
    let mut v: Vec<&Command> = cmds.iter().filter(|c| c.name.starts_with(&t)).collect();
    if v.is_empty() {
        v = cmds.iter().filter(|c| fuzzy(&c.name, &t)).collect();
    }
    v
}

/// True when the letters of `needle` appear in `hay` in order.
pub fn fuzzy(hay: &str, needle: &str) -> bool {
    let mut it = hay.chars().flat_map(char::to_lowercase);
    needle.chars().flat_map(char::to_lowercase).all(|c| it.any(|h| h == c))
}

/// Fills `$ARGUMENTS` in a custom command.
pub fn expand(template: &str, args: &str) -> String {
    if template.contains("$ARGUMENTS") {
        template.replace("$ARGUMENTS", args)
    } else if args.is_empty() {
        template.to_string()
    } else {
        format!("{template}\n\n{args}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_prefix_then_fuzzy() {
        let cmds = all(Path::new("."));
        assert_eq!(matching(&cmds, "/mod")[0].name, "model");
        assert!(matching(&cmds, "/rsm").iter().any(|c| c.name == "resume"));
    }

    #[test]
    fn expands_arguments() {
        assert_eq!(expand("Review $ARGUMENTS", "main.rs"), "Review main.rs");
    }
}
