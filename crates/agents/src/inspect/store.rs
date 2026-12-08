//! `session_settings` rows, and the read-only queries the inspector runs on core's tables.
use super::types::{Effort, NameCount, PermissionDecision};
use crate::types::PermissionMode;
use anyhow::Result;
use cockpit_core::types::{InboxKind, InboxState};
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

/// What is stored for a session besides its row. A missing row reads as all `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionSettings {
    pub permission_mode: Option<PermissionMode>,
    pub effort: Option<Effort>,
    pub cost_usd: Option<f64>,
    pub context_window: Option<u64>,
}

pub fn get(db: &Db, session_id: &str) -> Result<SessionSettings> {
    let row = db
        .conn()?
        .query_row("SELECT permission_mode, effort, cost_usd, context_window FROM session_settings WHERE session_id = ?1", [session_id], |r| {
            // A value written by a newer build that this one cannot parse reads as not set.
            let parse = |i: usize| r.get::<_, Option<String>>(i);
            Ok(SessionSettings {
                permission_mode: parse(0)?.and_then(|m| m.parse().ok()),
                effort: parse(1)?.and_then(|e| e.parse().ok()),
                cost_usd: r.get(2)?,
                context_window: r.get::<_, Option<i64>>(3)?.map(|w| w as u64),
            })
        })
        .optional()?;
    Ok(row.unwrap_or_default())
}

fn upsert(db: &Db, session_id: &str, column: &str, value: &dyn rusqlite::ToSql) -> Result<()> {
    upsert_on(&*db.conn()?, session_id, column, value)
}

fn upsert_on(conn: &rusqlite::Connection, session_id: &str, column: &str, value: &dyn rusqlite::ToSql) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO session_settings (session_id, {column}, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(session_id) DO UPDATE SET {column} = excluded.{column}, updated_at = excluded.updated_at"),
        params![session_id, value, cockpit_core::now()],
    )?;
    Ok(())
}

pub fn set_permission_mode(db: &Db, session_id: &str, mode: PermissionMode) -> Result<()> {
    upsert(db, session_id, "permission_mode", &mode)
}

pub fn set_effort(db: &Db, session_id: &str, effort: Effort) -> Result<()> {
    upsert(db, session_id, "effort", &effort)
}

/// The mode and effort a session starts with, on `conn` (the launcher's transaction).
pub fn set_launched(conn: &rusqlite::Connection, session_id: &str, mode: Option<PermissionMode>, effort: Option<Effort>) -> Result<()> {
    if let Some(mode) = mode {
        upsert_on(conn, session_id, "permission_mode", &mode)?;
    }
    if let Some(effort) = effort {
        upsert_on(conn, session_id, "effort", &effort)?;
    }
    Ok(())
}

/// What the SDK reported when a turn ended; kept so a session that is no longer live still shows it.
pub fn set_reported(db: &Db, session_id: &str, cost_usd: Option<f64>, context_window: Option<u64>) -> Result<()> {
    if let Some(cost) = cost_usd {
        upsert(db, session_id, "cost_usd", &cost)?;
    }
    if let Some(window) = context_window {
        upsert(db, session_id, "context_window", &(window as i64))?;
    }
    Ok(())
}

/// The stored window belonged to the model the session ran on; after a model change it is unknown
/// until the next turn ends.
pub fn clear_context_window(db: &Db, session_id: &str) -> Result<()> {
    db.conn()?.execute("UPDATE session_settings SET context_window = NULL, updated_at = ?2 WHERE session_id = ?1", params![session_id, cockpit_core::now()])?;
    Ok(())
}

/// Hook events `cockpit hook` stored for the session, by name, most frequent first.
pub fn hook_event_counts(db: &Db, session_id: &str) -> Result<Vec<NameCount>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT name, COUNT(*) FROM events WHERE session_id = ?1 GROUP BY name ORDER BY COUNT(*) DESC, name")?;
    let rows = stmt.query_map([session_id], |r| Ok(NameCount { name: r.get(0)?, count: r.get::<_, i64>(1)? as u64 }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The session's permission inbox items, oldest first, with what was decided.
pub fn permission_decisions(db: &Db, session_id: &str) -> Result<Vec<PermissionDecision>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT state, payload, answer, created_at, answered_at, title FROM inbox_items WHERE session_id = ?1 AND kind = ?2 ORDER BY created_at, rowid")?;
    let rows = stmt
        .query_map(params![session_id, InboxKind::Permission], |r| {
            Ok((r.get::<_, InboxState>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(state, payload, answer, asked_at, answered_at, title)| {
            let payload: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            let answer: Value = answer.and_then(|a| serde_json::from_str(&a).ok()).unwrap_or(Value::Null);
            let flag = |k: &str| answer.get(k).and_then(Value::as_bool).unwrap_or(false);
            let decision = match (state, answer.get("type").and_then(Value::as_str)) {
                (InboxState::Open, _) => "open",
                (InboxState::Dismissed, _) | (_, Some("cancel")) => "dismissed",
                (_, Some("allow")) if flag("always") => "allow_always",
                (_, Some("allow")) if flag("session") => "allow_session",
                (_, Some("allow")) => "allow",
                (_, Some("deny")) => "deny",
                _ => "answered",
            };
            PermissionDecision {
                tool: payload.get("tool_name").and_then(Value::as_str).map(str::to_owned).unwrap_or(title),
                decision: decision.to_owned(),
                asked_at,
                answered_at,
                message: answer.get("message").or_else(|| answer.get("note")).and_then(Value::as_str).map(str::to_owned),
            }
        })
        .collect())
}
