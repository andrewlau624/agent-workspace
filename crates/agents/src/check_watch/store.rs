//! Rows of `check_watches`.
use super::types::CheckWatch;
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::params;

/// Records the watch, or re-arms it (a new `created_at`) when the session already waits on that pull request.
pub fn put(db: &Db, watch: &CheckWatch) -> Result<()> {
    db.conn()?.execute(
        "INSERT INTO check_watches (session_id, repo, number, url, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(session_id, repo, number) DO UPDATE SET url = excluded.url, created_at = excluded.created_at",
        params![watch.session_id, watch.repo, watch.number, watch.url, watch.created_at],
    )?;
    Ok(())
}

/// Every watch, oldest first.
pub fn list(db: &Db) -> Result<Vec<CheckWatch>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT session_id, repo, number, url, created_at FROM check_watches ORDER BY created_at, session_id")?;
    let rows = stmt
        .query_map([], |r| Ok(CheckWatch { session_id: r.get(0)?, repo: r.get(1)?, number: r.get(2)?, url: r.get(3)?, created_at: r.get(4)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Deletes the watch as it was read. `false`: it is gone, or was re-armed since (a newer `created_at`) and stays.
pub fn remove(db: &Db, watch: &CheckWatch) -> Result<bool> {
    let removed = db.conn()?.execute(
        "DELETE FROM check_watches WHERE session_id = ?1 AND repo = ?2 AND number = ?3 AND created_at = ?4",
        params![watch.session_id, watch.repo, watch.number, watch.created_at],
    )?;
    Ok(removed > 0)
}
