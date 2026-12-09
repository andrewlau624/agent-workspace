//! Rows of `session_pr_links` and `session_pr_scans`.
use super::types::{Scan, SessionPrLink};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};

/// Records the link; one already there keeps when it was first seen.
pub fn put(conn: &rusqlite::Connection, link: &SessionPrLink) -> Result<()> {
    conn.execute(
        "INSERT INTO session_pr_links (session_id, repo, number, url, first_seen_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(session_id, repo, number) DO NOTHING",
        params![link.session_id, link.repo, link.number, link.url, link.first_seen_at],
    )?;
    Ok(())
}

const COLS: &str = "session_id, repo, number, url, first_seen_at";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<SessionPrLink> {
    Ok(SessionPrLink { session_id: r.get(0)?, repo: r.get(1)?, number: r.get(2)?, url: r.get(3)?, first_seen_at: r.get(4)? })
}

/// Every link, by session then first seen.
pub fn list(db: &Db) -> Result<Vec<SessionPrLink>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM session_pr_links ORDER BY session_id, first_seen_at, repo, number"))?;
    let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The session's links, first seen first.
pub fn of_session(db: &Db, session_id: &str) -> Result<Vec<SessionPrLink>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare_cached(&format!("SELECT {COLS} FROM session_pr_links WHERE session_id = ?1 ORDER BY first_seen_at, repo, number"))?;
    let rows = stmt.query_map([session_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn scan(db: &Db, session_id: &str) -> Result<Option<Scan>> {
    Ok(db
        .conn()?
        .prepare_cached("SELECT transcript_path, offset FROM session_pr_scans WHERE session_id = ?1")?
        .query_row([session_id], |r| Ok(Scan { transcript_path: r.get(0)?, offset: r.get::<_, i64>(1)? as u64 }))
        .optional()?)
}

pub fn put_scan(conn: &rusqlite::Connection, session_id: &str, scan: &Scan) -> Result<()> {
    conn.execute(
        "INSERT INTO session_pr_scans (session_id, transcript_path, offset) VALUES (?1, ?2, ?3)
         ON CONFLICT(session_id) DO UPDATE SET transcript_path = excluded.transcript_path, offset = excluded.offset",
        params![session_id, scan.transcript_path, scan.offset as i64],
    )?;
    Ok(())
}
