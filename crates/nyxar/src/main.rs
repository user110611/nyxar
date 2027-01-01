//! nyxar: an agentic coding CLI for any LLM.

mod app;
mod attach;
mod card;
mod clip;
mod code;
mod commands;
mod dictate;
#[cfg(windows)]
mod console;
mod doctor;
mod i18n;
mod input;
mod italian;
mod keys;
mod mic;
mod pet;
mod recount;
mod select;
mod settings;
mod side;
mod signin;
mod speech;
mod text;
mod theme;
mod ui;
mod update;
mod voice;

use std::io::Write;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, MouseEventKind,
};
use futures::StreamExt;
use nyxar_config::Config;
use nyxar_core::{Agent, AgentEvent, Decision, PermissionMode};
use nyxar_store::Store;
use serde_json::json;
use tokio::sync::mpsc;

use app::{App, UiMsg, make_provider, make_team};

#[derive(Parser)]
#[command(name = "nyxar", version, about = "Agentic coding CLI for any LLM")]
struct Cli {
    /// Run one prompt without the interface and print the answer.
    #[arg(short = 'p', long = "print")]
    print: Option<String>,
    /// With -p: print events as JSON lines.
    #[arg(long)]
    json: bool,
    /// With -p: the models from `team` in the config work along.
    #[arg(long, requires = "print")]
    team: bool,
    /// Continue the latest session in this folder.
    #[arg(short = 'c', long = "continue")]
    cont: bool,
    /// Resume a session by id.
    #[arg(short = 'r', long)]
    resume: Option<String>,
    /// Model to use, e.g. claude-opus-5-5.
    #[arg(short = 'm', long)]
    model: Option<String>,
    /// Provider id from the config, e.g. anthropic, openai, ollama.
    #[arg(long)]
    provider: Option<String>,
    /// Profile from the config.
    #[arg(long)]
    profile: Option<String>,
    /// ask, auto, plan or bypass.
    #[arg(long = "permission-mode")]
    permission_mode: Option<String>,
    /// Reasoning effort: low, medium, high, xhigh, max, ultracode.
    #[arg(long)]
    effort: Option<String>,
    /// Stop when this session has cost this many US dollars.
    #[arg(long)]
    budget: Option<f64>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Check keys, network and MCP servers.
    Doctor,
    /// Sign in with an account in the browser, without an API key.
    Login {
        /// openrouter or chatgpt.
        #[arg(default_value = signin::PROVIDER)]
        provider: String,
        /// Sign in to another ChatGPT account than before.
        #[arg(long)]
        other: bool,
    },
    /// Install the latest version from GitHub.
    Update,
    /// List recent sessions.
    Sessions,
    /// Print the config file path.
    Config,
}

fn main() -> Result<()> {
    update::init();
    let runtime = tokio::runtime::Runtime::new()?;
    let end = runtime.block_on(run(Cli::parse()));
    nyxar_providers::chatgpt::finish_renewal();
    let restart = end?;
    // Nothing of this version may go on next to the new one.
    runtime.shutdown_timeout(Duration::from_secs(2));
    restart.map_or(Ok(()), |args| update::restart(&args))
}

