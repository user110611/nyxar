//! `nyxar doctor`: checks keys, network and MCP servers.

use std::time::Duration;

use nyxar_config::{Config, ProviderKind, Secrets, mask_key};

const OK: &str = "✓";
const FAIL: &str = "✗";
/// Not in use, which is no problem.
const NONE: &str = "○";

pub async fn run(cfg: &Config) -> String {
    let mut out = String::new();
    let line = |out: &mut String, sign: &str, label: &str, detail: &str| {
        out.push_str(&format!("{sign} {label:<26} {detail}\n"));
    };

    out.push_str(&format!("nyxar {}\n\n", env!("CARGO_PKG_VERSION")));
    match Config::path() {
        Ok(p) => line(&mut out, OK, "config", &format!("{}{}", p.display(), if p.exists() { "" } else { " (not created yet)" })),
        Err(e) => line(&mut out, FAIL, "config", &e.to_string()),
    }
    match Config::data_dir() {
        Ok(p) => line(&mut out, OK, "data", &p.display().to_string()),
        Err(e) => line(&mut out, FAIL, "data", &e.to_string()),
    }
    line(&mut out, OK, "active model", &format!("{} / {} · effort {}", cfg.provider, cfg.model, cfg.effort));
    out.push('\n');

    out.push_str("Providers\n");
    for (id, entry) in &cfg.providers {
        let key = Secrets::get(id, Some(entry));
        let detail = match &key {
            Some((k, src)) => format!("{} ({:?})", mask_key(k), src),
            None if entry.key_optional => "no key needed".into(),
            None if entry.kind == ProviderKind::Anthropic => "no key in nyxar; `ant auth login` or ANTHROPIC_API_KEY also work".into(),
            None => "no key".into(),
        };
        let reachable = if key.is_some() || entry.key_optional {
            let url = entry.base_url.trim_end_matches('/').to_string();
            let probe = if entry.kind == ProviderKind::Anthropic { "https://api.anthropic.com".to_string() } else { url };
            let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build();
            match client {
                Ok(c) => match c.get(&probe).send().await {
                    Ok(_) => " · reachable",
                    Err(_) => " · not reachable",
                },
                Err(_) => "",
            }
        } else {
            ""
        };
        let sign = match reachable {
            // Providers nobody set up are fine.
            "" if key.is_none() && !entry.key_optional => NONE,
            // A local server is often just not started.
            " · not reachable" if key.is_none() => NONE,
            " · not reachable" => FAIL,
            _ => OK,
        };
        line(&mut out, sign, &format!("  {id}"), &format!("{detail}{reachable}"));
    }

    out.push_str("\nMCP servers\n");
    if cfg.mcp_servers.is_empty() {
        out.push_str("  none configured\n");
    }
    for (name, s) in &cfg.mcp_servers {
        if !s.enabled {
            line(&mut out, NONE, &format!("  {name}"), "disabled");
            continue;
        }
        let mut one = std::collections::BTreeMap::new();
        one.insert(name.clone(), (s.command.clone(), s.args.clone(), s.env.clone()));
        let hub = tokio::time::timeout(Duration::from_secs(20), nyxar_mcp::McpHub::start(&one)).await;
        match hub {
            Ok(h) if h.errors.is_empty() => line(&mut out, OK, &format!("  {name}"), &format!("{} tools", h.tools().len())),
            Ok(h) => line(&mut out, FAIL, &format!("  {name}"), &h.errors.join("; ")),
            Err(_) => line(&mut out, FAIL, &format!("  {name}"), "timed out"),
        }
    }

    out.push_str("\nTools\n");
    for (tool, args) in [("git", "--version"), ("rg", "--version")] {
        let ok = std::process::Command::new(tool).arg(args).output().map(|o| o.status.success()).unwrap_or(false);
        line(&mut out, if ok { OK } else { NONE }, &format!("  {tool}"), if ok { "found" } else { "not found (optional)" });
    }
    out
}
