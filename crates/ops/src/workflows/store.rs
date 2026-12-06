use super::types::{RunStatus, WorkflowRun};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

const COLS: &str = "id, workflow, reason, status, pid, session_id, event_id, cwd, output_tail, error, started_at, finished_at";

fn from_row(r: &Row) -> rusqlite::Result<WorkflowRun> {
    let reason: String = r.get(2)?;
    Ok(WorkflowRun {
        id: r.get(0)?, workflow: r.get(1)?,
        reason: serde_json::from_str(&reason).map_err(|e| rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e)))?,
        status: r.get(3)?, pid: r.get(4)?, session_id: r.get(5)?, event_id: r.get(6)?, cwd: r.get(7)?, output_tail: r.get(8)?, error: r.get(9)?,
        started_at: r.get(10)?, finished_at: r.get(11)?,
    })
}

pub struct RunStore<'a> {
    pub db: &'a Db,
}

impl RunStore<'_> {
    pub fn insert(&self, run: &WorkflowRun) -> Result<()> {
        self.db.conn()?.execute(
            &format!("INSERT INTO workflow_runs ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"),
            params![run.id, run.workflow, serde_json::to_string(&run.reason)?, run.status, run.pid, run.session_id, run.event_id, run.cwd, run.output_tail, run.error, run.started_at, run.finished_at],
        )?;
        Ok(())
    }

    /// Writes the fields that change after a run starts.
    pub fn update(&self, run: &WorkflowRun) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE workflow_runs SET status = ?2, session_id = ?3, cwd = ?4, output_tail = ?5, error = ?6, finished_at = ?7 WHERE id = ?1",
            params![run.id, run.status, run.session_id, run.cwd, run.output_tail, run.error, run.finished_at],
        )?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Option<WorkflowRun>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM workflow_runs WHERE id = ?1"), [id], from_row).optional()?)
    }

    /// Newest first.
    pub fn list(&self, workflow: Option<&str>, status: Option<RunStatus>, limit: u32) -> Result<Vec<WorkflowRun>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM workflow_runs WHERE (?1 IS NULL OR workflow = ?1) AND (?2 IS NULL OR status = ?2) ORDER BY started_at DESC, rowid DESC LIMIT ?3"))?;
        let rows = stmt.query_map(params![workflow, status, limit], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