/// Returns the arguments to start the updated nyxar with, after an update.
async fn run(cli: Cli) -> Result<Option<Vec<String>>> {
    let first_run = !Config::exists();
    let mut cfg = Config::load()?;
    if let Some(p) = &cli.profile {
        cfg.apply_profile(p)?;
    }
    if let Some(p) = &cli.provider {
        cfg.provider = p.clone();
    }
    if let Some(m) = &cli.model {
        cfg.model = m.clone();
    }
    if let Some(m) = &cli.permission_mode {
        cfg.permission_mode = m.clone();
    }
    if let Some(e) = &cli.effort {
        cfg.effort = e.clone();
    }
    if cli.budget.is_some() {
        cfg.budget_usd = cli.budget;
    }
    if first_run && let Some(l) = std::env::var("LANG").ok().and_then(|l| i18n::known(&l)) {
        cfg.language = l.into();
    }
    i18n::set_language(&cfg.language);

    match cli.command {
        Some(Cmd::Doctor) => {
            print!("{}", doctor::run(&cfg).await);
            return Ok(None);
        }
        Some(Cmd::Login { provider, other }) => return signin::in_terminal(&mut cfg, &provider, other).await.map(|()| None),
        Some(Cmd::Update) => {
            let Some(version) = update::check().await? else {
                println!("nyxar {} · {}", update::CURRENT, i18n::tr("this is the latest version", "это последняя версия"));
                return Ok(None);
            };
            update::install(&version, |percent| {
                print!("\rnyxar {version} · {percent}% ");
                let _ = std::io::stdout().flush();
            })
            .await?;
            println!("\rnyxar {} → {version} · {}", update::CURRENT, update::notes_url(&version));
            return Ok(None);
        }
        Some(Cmd::Config) => {
            println!("{}", Config::path()?.display());
            return Ok(None);
        }
        Some(Cmd::Sessions) => {
            let store = open_store()?;
            for s in store.list("", None, 30)? {
                println!("{}  {:<40}  {}  {}", &s.id[..8], text::ellipsize(&s.title, 40), s.updated_at.format("%Y-%m-%d %H:%M"), s.cwd);
            }
            return Ok(None);
        }
        None => {}
    }

    let cwd = std::env::current_dir()?;
    let store = open_store()?;

    if let Some(prompt) = cli.print {
        // Git Bash would turn a /team in the prompt into a path.
        let prompt = if cli.team && commands::team_task(&prompt).is_none() { format!("/team {prompt}") } else { prompt };
        return headless(cfg, store, cwd, prompt, cli.json, cli.cont).await.map(|()| None);
    }

    if first_run {
        // Write the defaults so the user has a file to edit.
        let _ = cfg.save();
    }
    run_tui(cfg, store, cwd, cli.cont, cli.resume, first_run).await
}

fn open_store() -> Result<Store> {
    Store::open(&Config::data_dir()?.join("sessions.db"))
}

async fn run_tui(cfg: Config, store: Store, cwd: std::path::PathBuf, cont: bool, resume: Option<String>, first_run: bool) -> Result<Option<Vec<String>>> {
    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<UiMsg>();
    let mut app = App::new(cfg, store, cwd.clone(), ui_tx);
    app.config_path = Some(Config::path()?);
    app.next_check = Some(std::time::Instant::now());
    if first_run && matches!(app.overlay, app::Overlay::None) {
        app.open_login();
    }
    if let Some(id) = resume {
        let full = app.store.list("", None, 1000)?.into_iter().find(|s| s.id.starts_with(&id)).map(|s| s.id);
        match full {
            Some(id) => app.resume(&id).await,
            None => eprintln!("no session {id}"),
        }
    } else if cont && let Some(s) = app.store.latest_in(&cwd.display().to_string())? {
        app.resume(&s.id).await;
    }

    app.greet_after_update();

    let mut terminal = ratatui::init();
    let _ = crossterm::execute!(std::io::stdout(), EnableBracketedPaste);
    let enhanced = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    if enhanced {
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::event::PushKeyboardEnhancementFlags(crossterm::event::KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES | crossterm::event::KeyboardEnhancementFlags::REPORT_EVENT_TYPES)
        );
    }

    #[cfg(windows)]
    let mut console = console::Console::start()?;
    #[cfg(windows)]
    let events = &mut console.events;
    #[cfg(not(windows))]
    let events = &mut crossterm::event::EventStream::new();
    app.pet.dress();
    let mut tick = tokio::time::interval(Duration::from_millis(90));
    let mut mouse = false;
    let mut dirty = true;
    let result: Result<()> = async {
        loop {
            if app.cfg.mouse != mouse {
                mouse = app.cfg.mouse;
                let _ = if mouse {
                    crossterm::execute!(std::io::stdout(), EnableMouseCapture)
                } else {
                    crossterm::execute!(std::io::stdout(), DisableMouseCapture)
                };
            }
            if std::mem::replace(&mut dirty, true) {
                terminal.draw(|f| ui::draw(f, &mut app))?;
            }
            tokio::select! {
                ev = events.next() => {
                    match ev {
                        // The pointer moving about changes nothing on screen.
                        Some(Ok(Event::Mouse(m))) if m.kind == MouseEventKind::Moved => {
                            dirty = false;
                        }
                        Some(Ok(e)) => app.on_event(e).await,
                        Some(Err(e)) => return Err(e.into()),
                        None => break,
                    }
                }
                Some(msg) = ui_rx.recv() => {
                    app.on_msg(msg);
                    // Drain whatever else arrived, to draw once.
                    while let Ok(m) = ui_rx.try_recv() {
                        app.on_msg(m);
                    }
                    app.send_spoken().await;
                }
                _ = tick.tick() => {
                    dirty = app.on_tick();
                    if app.is_running() || app.side_is_busy() || app.card_is_busy() || matches!(&app.overlay, app::Overlay::Picker(p) if p.loading > 0) {
                        app.tick = app.tick.wrapping_add(1);
                        dirty = true;
                    }
                }
            }
            if app.quit || app.restart {
                break;
            }
        }
        Ok(())
    }
    .await;

    if enhanced {
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::PopKeyboardEnhancementFlags);
    }
    if mouse {
        let _ = crossterm::execute!(std::io::stdout(), DisableMouseCapture);
    }
    let _ = crossterm::execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    #[cfg(windows)]
    console.stop();
    if app.restart {
        return result.map(|()| Some(app.restart_args()));
    }
    if let Some(id) = &app.session_id {
        println!("nyxar · session {} · resume with: nyxar -r {}", if app.title.is_empty() { "saved" } else { &app.title }, &id[..8]);
    }
    result.map(|()| None)
}

