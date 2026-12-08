use anyhow::Result;
use cockpit_core::Db;

/// What the places of a session are gathered from: one session's folder and worktree row.
pub struct SessionFolder {
    pub id: String,
    pub cwd: Option<String>,
    pub workspace_id: Option<String>,
}

pub struct PlaceStore<'a> {
    pub db: &'a Db,
}

impl PlaceStore<'_> {
    /// The sessions started from this one (its child sessions and forks).
    pub fn children(&self, session_id: &str) -> Result<Vec<SessionFolder>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id, cwd, workspace_id FROM sessions WHERE parent_session_id = ?1 ORDER BY started_at, id")?;
        let rows = stmt.query_map([session_id], |r| Ok(SessionFolder { id: r.get(0)?, cwd: r.get(1)?, workspace_id: r.get(2)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
