//! A small Model Context Protocol client over stdio.
//!
//! nyxar starts each configured server as a child process, lists its tools
//! and forwards tool calls from the model to it.

use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, oneshot};

const PROTOCOL_VERSION: &str = "2025-06-18";

#[derive(Debug, Clone)]
pub struct McpTool {
    pub server: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

impl McpTool {
    /// The name the model sees: `mcp__<server>__<tool>`.
    pub fn qualified_name(&self) -> String {
        format!("mcp__{}__{}", self.server, self.name)
    }
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

pub struct McpClient {
    pub name: String,
    stdin: Mutex<ChildStdin>,
    pending: Pending,
    next_id: AtomicU64,
    _child: Mutex<Child>,
}

impl McpClient {
    pub async fn spawn(name: &str, command: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<Arc<Self>> {
        let mut cmd = if cfg!(windows) {
            // Lets `npx` and other .cmd shims start on Windows.
            let mut c = Command::new("cmd");
            c.arg("/C").arg(command);
            c
        } else {
            Command::new(command)
        };
        cmd.args(args)
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd.spawn().with_context(|| format!("starting MCP server {name}"))?;
        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));

        let reader_pending = pending.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(id) = v["id"].as_u64()
                    && (v.get("result").is_some() || v.get("error").is_some())
                    && let Some(tx) = reader_pending.lock().await.remove(&id)
                {
                    let _ = tx.send(v);
                }
            }
        });

        let client = Arc::new(Self {
            name: name.to_string(),
            stdin: Mutex::new(stdin),
            pending,
            next_id: AtomicU64::new(1),
            _child: Mutex::new(child),
        });
        client
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "nyxar", "version": env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        client.notify("notifications/initialized", json!({})).await?;
        Ok(client)
    }

    async fn send(&self, msg: &Value) -> Result<()> {
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(msg.to_string().as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await?;
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params})).await
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        let reply = tokio::time::timeout(Duration::from_secs(120), rx)
            .await
            .map_err(|_| anyhow!("MCP server {} did not answer {method}", self.name))?
            .map_err(|_| anyhow!("MCP server {} closed", self.name))?;
        if let Some(err) = reply.get("error") {
            bail!("MCP {}: {}", self.name, err["message"].as_str().unwrap_or("error"));
        }
        Ok(reply["result"].clone())
    }

    pub async fn list_tools(&self) -> Result<Vec<McpTool>> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let r = self.request("tools/list", params).await?;
            for t in r["tools"].as_array().cloned().unwrap_or_default() {
                tools.push(McpTool {
                    server: self.name.clone(),
                    name: t["name"].as_str().unwrap_or_default().to_string(),
                    description: t["description"].as_str().unwrap_or_default().to_string(),
                    input_schema: if t["inputSchema"].is_object() {
                        t["inputSchema"].clone()
                    } else {
                        json!({"type": "object", "properties": {}})
                    },
                });
            }
            match r["nextCursor"].as_str() {
                Some(c) if !c.is_empty() => cursor = Some(c.to_string()),
                _ => break,
            }
        }
        Ok(tools)
    }

    /// Calls a tool. Returns its text and whether it reported an error.
    pub async fn call_tool(&self, name: &str, args: Value) -> Result<(String, bool)> {
        let r = self.request("tools/call", json!({"name": name, "arguments": args})).await?;
        let is_error = r["isError"].as_bool().unwrap_or(false);
        let mut text = String::new();
        for c in r["content"].as_array().cloned().unwrap_or_default() {
            match c["type"].as_str() {
                Some("text") => {
                    text.push_str(c["text"].as_str().unwrap_or_default());
                    text.push('\n');
                }
                Some(other) => text.push_str(&format!("[{other} content]\n")),
                None => {}
            }
        }
        if text.is_empty() && r["structuredContent"].is_object() {
            text = r["structuredContent"].to_string();
        }
        Ok((text.trim_end().to_string(), is_error))
    }
}

/// All running MCP servers and their tools.
#[derive(Default)]
pub struct McpHub {
    clients: BTreeMap<String, Arc<McpClient>>,
    tools: Vec<McpTool>,
    pub errors: Vec<String>,
}

impl McpHub {
    /// Starts every enabled server. Failures are collected, not fatal.
    pub async fn start(servers: &BTreeMap<String, (String, Vec<String>, BTreeMap<String, String>)>) -> Self {
        let mut hub = McpHub::default();
        for (name, (command, args, env)) in servers {
            match McpClient::spawn(name, command, args, env).await {
                Ok(c) => match c.list_tools().await {
                    Ok(t) => {
                        hub.tools.extend(t);
                        hub.clients.insert(name.clone(), c);
                    }
                    Err(e) => hub.errors.push(format!("{name}: {e}")),
                },
                Err(e) => hub.errors.push(format!("{name}: {e}")),
            }
        }
        hub
    }

    pub fn tools(&self) -> &[McpTool] {
        &self.tools
    }

    pub fn servers(&self) -> Vec<(String, usize)> {
        self.clients
            .keys()
            .map(|n| (n.clone(), self.tools.iter().filter(|t| &t.server == n).count()))
            .collect()
    }

    /// Calls a tool by its qualified name.
    pub async fn call(&self, qualified: &str, args: Value) -> Result<(String, bool)> {
        let rest = qualified.strip_prefix("mcp__").context("not an MCP tool")?;
        let (server, tool) = rest.split_once("__").context("bad MCP tool name")?;
        let client = self.clients.get(server).with_context(|| format!("MCP server {server} is not running"))?;
        client.call_tool(tool, args).await
    }
}
