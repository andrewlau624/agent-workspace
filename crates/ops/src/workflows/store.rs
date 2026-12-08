use super::types::{RunStatus, WorkflowRun};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

const COLS: &str = "id, workflow, reason, status, pid, session_id, event_id, cwd, output_tail, error, started_at, finished_at, scope_key, work_item_id, outcome, summary, cost_usd, turns, inbox_item_id, stage, published";

fn json_err(col: usize, e: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(col, rusqlite::types::Type::Text, Box::new(e))
}

fn from_row(r: &Row) -> rusqlite::Result<WorkflowRun> {
    let reason: String = r.get(2)?;
    let published: Option<String> = r.get(20)?;
    Ok(WorkflowRun {
        id: r.get(0)?, workflow: r.get(1)?,
        reason: serde_json::from_str(&reason).map_err(|e| json_err(2, e))?,
        status: r.get(3)?, pid: r.get(4)?, session_id: r.get(5)?, event_id: r.get(6)?, cwd: r.get(7)?, output_tail: r.get(8)?, error: r.get(9)?,
        started_at: r.get(10)?, finished_at: r.get(11)?, scope_key: r.get(12)?, work_item_id: r.get(13)?, outcome: r.get(14)?, summary: r.get(15)?, cost_usd: r.get(16)?, turns: r.get(17)?,
        inbox_item_id: r.get(18)?, stage: r.get(19)?,
        published: published.map(|p| serde_json::from_str(&p).map_err(|e| json_err(20, e))).transpose()?,
        rate_limited: false,
    })
}

/// What an automation remembers about one issue, pull request or folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memory {
    pub session_id: Option<String>,
    pub push_approved: bool,
    pub reviewed_sha: Option<String>,
    /// Titles of findings already raised, so a later review does not repeat them.
    pub findings: Vec<String>,
}

pub struct RunStore<'a> {
    pub db: &'a Db,
}

impl RunStore<'_> {
    pub fn insert(&self, run: &WorkflowRun) -> Result<()> {
        self.db.conn()?.execute(
            &format!("INSERT INTO workflow_runs ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)"),
            params![
                run.id, run.workflow, serde_json::to_string(&run.reason)?, run.status, run.pid, run.session_id, run.event_id, run.cwd, run.output_tail, run.error, run.started_at, run.finished_at,
                run.scope_key, run.work_item_id, run.outcome, run.summary, run.cost_usd, run.turns, run.inbox_item_id, run.stage, run.published.as_ref().map(serde_json::to_string).transpose()?
            ],
        )?;
        Ok(())
    }

    /// Writes the fields that change after a run starts.
    pub fn update(&self, run: &WorkflowRun) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE workflow_runs SET status = ?2, session_id = ?3, cwd = ?4, output_tail = ?5, error = ?6, finished_at = ?7, work_item_id = ?8, outcome = ?9, summary = ?10, cost_usd = ?11, turns = ?12, inbox_item_id = ?13, stage = ?14, published = ?15, pid = ?16 WHERE id = ?1",
            params![
                run.id, run.status, run.session_id, run.cwd, run.output_tail, run.error, run.finished_at, run.work_item_id, run.outcome, run.summary, run.cost_usd, run.turns, run.inbox_item_id, run.stage,
                run.published.as_ref().map(serde_json::to_string).transpose()?, run.pid
            ],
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

    /// A project's runs, newest first.
    pub fn of_work_item(&self, work_item_id: &str, limit: u32) -> Result<Vec<WorkflowRun>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM workflow_runs WHERE (work_item_id = ?1 OR scope_key = ?1) AND status != 'skipped' ORDER BY started_at DESC, rowid DESC LIMIT ?2"))?;
        let rows = stmt.query_map(params![work_item_id, limit], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Runs of `workflow` that really started at or after `since` (RFC3339 UTC), manual ones aside.
    pub fn started_since(&self, workflow: &str, since: &str) -> Result<u32> {
        Ok(self.db.conn()?.query_row(
            "SELECT COUNT(*) FROM workflow_runs WHERE workflow = ?1 AND started_at >= ?2 AND status != 'skipped' AND reason NOT LIKE '%\"manual\"%'",
            params![workflow, since],
            |r| r.get(0),
        )?)
    }

    /// USD spent by every run started at or after `since`.
    pub fn spent_since(&self, since: &str) -> Result<f64> {
        Ok(self.db.conn()?.query_row("SELECT COALESCE(SUM(cost_usd), 0) FROM workflow_runs WHERE started_at >= ?1", [since], |r| r.get(0))?)
    }

    pub fn memory(&self, workflow: &str, scope: &str) -> Result<Memory> {
        let row = self.db.conn()?.query_row("SELECT session_id, push_approved, reviewed_sha, findings FROM workflow_sessions WHERE workflow = ?1 AND scope_key = ?2", params![workflow, scope], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, bool>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?))
        });
        Ok(match row.optional()? {
            Some((session_id, push_approved, reviewed_sha, findings)) => Memory { session_id, push_approved, reviewed_sha, findings: serde_json::from_str(&findings).unwrap_or_default() },
            None => Memory::default(),
        })
    }

    pub fn remember(&self, workflow: &str, scope: &str, memory: &Memory) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO workflow_sessions (workflow, scope_key, session_id, push_approved, reviewed_sha, findings, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(workflow, scope_key) DO UPDATE SET session_id = excluded.session_id, push_approved = excluded.push_approved, reviewed_sha = excluded.reviewed_sha, findings = excluded.findings, updated_at = excluded.updated_at",
            params![workflow, scope, memory.session_id, memory.push_approved, memory.reviewed_sha, serde_json::to_string(&memory.findings)?, cockpit_core::now()],
        )?;
        Ok(())
    }
}
