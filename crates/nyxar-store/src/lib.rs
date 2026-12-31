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

/// Tokens that one model used in a session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Used {
    /// Input without what was read from or written to the cache.
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
}

impl Used {
    pub fn all_input(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }
}

/// What a session used before each request was noted in `session_usage`.
#[derive(Debug, Clone, PartialEq)]
pub struct Older {
    /// The last model of that time. There may have been others.
    pub model: String,
    pub input: u64,
    pub output: u64,
    /// The cost as it was added up then.
    pub recorded: f64,
    /// What these tokens add to the cost of the session now.
    pub cost: f64,
    /// The share from the cache that the user has named, from 0 to 1.
    pub cached: Option<f64>,
    /// The user wants the recorded cost.
    pub keep: bool,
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
CREATE TABLE IF NOT EXISTS session_usage (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    input INTEGER NOT NULL DEFAULT 0,
    cache_read INTEGER NOT NULL DEFAULT 0,
    cache_write INTEGER NOT NULL DEFAULT 0,
    output INTEGER NOT NULL DEFAULT 0,
    cost REAL NOT NULL DEFAULT 0,
    PRIMARY KEY (session_id, model)
);
CREATE TABLE IF NOT EXISTS older_usage (
    session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    input INTEGER NOT NULL,
    output INTEGER NOT NULL,
    recorded REAL NOT NULL,
    cost REAL NOT NULL,
    cached REAL,
    keep INTEGER NOT NULL DEFAULT 0
);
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
        let store = Self { conn };
        store.note_older()?;
        Ok(store)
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

