//! Session history in SQLite: list, search, resume, fork, rename, delete and
//! export conversations.

use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub branch: String,
    pub provider: String,
    pub model: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub message_count: u64,
}

pub struct Store {
    conn: Connection,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL DEFAULT '',
    cwd TEXT NOT NULL DEFAULT '',
    branch TEXT NOT NULL DEFAULT '',
    provider TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    cost_usd REAL NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS messages (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (session_id, seq)
);
CREATE INDEX IF NOT EXISTS sessions_updated ON sessions(updated_at DESC);
CREATE TABLE IF NOT EXISTS input_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    cwd TEXT NOT NULL,
    text TEXT NOT NULL
);
"#;

fn now() -> String {
    Utc::now().to_rfc3339()
}

fn parse_time(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).map(|d| d.with_timezone(&Utc)).unwrap_or_else(|_| Utc::now())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    pub fn create_session(&self, cwd: &str, branch: &str, provider: &str, model: &str) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let t = now();
        self.conn.execute(
            "INSERT INTO sessions (id, cwd, branch, provider, model, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, cwd, branch, provider, model, t],
        )?;
        Ok(id)
    }

    pub fn append_message(&self, session_id: &str, message: &Value) -> Result<()> {
        let seq: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), -1) + 1 FROM messages WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO messages (session_id, seq, body) VALUES (?1, ?2, ?3)",
            params![session_id, seq, message.to_string()],
        )?;
        self.conn.execute("UPDATE sessions SET updated_at = ?2 WHERE id = ?1", params![session_id, now()])?;
        Ok(())
    }

    /// Replaces the whole history (after /compact or /rewind).
    pub fn replace_messages(&self, session_id: &str, messages: &[Value]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM messages WHERE session_id = ?1", params![session_id])?;
        for (i, m) in messages.iter().enumerate() {
            tx.execute(
                "INSERT INTO messages (session_id, seq, body) VALUES (?1, ?2, ?3)",
                params![session_id, i as i64, m.to_string()],
            )?;
        }
        tx.execute("UPDATE sessions SET updated_at = ?2 WHERE id = ?1", params![session_id, now()])?;
        tx.commit()?;
        Ok(())
    }

    pub fn load_messages(&self, session_id: &str) -> Result<Vec<Value>> {
        let mut stmt = self.conn.prepare("SELECT body FROM messages WHERE session_id = ?1 ORDER BY seq")?;
        let rows = stmt.query_map(params![session_id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    pub fn set_title(&self, session_id: &str, title: &str) -> Result<()> {
        self.conn.execute("UPDATE sessions SET title = ?2 WHERE id = ?1", params![session_id, title])?;
        Ok(())
    }

    pub fn set_model(&self, session_id: &str, provider: &str, model: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET provider = ?2, model = ?3 WHERE id = ?1",
            params![session_id, provider, model],
        )?;
        Ok(())
    }

    pub fn add_usage(&self, session_id: &str, input: u64, output: u64, cost: f64) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET input_tokens = input_tokens + ?2, output_tokens = output_tokens + ?3, cost_usd = cost_usd + ?4 WHERE id = ?1",
            params![session_id, input as i64, output as i64, cost],
        )?;
        Ok(())
    }

    pub fn delete_session(&self, session_id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM sessions WHERE id = ?1", params![session_id])?;
        Ok(())
    }

    /// Copies a session and its messages under a new id.
    pub fn fork_session(&self, session_id: &str) -> Result<String> {
        let meta = self.get(session_id)?.context("no such session")?;
        let id = self.create_session(&meta.cwd, &meta.branch, &meta.provider, &meta.model)?;
        self.set_title(&id, &format!("{} (fork)", meta.title))?;
        self.replace_messages(&id, &self.load_messages(session_id)?)?;
        Ok(id)
    }

    pub fn get(&self, session_id: &str) -> Result<Option<SessionMeta>> {
        let sql = format!("{} WHERE s.id = ?1 GROUP BY s.id", Self::SELECT);
        Ok(self.conn.query_row(&sql, params![session_id], Self::row).optional()?)
    }

    const SELECT: &'static str = "SELECT s.id, s.title, s.cwd, s.branch, s.provider, s.model, s.created_at, s.updated_at, s.input_tokens, s.output_tokens, s.cost_usd, COUNT(m.seq) FROM sessions s LEFT JOIN messages m ON m.session_id = s.id";

    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SessionMeta> {
        Ok(SessionMeta {
            id: r.get(0)?,
            title: r.get(1)?,
            cwd: r.get(2)?,
            branch: r.get(3)?,
            provider: r.get(4)?,
            model: r.get(5)?,
            created_at: parse_time(&r.get::<_, String>(6)?),
            updated_at: parse_time(&r.get::<_, String>(7)?),
            input_tokens: r.get::<_, i64>(8)? as u64,
            output_tokens: r.get::<_, i64>(9)? as u64,
            cost_usd: r.get(10)?,
            message_count: r.get::<_, i64>(11)? as u64,
        })
    }

    /// Sessions, newest first. `query` matches titles and message text.
    pub fn list(&self, query: &str, cwd: Option<&str>, limit: usize) -> Result<Vec<SessionMeta>> {
        let like = format!("%{}%", query.replace('%', "\\%").replace('_', "\\_"));
        let sql = format!(
            "{} WHERE (?1 = '' OR s.title LIKE ?2 ESCAPE '\\' OR EXISTS (SELECT 1 FROM messages x WHERE x.session_id = s.id AND x.body LIKE ?2 ESCAPE '\\')) \
             AND (?3 IS NULL OR s.cwd = ?3) GROUP BY s.id HAVING COUNT(m.seq) > 0 ORDER BY s.updated_at DESC LIMIT ?4",
            Self::SELECT
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![query, like, cwd, limit as i64], Self::row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn count(&self) -> Result<u64> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))? as u64)
    }

    /// The most recent session in a folder, for `nyxar -c`.
    pub fn latest_in(&self, cwd: &str) -> Result<Option<SessionMeta>> {
        Ok(self.list("", Some(cwd), 1)?.into_iter().next())
    }

    pub fn push_input(&self, cwd: &str, text: &str) -> Result<()> {
        self.conn.execute("INSERT INTO input_history (cwd, text) VALUES (?1, ?2)", params![cwd, text])?;
        Ok(())
    }

    /// Previously typed prompts, oldest first.
    pub fn input_history(&self, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT text FROM (SELECT id, text FROM input_history ORDER BY id DESC LIMIT ?1) ORDER BY id")?;
        let rows = stmt.query_map(params![limit as i64], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Usage totals per day and model, newest first: (day, model, input, output, cost).
    pub fn usage_by_day(&self, days: u32) -> Result<Vec<(String, String, u64, u64, f64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT substr(updated_at, 1, 10) AS day, model, SUM(input_tokens), SUM(output_tokens), SUM(cost_usd) \
             FROM sessions WHERE updated_at >= date('now', ?1) GROUP BY day, model ORDER BY day DESC",
        )?;
        let rows = stmt.query_map(params![format!("-{days} days")], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64, r.get::<_, i64>(3)? as u64, r.get(4)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

/// Renders a session as Markdown.
pub fn export_markdown(meta: &SessionMeta, messages: &[Value]) -> String {
    let mut out = format!("# {}\n\n", if meta.title.is_empty() { "nyxar session" } else { &meta.title });
    out.push_str(&format!("- Model: {} ({})\n- Folder: {}\n- Started: {}\n\n", meta.model, meta.provider, meta.cwd, meta.created_at));
    for m in messages {
        let role = m["role"].as_str().unwrap_or("user");
        let Some(blocks) = m["content"].as_array() else { continue };
        for b in blocks {
            match b["type"].as_str() {
                Some("text") => {
                    let who = if role == "assistant" { "nyxar" } else { "You" };
                    out.push_str(&format!("**{who}:** {}\n\n", b["text"].as_str().unwrap_or_default()));
                }
                Some("tool_use") => {
                    out.push_str(&format!("> tool `{}` `{}`\n\n", b["name"].as_str().unwrap_or_default(), b["input"]));
                }
                Some("tool_result") => {
                    let c = match &b["content"] {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    let short: String = c.chars().take(800).collect();
                    out.push_str(&format!("```\n{short}\n```\n\n"));
                }
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stores_and_searches_sessions() {
        let s = Store::open_in_memory().unwrap();
        let id = s.create_session("/p", "main", "anthropic", "claude-opus-5-5").unwrap();
        s.append_message(&id, &json!({"role": "user", "content": [{"type": "text", "text": "fix the auth test"}]})).unwrap();
        s.set_title(&id, "fix auth").unwrap();
        assert_eq!(s.load_messages(&id).unwrap().len(), 1);
        assert_eq!(s.list("auth", None, 10).unwrap().len(), 1);
        assert_eq!(s.list("billing", None, 10).unwrap().len(), 0);
        let f = s.fork_session(&id).unwrap();
        assert_eq!(s.load_messages(&f).unwrap().len(), 1);
        assert_eq!(s.latest_in("/p").unwrap().is_some(), true);
        s.delete_session(&id).unwrap();
        assert!(s.get(&id).unwrap().is_none());
    }
}
