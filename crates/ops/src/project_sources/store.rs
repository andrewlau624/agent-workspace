//! Rows of `session_tickets`: the Linear tickets of chats outside projects.
use super::types::{LinearIssue, SessionTicket};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::params;

/// The identifiers already asked about for the session, found or not.
pub fn asked(db: &Db, session_id: &str) -> Result<Vec<String>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare_cached("SELECT identifier FROM session_tickets WHERE session_id = ?1")?;
    let rows = stmt.query_map([session_id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Records that `identifier` was asked about for the session, with the issue when Linear found it.
pub fn put(db: &Db, session_id: &str, identifier: &str, issue: Option<&LinearIssue>) -> Result<()> {
    db.conn()?.execute(
        "INSERT INTO session_tickets (session_id, identifier, url, title, state, asked_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(session_id, identifier) DO UPDATE SET url = excluded.url, title = excluded.title, state = excluded.state, asked_at = excluded.asked_at",
        params![session_id, identifier, issue.map(|i| &i.url), issue.map(|i| &i.title), issue.and_then(|i| i.state.as_ref()), cockpit_core::now()],
    )?;
    Ok(())
}

/// The tickets found for each of `session_ids` (all sessions when `None`), by session then identifier.
pub fn found(db: &Db, session_ids: Option<&[String]>) -> Result<Vec<SessionTicket>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare_cached("SELECT session_id, identifier, url, title, state FROM session_tickets WHERE url IS NOT NULL ORDER BY session_id, identifier")?;
    let rows = stmt
        .query_map([], |r| Ok(SessionTicket { session_id: r.get(0)?, identifier: r.get(1)?, url: r.get(2)?, title: r.get::<_, Option<String>>(3)?.unwrap_or_default(), state: r.get(4)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().filter(|t| session_ids.is_none_or(|ids| ids.contains(&t.session_id))).collect())
}
