//! Rows of `session_pr_scans`.
use super::types::Scan;
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};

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
