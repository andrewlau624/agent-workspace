use crate::types::{Harness, SessionOrigin, SessionState};
use crate::Db;
use anyhow::Result;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub id: String,
    pub harness: Harness,
    pub origin: SessionOrigin,
    pub state: SessionState,
    pub cwd: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub transcript_path: Option<String>,
    pub work_item_id: Option<String>,
    pub workspace_id: Option<String>,
    pub summary: Option<String>,
    pub started_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
}

/// Fields known when a session is first seen. Later sightings only fill gaps.
#[derive(Debug, Clone)]
pub struct SessionSeen<'a> {
    pub id: &'a str,
    pub harness: Harness,
    pub origin: SessionOrigin,
    pub state: SessionState,
    pub cwd: Option<&'a str>,
    pub transcript_path: Option<&'a str>,
}

const COLS: &str = "id, harness, origin, state, cwd, repo, branch, title, model, transcript_path, work_item_id, workspace_id, summary, started_at, updated_at, ended_at";

fn from_row(r: &Row) -> rusqlite::Result<Session> {
    Ok(Session {
        id: r.get(0)?, harness: r.get(1)?, origin: r.get(2)?, state: r.get(3)?, cwd: r.get(4)?, repo: r.get(5)?,
        branch: r.get(6)?, title: r.get(7)?, model: r.get(8)?, transcript_path: r.get(9)?, work_item_id: r.get(10)?,
        workspace_id: r.get(11)?, summary: r.get(12)?, started_at: r.get(13)?, updated_at: r.get(14)?, ended_at: r.get(15)?,
    })
}

pub struct SessionService<'a> {
    db: &'a Db,
}

impl<'a> SessionService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Inserts the session or updates its state; never overwrites origin, and keeps known cwd/transcript.
    pub fn seen(&self, s: &SessionSeen) -> Result<()> {
        let now = crate::now();
        let ended = matches!(s.state, SessionState::Done | SessionState::Failed).then(|| now.clone());
        self.db.conn()?.execute(
            "INSERT INTO sessions (id, harness, origin, state, cwd, transcript_path, started_at, updated_at, ended_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET state = excluded.state, updated_at = excluded.updated_at,
               cwd = COALESCE(excluded.cwd, cwd), transcript_path = COALESCE(excluded.transcript_path, transcript_path),
               ended_at = excluded.ended_at",
            params![s.id, s.harness, s.origin, s.state, s.cwd, s.transcript_path, now, ended],
        )?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Option<Session>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM sessions WHERE id = ?1"), [id], from_row).optional()?)
    }

    /// Most recently updated first. Leaves out archived sessions and the sessions of archived work items.
    pub fn list(&self, state: Option<SessionState>, limit: u32) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM sessions WHERE (?1 IS NULL OR state = ?1) AND archived_at IS NULL
               AND (work_item_id IS NULL OR work_item_id NOT IN (SELECT id FROM work_items WHERE archived_at IS NOT NULL))
             ORDER BY updated_at DESC, id LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![state, limit], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The sessions archived on their own, most recently archived first.
    pub fn list_archived(&self) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM sessions WHERE archived_at IS NOT NULL ORDER BY archived_at DESC, id"))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Sets one text column. `column` must be one of the optional metadata columns.
    pub fn set_field(&self, id: &str, column: &str, value: Option<&str>) -> Result<()> {
        const ALLOWED: &[&str] = &["repo", "branch", "title", "model", "summary", "work_item_id", "workspace_id", "cwd", "transcript_path", "parent_session_id"];
        anyhow::ensure!(ALLOWED.contains(&column), "sessions.{column} is not settable");
        let n = self.db.conn()?.execute(
            &format!("UPDATE sessions SET {column} = ?2, updated_at = ?3 WHERE id = ?1"),
            params![id, value, crate::now()],
        )?;
        anyhow::ensure!(n == 1, "no session {id}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_upserts_and_keeps_origin() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let svc = SessionService::new(&db);
        let mut seen = SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Working, cwd: Some("/tmp/a"), transcript_path: None };
        svc.seen(&seen).unwrap();
        seen.origin = SessionOrigin::App;
        seen.state = SessionState::Done;
        seen.cwd = None;
        svc.seen(&seen).unwrap();
        let s = svc.get("s1").unwrap().unwrap();
        assert_eq!((s.origin, s.state, s.cwd.as_deref()), (SessionOrigin::Terminal, SessionState::Done, Some("/tmp/a")));
        assert!(s.ended_at.is_some());
        svc.set_field("s1", "title", Some("hi")).unwrap();
        assert!(svc.set_field("s1", "state", Some("x")).is_err());
        assert_eq!(svc.list(Some(SessionState::Done), 10).unwrap().len(), 1);
    }
}
