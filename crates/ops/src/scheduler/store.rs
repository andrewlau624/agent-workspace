use super::types::WorkflowState;
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};

pub struct SchedulerStore<'a> {
    pub db: &'a Db,
}

const COLS: &str = "name, next_run, event_cursor, trigger_sig, running_run_id";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<WorkflowState> {
    Ok(WorkflowState { name: r.get(0)?, next_run: r.get(1)?, event_cursor: r.get(2)?, trigger_sig: r.get(3)?, running_run_id: r.get(4)? })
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

    /// Takes the workflow's lock for `run_id`. False when another run holds it.
    pub fn try_lock(&self, name: &str, run_id: &str) -> Result<bool> {
        let n = self.db.conn()?.execute("UPDATE workflow_state SET running_run_id = ?2, updated_at = ?3 WHERE name = ?1 AND running_run_id IS NULL", params![name, run_id, cockpit_core::now()])?;
        Ok(n == 1)
    }

    pub fn unlock(&self, name: &str, run_id: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE workflow_state SET running_run_id = NULL, updated_at = ?3 WHERE name = ?1 AND running_run_id = ?2", params![name, run_id, cockpit_core::now()])?;
        Ok(())
    }
}
