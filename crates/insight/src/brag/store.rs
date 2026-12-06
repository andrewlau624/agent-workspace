//! SQL for the brag tables.
use super::types::*;
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};

const COLS: &str = "id, source_ref, source, date, title, problem, action, result, links, tags, repo, confidence, credited, status, session_id, created_at, updated_at";

fn json_list<T: serde::de::DeserializeOwned>(r: &Row, i: usize) -> rusqlite::Result<Vec<T>> {
    let s: String = r.get(i)?;
    serde_json::from_str(&s).map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e)))
}

fn from_row(r: &Row) -> rusqlite::Result<BragEntry> {
    Ok(BragEntry {
        id: r.get(0)?,
        entry: NewBragEntry {
            source_ref: r.get(1)?,
            source: r.get(2)?,
            date: r.get(3)?,
            title: r.get(4)?,
            problem: r.get(5)?,
            action: r.get(6)?,
            result: r.get(7)?,
            links: json_list(r, 8)?,
            tags: json_list(r, 9)?,
            repo: r.get(10)?,
            confidence: r.get(11)?,
            credited: r.get(12)?,
            status: r.get(13)?,
            session_id: r.get(14)?,
        },
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
    })
}

/// Inserts, or refreshes an entry that is still an untouched candidate.
pub fn upsert_entry(conn: &Connection, e: &NewBragEntry) -> Result<(String, Upserted)> {
    let now = cockpit_core::now();
    let (links, tags) = (serde_json::to_string(&e.links)?, serde_json::to_string(&e.tags)?);
    let existing: Option<(String, BragStatus)> = conn.query_row("SELECT id, status FROM brag_entries WHERE source_ref = ?1", [&e.source_ref], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    match existing {
        None => {
            let id = cockpit_core::new_id();
            conn.execute(
                &format!("INSERT INTO brag_entries ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)"),
                params![id, e.source_ref, e.source, e.date, e.title, e.problem, e.action, e.result, links, tags, e.repo, e.confidence, e.credited, e.status, e.session_id, now],
            )?;
            Ok((id, Upserted::Inserted))
        }
        Some((id, BragStatus::Candidate)) => {
            conn.execute(
                "UPDATE brag_entries SET date = ?2, title = ?3, problem = ?4, action = ?5, result = ?6, links = ?7, tags = ?8, repo = ?9, confidence = ?10, credited = ?11, updated_at = ?12 WHERE id = ?1",
                params![id, e.date, e.title, e.problem, e.action, e.result, links, tags, e.repo, e.confidence, e.credited, now],
            )?;
            Ok((id, Upserted::Refreshed))
        }
        Some((id, _)) => Ok((id, Upserted::Kept)),
    }
}

/// Entries dated within `[from, to]` (inclusive `YYYY-MM-DD`), oldest first.
pub fn list(conn: &Connection, status: Option<BragStatus>, from: Option<&str>, to: Option<&str>) -> Result<Vec<BragEntry>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM brag_entries WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR date >= ?2) AND (?3 IS NULL OR date <= ?3) ORDER BY date, created_at, id"
    ))?;
    let rows = stmt.query_map(params![status, from, to], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The entry with this id or unique id prefix.
pub fn resolve(conn: &Connection, id: &str) -> Result<BragEntry> {
    anyhow::ensure!(id.len() >= 4, "give at least 4 characters of the entry id");
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM brag_entries WHERE id LIKE ?1 || '%' LIMIT 2"))?;
    let mut rows = stmt.query_map([id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    anyhow::ensure!(rows.len() < 2, "entry id prefix {id} is ambiguous");
    rows.pop().with_context(|| format!("no brag entry with id {id}"))
}

pub fn set_status(conn: &Connection, id: &str, status: BragStatus) -> Result<()> {
    let n = conn.execute("UPDATE brag_entries SET status = ?2, updated_at = ?3 WHERE id = ?1", params![id, status, cockpit_core::now()])?;
    anyhow::ensure!(n == 1, "no brag entry {id}");
    Ok(())
}

/// Sets one of the text columns a digest answer may edit.
pub fn set_text(conn: &Connection, id: &str, column: &str, value: &str) -> Result<()> {
    const ALLOWED: &[&str] = &["title", "problem", "action", "result"];
    anyhow::ensure!(ALLOWED.contains(&column), "brag_entries.{column} is not editable");
    conn.execute(&format!("UPDATE brag_entries SET {column} = ?2, updated_at = ?3 WHERE id = ?1"), params![id, value, cockpit_core::now()])?;
    Ok(())
}

/// Queues (or re-queues) a session summary. A session that keeps going is summarized again later.
pub fn enqueue_job(conn: &Connection, session_id: &str, transcript_path: Option<&str>, cwd: Option<&str>) -> Result<()> {
    conn.execute(
        "INSERT INTO brag_jobs (session_id, state, transcript_path, cwd, enqueued_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(session_id) DO UPDATE SET state = excluded.state, enqueued_at = excluded.enqueued_at, error = NULL,
           transcript_path = COALESCE(excluded.transcript_path, transcript_path), cwd = COALESCE(excluded.cwd, cwd)",
        params![session_id, JobState::Pending, transcript_path, cwd, cockpit_core::now()],
    )?;
    Ok(())
}

fn job_from_row(r: &Row) -> rusqlite::Result<BragJob> {
    Ok(BragJob { session_id: r.get(0)?, state: r.get(1)?, transcript_path: r.get(2)?, cwd: r.get(3)?, attempts: r.get(4)?, enqueued_at: r.get(5)? })
}

const JOB_COLS: &str = "session_id, state, transcript_path, cwd, attempts, enqueued_at";

/// Pending jobs last enqueued at or before `quiet_since`, oldest first.
pub fn pending_jobs(conn: &Connection, quiet_since: &str, limit: u32) -> Result<Vec<BragJob>> {
    let mut stmt = conn.prepare(&format!("SELECT {JOB_COLS} FROM brag_jobs WHERE state = ?1 AND enqueued_at <= ?2 ORDER BY enqueued_at LIMIT ?3"))?;
    let rows = stmt.query_map(params![JobState::Pending, quiet_since, limit], job_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn job(conn: &Connection, session_id: &str) -> Result<Option<BragJob>> {
    Ok(conn.query_row(&format!("SELECT {JOB_COLS} FROM brag_jobs WHERE session_id = ?1"), [session_id], job_from_row).optional()?)
}

pub fn finish_job(conn: &Connection, session_id: &str, state: JobState, error: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE brag_jobs SET state = ?2, error = ?3, attempts = attempts + 1, processed_at = ?4 WHERE session_id = ?1",
        params![session_id, state, error, cockpit_core::now()],
    )?;
    Ok(())
}

/// `(count, oldest enqueued_at)` of jobs in a state.
pub fn job_stats(conn: &Connection, state: JobState) -> Result<(u32, Option<String>)> {
    Ok(conn.query_row("SELECT COUNT(*), MIN(enqueued_at) FROM brag_jobs WHERE state = ?1", [state], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

/// Where a session came from, read from core's `sessions` table (never written here).
pub fn session_origin(conn: &Connection, session_id: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT origin FROM sessions WHERE id = ?1", [session_id], |r| r.get(0)).optional()?)
}

/// Remembers the inbox item of a period's digest. Returns the item it replaces, if any.
pub fn record_digest(conn: &Connection, inbox_id: &str, period_start: &str, entry_ids: &[String]) -> Result<Option<String>> {
    let old: Option<String> = conn.query_row("SELECT inbox_id FROM brag_digests WHERE period_start = ?1", [period_start], |r| r.get(0)).optional()?;
    conn.execute("DELETE FROM brag_digests WHERE period_start = ?1", [period_start])?;
    conn.execute(
        "INSERT INTO brag_digests (inbox_id, period_start, entry_ids, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![inbox_id, period_start, serde_json::to_string(entry_ids)?, cockpit_core::now()],
    )?;
    Ok(old)
}

/// Digests whose inbox answer has not been applied yet: `(inbox_id, entry_ids)`.
pub fn open_digests(conn: &Connection) -> Result<Vec<(String, Vec<String>)>> {
    let mut stmt = conn.prepare("SELECT inbox_id, entry_ids FROM brag_digests WHERE applied_at IS NULL ORDER BY period_start")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, json_list(r, 1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn mark_digest_applied(conn: &Connection, inbox_id: &str) -> Result<()> {
    conn.execute("UPDATE brag_digests SET applied_at = ?2 WHERE inbox_id = ?1", params![inbox_id, cockpit_core::now()])?;
    Ok(())
}
