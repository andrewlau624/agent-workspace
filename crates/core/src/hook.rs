//! A hook event from a harness, normalized. `cockpit hook` stores it in `events`,
//! updates the session row, then hands it to each feature crate's `on_hook`.
use crate::types::Harness;
use anyhow::{Context, Result};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct HookEvent {
    pub harness: Harness,
    /// Hook event name as the harness sends it (Claude Code: `hook_event_name`).
    pub name: String,
    pub session_id: String,
    pub cwd: Option<String>,
    pub transcript_path: Option<String>,
    /// The full event JSON.
    pub payload: Value,
}

impl HookEvent {
    /// Parses the JSON a harness writes to a hook's stdin.
    pub fn parse(harness: Harness, json: &str) -> Result<Self> {
        let payload: Value = serde_json::from_str(json).context("hook stdin is not JSON")?;
        let text = |k: &str| payload.get(k).and_then(Value::as_str).map(str::to_owned);
        Ok(HookEvent {
            harness,
            name: text("hook_event_name").context("hook event has no hook_event_name")?,
            session_id: text("session_id").context("hook event has no session_id")?,
            cwd: text("cwd"),
            transcript_path: text("transcript_path"),
            payload,
        })
    }

    pub fn str_field(&self, key: &str) -> Option<&str> {
        self.payload.get(key).and_then(Value::as_str)
    }

    /// Appends the raw event to the `events` table.
    pub fn store(&self, db: &crate::Db) -> Result<i64> {
        let conn = db.conn()?;
        conn.execute(
            "INSERT INTO events (ts, harness, session_id, name, cwd, payload) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![crate::now(), self.harness, self.session_id, self.name, self.cwd, self.payload.to_string()],
        )?;
        Ok(conn.last_insert_rowid())
    }
}