    pub fn add_usage(&self, session_id: &str, model: &str, used: Used, cost: f64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE sessions SET input_tokens = input_tokens + ?2, output_tokens = output_tokens + ?3, cost_usd = cost_usd + ?4 WHERE id = ?1",
            params![session_id, used.all_input() as i64, used.output as i64, cost],
        )?;
        tx.execute(
            "INSERT INTO session_usage (session_id, model, input, cache_read, cache_write, output, cost) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (session_id, model) DO UPDATE SET input = input + excluded.input, cache_read = cache_read + excluded.cache_read, \
             cache_write = cache_write + excluded.cache_write, output = output + excluded.output, cost = cost + excluded.cost",
            params![session_id, model, used.input as i64, used.cache_read as i64, used.cache_write as i64, used.output as i64, cost],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// What each model used in a session and what that cost, as far as it was
    /// noted.
    pub fn usage(&self, session_id: &str) -> Result<Vec<(String, Used, f64)>> {
        let mut stmt =
            self.conn.prepare("SELECT model, input, cache_read, cache_write, output, cost FROM session_usage WHERE session_id = ?1 ORDER BY model")?;
        let rows = stmt.query_map(params![session_id], |r| {
            let n = |i| r.get::<_, i64>(i).map(|n| n as u64);
            Ok((r.get(0)?, Used { input: n(1)?, cache_read: n(2)?, cache_write: n(3)?, output: n(4)? }, r.get(5)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Sets aside what sessions used without a note for each model: before
    /// version 0.9.2, or in an older nyxar that is still running.
    pub fn note_older(&self) -> Result<()> {
        self.conn.execute(
            "INSERT INTO older_usage (session_id, model, input, output, recorded, cost) \
             SELECT s.id, s.model, s.input_tokens - COALESCE(SUM(u.input + u.cache_read + u.cache_write), 0) AS rest_in, \
                 s.output_tokens - COALESCE(SUM(u.output), 0) AS rest_out, \
                 s.cost_usd - COALESCE(SUM(u.cost), 0), s.cost_usd - COALESCE(SUM(u.cost), 0) \
             FROM sessions s LEFT JOIN session_usage u ON u.session_id = s.id WHERE true GROUP BY s.id HAVING rest_in > 0 OR rest_out > 0 \
             ON CONFLICT (session_id) DO UPDATE SET recorded = recorded + excluded.cost - cost, cost = excluded.cost, input = excluded.input, output = excluded.output \
             WHERE excluded.input > input OR excluded.output > output",
            [],
        )?;
        Ok(())
    }

    /// Leaves a session as versions before 0.9.2 stored it, for tests.
    #[doc(hidden)]
    pub fn forget_usage(&self, session_id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM session_usage WHERE session_id = ?1", params![session_id])?;
        Ok(())
    }

    /// Stores what a session costs after it was counted again: for each model,
    /// and for what was used before that was noted.
    pub fn set_costs<'a>(&self, session_id: &str, costs: impl IntoIterator<Item = (&'a str, f64)>, older: Option<&Older>) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (model, cost) in costs {
            tx.execute("UPDATE session_usage SET cost = ?3 WHERE session_id = ?1 AND model = ?2", params![session_id, model, cost])?;
        }
        if let Some(o) = older {
            tx.execute("UPDATE older_usage SET cost = ?2, cached = ?3, keep = ?4 WHERE session_id = ?1", params![session_id, o.cost, o.cached, o.keep])?;
        }
        tx.execute(
            "UPDATE sessions SET cost_usd = (SELECT COALESCE(SUM(cost), 0) FROM session_usage WHERE session_id = ?1) \
             + (SELECT COALESCE(SUM(cost), 0) FROM older_usage WHERE session_id = ?1) WHERE id = ?1",
            params![session_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn older_usage(&self, session_id: &str) -> Result<Option<Older>> {
        let row = |r: &rusqlite::Row<'_>| {
            let n = |i| r.get::<_, i64>(i).map(|n| n as u64);
            Ok(Older { model: r.get(0)?, input: n(1)?, output: n(2)?, recorded: r.get(3)?, cost: r.get(4)?, cached: r.get(5)?, keep: r.get(6)? })
        };
        let sql = "SELECT model, input, output, recorded, cost, cached, keep FROM older_usage WHERE session_id = ?1";
        Ok(self.conn.query_row(sql, params![session_id], row).optional()?)
    }

    /// For each model the input tokens of all sessions: those from the cache,
    /// and all of them.
    pub fn cached_input(&self) -> Result<Vec<(String, u64, u64)>> {
        let mut stmt = self.conn.prepare("SELECT model, SUM(cache_read), SUM(input + cache_read + cache_write) FROM session_usage GROUP BY model")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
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
        assert!(s.latest_in("/p").unwrap().is_some());
        s.delete_session(&id).unwrap();
        assert!(s.get(&id).unwrap().is_none());
    }

    #[test]
    fn usage_is_kept_for_each_model() {
        let s = Store::open_in_memory().unwrap();
        let id = s.create_session("/p", "", "x", "a").unwrap();
        let used = Used { input: 100_000, cache_read: 300_000, cache_write: 0, output: 50 };
        s.add_usage(&id, "a", used, 0.5).unwrap();
        s.add_usage(&id, "a", used, 0.5).unwrap();
        s.add_usage(&id, "b", Used { input: 1, output: 2, ..Default::default() }, 0.0).unwrap();
        assert_eq!(s.cached_input().unwrap(), [("a".to_string(), 600_000, 800_000), ("b".to_string(), 0, 1)]);
        let twice = Used { input: 200_000, cache_read: 600_000, cache_write: 0, output: 100 };
        assert_eq!(s.usage(&id).unwrap(), [("a".to_string(), twice, 1.0), ("b".to_string(), Used { input: 1, output: 2, ..Default::default() }, 0.0)]);
        let meta = s.get(&id).unwrap().unwrap();
        assert_eq!((meta.input_tokens, meta.output_tokens, meta.cost_usd), (800_001, 102, 1.0));
        s.note_older().unwrap();
        assert_eq!(s.older_usage(&id).unwrap(), None);
        s.set_costs(&id, [("a", 0.25), ("b", 0.5)], None).unwrap();
        assert_eq!(s.get(&id).unwrap().unwrap().cost_usd, 0.75);
        s.delete_session(&id).unwrap();
        assert!(s.usage(&id).unwrap().is_empty());
    }

    #[test]
    fn what_an_older_version_used_is_set_aside() {
        let s = Store::open_in_memory().unwrap();
        let id = s.create_session("/p", "", "x", "a").unwrap();
        // An older version adds to the totals and nothing else.
        let older = |input: u64, cost: f64| {
            s.conn.execute("UPDATE sessions SET input_tokens = input_tokens + ?2, cost_usd = cost_usd + ?3 WHERE id = ?1", params![id, input as i64, cost]).unwrap();
            s.note_older().unwrap();
            s.older_usage(&id).unwrap().unwrap()
        };
        let first = Older { model: "a".into(), input: 100, output: 0, recorded: 4.0, cost: 4.0, cached: None, keep: false };
        assert_eq!(older(100, 4.0), first);

        s.set_model(&id, "x", "b").unwrap();
        s.add_usage(&id, "b", Used { input: 10, ..Default::default() }, 0.5).unwrap();
        assert_eq!(older(0, 0.0), first);
        let again = Older { cost: 1.0, cached: Some(0.9), keep: true, ..first };
        s.set_costs(&id, [("b", 0.25)], Some(&again)).unwrap();
        assert_eq!(older(0, 0.0), again);
        assert_eq!(s.get(&id).unwrap().unwrap().cost_usd, 1.25);

        // It goes on in a window that was not updated yet.
        assert_eq!(older(50, 2.0), Older { input: 150, recorded: 6.0, cost: 3.0, ..again });
        s.delete_session(&id).unwrap();
        assert!(s.usage(&id).unwrap().is_empty() && s.older_usage(&id).unwrap().is_none());
    }
}
