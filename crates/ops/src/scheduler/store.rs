use super::types::{PauseKind, WorkflowState};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};

pub struct SchedulerStore<'a> {
    pub db: &'a Db,
}

const COLS: &str = "name, next_run, event_cursor, trigger_sig, (SELECT run_id FROM workflow_locks l WHERE l.workflow = workflow_state.name LIMIT 1), consecutive_failures, paused_reason, pause_kind";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<WorkflowState> {
    Ok(WorkflowState { name: r.get(0)?, next_run: r.get(1)?, event_cursor: r.get(2)?, trigger_sig: r.get(3)?, running_run_id: r.get(4)?, consecutive_failures: r.get(5)?, paused_reason: r.get(6)?, pause_kind: r.get(7)? })
}

impl SchedulerStore<'_> {
    pub fn get(&self, name: &str) -> Result<Option<WorkflowState>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM workflow_state WHERE name = ?1"), [name], from_row).optional()?)
    }

    pub fn all(&self) -> Result<Vec<WorkflowState>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM workflow_state ORDER BY name"))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Creates the row if missing. A new workflow starts after the events that already exist.
    pub fn ensure(&self, name: &str, event_cursor: i64) -> Result<WorkflowState> {
        let conn = self.db.conn()?;
        conn.execute("INSERT OR IGNORE INTO workflow_state (name, event_cursor, updated_at) VALUES (?1, ?2, ?3)", params![name, event_cursor, cockpit_core::now()])?;
        Ok(conn.query_row(&format!("SELECT {COLS} FROM workflow_state WHERE name = ?1"), [name], from_row)?)
    }

    pub fn set_schedule(&self, name: &str, next_run: Option<&str>, trigger_sig: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE workflow_state SET next_run = ?2, trigger_sig = ?3, updated_at = ?4 WHERE name = ?1", params![name, next_run, trigger_sig, cockpit_core::now()])?;
        Ok(())
    }

    pub fn set_cursor(&self, name: &str, event_cursor: i64) -> Result<()> {
        self.db.conn()?.execute("UPDATE workflow_state SET event_cursor = ?2, updated_at = ?3 WHERE name = ?1", params![name, event_cursor, cockpit_core::now()])?;
        Ok(())
    }

    /// Takes the lock of (workflow, scope) for `run_id`. False when another run holds it.
    pub fn try_lock(&self, name: &str, scope: &str, run_id: &str, agent: bool) -> Result<bool> {
        let n = self.db.conn()?.execute("INSERT OR IGNORE INTO workflow_locks (workflow, scope_key, run_id, agent, locked_at) VALUES (?1, ?2, ?3, ?4, ?5)", params![name, scope, run_id, agent, cockpit_core::now()])?;
        Ok(n == 1)
    }

    /// Frees whatever lock `run_id` holds on this workflow.
    pub fn unlock(&self, name: &str, run_id: &str) -> Result<()> {
        self.db.conn()?.execute("DELETE FROM workflow_locks WHERE workflow = ?1 AND run_id = ?2", params![name, run_id])?;
        Ok(())
    }

    pub fn locked(&self, name: &str, scope: &str) -> Result<bool> {
        Ok(self.db.conn()?.query_row("SELECT 1 FROM workflow_locks WHERE workflow = ?1 AND scope_key = ?2", params![name, scope], |_| Ok(())).optional()?.is_some())
    }

    pub fn agent_locks(&self) -> Result<u32> {
        Ok(self.db.conn()?.query_row("SELECT COUNT(*) FROM workflow_locks WHERE agent = 1", [], |r| r.get(0))?)
    }

    /// Keeps the newest waiting event per (workflow, scope). Returns the event it replaced, if any.
    pub fn set_pending(&self, name: &str, scope: &str, event_id: i64) -> Result<Option<i64>> {
        let conn = self.db.conn()?;
        let replaced: Option<i64> = conn.query_row("SELECT event_id FROM workflow_pending WHERE workflow = ?1 AND scope_key = ?2", params![name, scope], |r| r.get(0)).optional()?;
        conn.execute(
            "INSERT INTO workflow_pending (workflow, scope_key, event_id, created_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(workflow, scope_key) DO UPDATE SET event_id = excluded.event_id",
            params![name, scope, event_id, cockpit_core::now()],
        )?;
        Ok(replaced.filter(|old| *old != event_id))
    }

    /// (scope, event id), oldest first.
    pub fn pending(&self, name: &str) -> Result<Vec<(String, i64)>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT scope_key, event_id FROM workflow_pending WHERE workflow = ?1 ORDER BY event_id")?;
        let rows = stmt.query_map([name], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn clear_pending(&self, name: &str, scope: Option<&str>) -> Result<()> {
        self.db.conn()?.execute("DELETE FROM workflow_pending WHERE workflow = ?1 AND (?2 IS NULL OR scope_key = ?2)", params![name, scope])?;
        Ok(())
    }

    /// Counts the result toward the failure streak and returns the streak.
    pub fn record_result(&self, name: &str, failed: bool) -> Result<u32> {
        let conn = self.db.conn()?;
        conn.execute("UPDATE workflow_state SET consecutive_failures = CASE WHEN ?2 THEN consecutive_failures + 1 ELSE 0 END, updated_at = ?3 WHERE name = ?1", params![name, failed, cockpit_core::now()])?;
        Ok(conn.query_row("SELECT consecutive_failures FROM workflow_state WHERE name = ?1", [name], |r| r.get(0)).optional()?.unwrap_or(0))
    }

    /// `Some((kind, reason))` pauses; `None` resumes and clears the failure streak.
    pub fn set_paused(&self, name: &str, pause: Option<(PauseKind, &str)>) -> Result<()> {
        let (kind, reason) = pause.unzip();
        self.db.conn()?.execute(
            "UPDATE workflow_state SET paused_reason = ?2, pause_kind = ?3, consecutive_failures = CASE WHEN ?2 IS NULL THEN 0 ELSE consecutive_failures END, updated_at = ?4 WHERE name = ?1",
            params![name, reason, kind, cockpit_core::now()],
        )?;
        Ok(())
    }
}
