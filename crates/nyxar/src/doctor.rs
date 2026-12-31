//! `nyxar doctor`: checks keys, network and MCP servers.

use std::time::Duration;

use crate::i18n::tr;
use nyxar_config::{Config, ProviderKind, mask_key};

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
        Ok(p) => line(&mut out, OK, tr("config", "настройки"), &format!("{}{}", p.display(), if p.exists() { "" } else { tr(" (not created yet)", " (ещё не создан)") })),
        Err(e) => line(&mut out, FAIL, tr("config", "настройки"), &e.to_string()),
    }
    match Config::data_dir() {
        Ok(p) => line(&mut out, OK, tr("data", "данные"), &p.display().to_string()),
        Err(e) => line(&mut out, FAIL, tr("data", "данные"), &e.to_string()),
    }
    line(&mut out, OK, tr("active model", "модель"), &format!("{} / {} · effort {}", cfg.provider, cfg.model, cfg.effort));
    out.push('\n');

    out.push_str(tr("Providers\n", "Провайдеры\n"));
    for (id, entry) in &cfg.providers {
        let key = crate::signin::key(id, entry);
        let detail = match &key {
            // People show this text to others, so it does not say who.
            Some(_) if entry.kind == ProviderKind::ChatGpt => tr("signed in", "вход выполнен").into(),
            Some((k, src)) => format!("{} ({:?})", mask_key(k), src),
            None if entry.key_optional => tr("no key needed", "ключ не нужен").into(),
            None if crate::signin::offered(id, entry) => tr("not connected; /login signs you in in the browser", "не подключён; вход в браузере через /login").into(),
            None if crate::signin::key_page(id, entry).is_some() => tr("no key; /login opens the page for one in the browser", "нет ключа; /login откроет в браузере страницу, где его создать").into(),
            None => tr("no key", "нет ключа").into(),
        };
        let gone = tr(" · not reachable", " · недоступен");
        let reachable = if key.is_some() || entry.key_optional {
            let url = entry.base_url.trim_end_matches('/').to_string();
            let probe = if entry.kind == ProviderKind::Anthropic { "https://api.anthropic.com".to_string() } else { url };
            let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build();
            match client {
                Ok(c) => match c.get(&probe).send().await {
                    Ok(_) => tr(" · reachable", " · на связи"),
                    Err(_) => gone,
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
            r if r == gone && key.is_none() => NONE,
            r if r == gone => FAIL,
            _ => OK,
        };
        line(&mut out, sign, &format!("  {id}"), &format!("{detail}{reachable}"));
    }

    out.push_str(tr("\nMCP servers\n", "\nMCP-серверы\n"));
    if cfg.mcp_servers.is_empty() {
        out.push_str(tr("  none configured\n", "  не настроены\n"));
    }
    for (name, s) in &cfg.mcp_servers {
        if !s.enabled {
            line(&mut out, NONE, &format!("  {name}"), tr("disabled", "выключен"));
            continue;
        }
        let mut one = std::collections::BTreeMap::new();
        one.insert(name.clone(), (s.command.clone(), s.args.clone(), s.env.clone()));
        let hub = tokio::time::timeout(Duration::from_secs(20), nyxar_mcp::McpHub::start(&one)).await;
        match hub {
            Ok(h) if h.errors.is_empty() => line(&mut out, OK, &format!("  {name}"), &format!("{} tools", h.tools().len())),
            Ok(h) => line(&mut out, FAIL, &format!("  {name}"), &h.errors.join("; ")),
            Err(_) => line(&mut out, FAIL, &format!("  {name}"), tr("timed out", "не ответил вовремя")),
        }
    }

    out.push_str(tr("\nTools\n", "\nПрограммы\n"));
    for (tool, args) in [("git", "--version"), ("rg", "--version")] {
        let ok = std::process::Command::new(tool).arg(args).output().map(|o| o.status.success()).unwrap_or(false);
        line(&mut out, if ok { OK } else { NONE }, &format!("  {tool}"), if ok { tr("found", "есть") } else { tr("not found (optional)", "нет (необязательно)") });
    }
    out
}