/// `nyxar -p`: one prompt, no interface. Tools that need permission are
/// denied unless the permission mode allows them.
async fn headless(cfg: Config, store: Store, cwd: std::path::PathBuf, prompt: String, json_out: bool, cont: bool) -> Result<()> {
    let provider = make_provider(&cfg, &cfg.provider)?;
    let mut agent = Agent::new(provider, &cfg.provider, &cfg.model, cwd.clone());
    agent.effort = cfg.effort.clone();
    agent.mode.set(PermissionMode::parse(&cfg.permission_mode));
    agent.allow_commands = cfg.allow_commands.clone();
    agent.allow_folders = cfg.allow_folders.clone();
    agent.hooks = cfg.hooks.clone();
    agent.budget_usd = cfg.budget_usd;
    agent.temperature = cfg.temperature;
    agent.searcher = Some(app::find_searcher(&cfg));
    nyxar_core::set_limits(&cfg.context_windows, &cfg.max_tokens);
    nyxar_core::set_prices(&cfg.prices, &cfg.cache_prices);

    let mut session = None;
    if cont && let Some(s) = store.latest_in(&cwd.display().to_string())? {
        agent.messages = store.load_messages(&s.id)?;
        agent.rebuild_checkpoints();
        session = Some(s.id);
    }
    let session_id = match session {
        Some(id) => id,
        None => store.create_session(&cwd.display().to_string(), &nyxar_core::prompt::git_branch(&cwd).unwrap_or_default(), &cfg.provider, &cfg.model)?,
    };

    let mut mates = Vec::new();
    if commands::team_task(&prompt).is_some() {
        let (team, problems) = make_team(&cfg);
        problems.iter().for_each(|p| eprintln!("{p}"));
        anyhow::ensure!(!team.is_empty(), "nobody is in the team: pick models with /team in nyxar, or set team = [\"provider/model\"] in the config");
        mates = team;
    }

    let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
    let message = nyxar_providers::user_text(&prompt);
    let run = tokio::spawn(async move {
        agent.run_with_team(message, mates, tx).await;
        agent
    });

    let mut final_text = String::new();
    let mut stdout = std::io::stdout();
    let mut code = 0;
    let mut finished = std::collections::HashSet::new();
    loop {
        let ev = tokio::select! {
            ev = rx.recv() => ev,
            // Stopped from here, so that the command it runs stops too.
            _ = tokio::signal::ctrl_c() => {
                run.abort();
                let _ = run.await;
                nyxar_providers::chatgpt::finish_renewal();
                std::process::exit(130);
            }
        };
        let Some(ev) = ev else { break };
        match ev {
            AgentEvent::Text(t) => {
                if json_out {
                    final_text.push_str(&t);
                } else {
                    print!("{t}");
                    let _ = stdout.flush();
                }
            }
            AgentEvent::Permission(req) => {
                if json_out {
                    println!("{}", json!({"type": "permission_denied", "tool": req.tool, "summary": req.summary}));
                } else {
                    let way = if req.outside.is_some() { "add the folder to allow_folders or use --permission-mode bypass" } else { "use --permission-mode auto or bypass" };
                    eprintln!("\n[denied {}: {} — {way}]", req.tool, req.summary);
                }
                let _ = req.reply.send(Decision::Deny(Some("Not allowed in non-interactive mode.".into())));
            }
            AgentEvent::ToolStart { name, summary, .. } => {
                if json_out {
                    println!("{}", json!({"type": "tool_start", "tool": name, "summary": summary}));
                } else {
                    eprintln!("\n· {name} {summary}");
                }
            }
            AgentEvent::ToolEnd { name, ok, summary, .. } => {
                if json_out {
                    println!("{}", json!({"type": "tool_end", "tool": name, "ok": ok, "summary": summary}));
                }
            }
            AgentEvent::Team { id, mates } => {
                for m in mates {
                    let Some(ok) = m.done.filter(|_| finished.insert((id.clone(), m.name.clone()))) else { continue };
                    if json_out {
                        let files: Vec<&str> = m.files().into_iter().map(|f| f.0).collect();
                        println!("{}", json!({"type": "teammate", "name": m.name, "task": m.task, "ok": ok, "files": files, "report": m.report, "tokens": m.tokens, "cost_usd": m.cost}));
                    } else {
                        eprintln!("  {} {}: {}", if ok { "✓" } else { "✗" }, m.name, if ok { &m.task } else { &m.report });
                    }
                }
            }
            AgentEvent::Message(m) => {
                let _ = store.append_message(&session_id, &m);
            }
            AgentEvent::HistoryReplaced(ms) => {
                let _ = store.replace_messages(&session_id, &ms);
            }
            AgentEvent::Usage { model, turn, cost_usd, .. } => {
                let _ = store.add_usage(&session_id, &model, recount::noted(&turn), cost_usd);
            }
            AgentEvent::Error(e) => {
                code = 1;
                if json_out {
                    println!("{}", json!({"type": "error", "message": e}));
                } else {
                    eprintln!("\nerror: {e}");
                }
            }
            AgentEvent::Waiting { secs, .. } if !json_out => eprintln!("\nrate limit; trying again in {secs}s"),
            AgentEvent::Notice(n) | AgentEvent::Warning(n) if !json_out => eprintln!("\n{n}"),
            _ => {}
        }
    }
    let agent = run.await?;
    if json_out {
        println!(
            "{}",
            json!({
                "type": "result",
                "session_id": session_id,
                "text": final_text,
                "cost_usd": agent.total_cost,
                // All of the input, as the chat counts it.
                "input_tokens": agent.total_usage.context_tokens() - agent.total_usage.output_tokens,
                "cached_tokens": agent.total_usage.cache_read_tokens,
                "output_tokens": agent.total_usage.output_tokens,
            })
        );
    } else {
        println!();
    }
    if let Some(t) = nyxar_core::generate_title(&agent.provider, cfg.small_model.as_deref().unwrap_or(&agent.model), &prompt).await {
        let _ = store.set_title(&session_id, &t);
    }
    std::process::exit(code);
}

#[cfg(test)]
mod film;
#[cfg(test)]
mod shot;
