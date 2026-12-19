use super::types::{AutomationEvent, EventOutcome, EventReason, EventSource, RunStatus, WorkflowRun};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

const COLS: &str = "id, workflow, reason, status, pid, session_id, event_id, cwd, output_tail, error, started_at, finished_at, scope_key, work_item_id, outcome, summary, cost_usd, turns, inbox_item_id, stage, published, failure";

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
        failure: r.get(21)?,
        skipped_because: None,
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
            &format!("INSERT INTO workflow_runs ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)"),
            params![
                run.id, run.workflow, serde_json::to_string(&run.reason)?, run.status, run.pid, run.session_id, run.event_id, run.cwd, run.output_tail, run.error, run.started_at, run.finished_at,
                run.scope_key, run.work_item_id, run.outcome, run.summary, run.cost_usd, run.turns, run.inbox_item_id, run.stage, run.published.as_ref().map(serde_json::to_string).transpose()?, run.failure
            ],
        )?;
        Ok(())
    }

    /// Writes the fields that change after a run starts.
    pub fn update(&self, run: &WorkflowRun) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE workflow_runs SET status = ?2, session_id = ?3, cwd = ?4, output_tail = ?5, error = ?6, finished_at = ?7, work_item_id = ?8, outcome = ?9, summary = ?10, cost_usd = ?11, turns = ?12, inbox_item_id = ?13, stage = ?14, published = ?15, pid = ?16, failure = ?17 WHERE id = ?1",
            params![
                run.id, run.status, run.session_id, run.cwd, run.output_tail, run.error, run.finished_at, run.work_item_id, run.outcome, run.summary, run.cost_usd, run.turns, run.inbox_item_id, run.stage,
                run.published.as_ref().map(serde_json::to_string).transpose()?, run.pid, run.failure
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

    /// The runs going on in `cwd` (running, or parked and waiting to pick up there).
    pub fn active_in(&self, cwd: &str) -> Result<Vec<WorkflowRun>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM workflow_runs WHERE cwd = ?1 AND status IN (?2, ?3) ORDER BY started_at DESC, rowid DESC"))?;
        let rows = stmt.query_map(params![cwd, RunStatus::Running, RunStatus::Waiting], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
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

    /// (started_at, cost) of `workflow`'s runs that cost something, started at or after `since`.
    pub fn costs_since(&self, workflow: &str, since: &str) -> Result<Vec<(String, f64)>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT started_at, cost_usd FROM workflow_runs WHERE workflow = ?1 AND started_at >= ?2 AND cost_usd > 0 ORDER BY started_at")?;
        let rows = stmt.query_map(params![workflow, since], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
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

/// What becomes of an event: written once when it is seen, then rewritten as its run goes on.
#[derive(Debug, Clone, PartialEq)]
pub struct EventNote {
    pub source: EventSource,
    pub source_key: String,
    pub title: String,
    pub outcome: EventOutcome,
    pub reason: Option<EventReason>,
    pub detail: Option<String>,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
}

pub struct EventStore<'a> {
    pub db: &'a Db,
}

const EVENT_COLS: &str = "e.id, e.workflow, e.source, e.source_key, e.title, e.outcome, e.reason, e.detail, e.run_id, COALESCE(e.session_id, r.session_id), COALESCE(r.cost_usd, 0), e.occurred_at, e.updated_at";

fn event_row(r: &Row) -> rusqlite::Result<AutomationEvent> {
    Ok(AutomationEvent {
        id: r.get(0)?, workflow: r.get(1)?, source: r.get(2)?, source_key: r.get(3)?, title: r.get(4)?, outcome: r.get(5)?, reason: r.get(6)?, detail: r.get(7)?, run_id: r.get(8)?, session_id: r.get(9)?,
        cost_usd: r.get(10)?, occurred_at: r.get(11)?, updated_at: r.get(12)?,
    })
}

impl EventStore<'_> {
    /// Records the event, or (same workflow and source key) rewrites what became of it. The first
    /// sighting's time and title stay; a run or session once linked stays linked.
    pub fn note(&self, workflow: &str, note: &EventNote) -> Result<()> {
        let now = cockpit_core::now();
        self.db.conn()?.execute(
            "INSERT INTO automation_events (id, workflow, source, source_key, title, outcome, reason, detail, run_id, session_id, occurred_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
             ON CONFLICT(workflow, source_key) DO UPDATE SET outcome = excluded.outcome, reason = excluded.reason, detail = excluded.detail,
               run_id = COALESCE(excluded.run_id, run_id), session_id = COALESCE(excluded.session_id, session_id), updated_at = excluded.updated_at",
            params![cockpit_core::new_id(), workflow, note.source, note.source_key, note.title, note.outcome, note.reason, note.detail, note.run_id, note.session_id, now],
        )?;
        Ok(())
    }

    /// Rewrites what became of the event `run_id` stands for. False when the run has no event
    /// (a run from before the events log).
    pub fn settle_run(&self, run_id: &str, outcome: EventOutcome, reason: Option<EventReason>, detail: Option<&str>, session_id: Option<&str>) -> Result<bool> {
        let n = self.db.conn()?.execute(
            "UPDATE automation_events SET outcome = ?2, reason = ?3, detail = ?4, session_id = COALESCE(?5, session_id), updated_at = ?6 WHERE run_id = ?1",
            params![run_id, outcome, reason, detail, session_id, cockpit_core::now()],
        )?;
        Ok(n > 0)
    }

    /// Newest first.
    pub fn list(&self, workflow: &str, limit: u32) -> Result<Vec<AutomationEvent>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {EVENT_COLS} FROM automation_events e LEFT JOIN workflow_runs r ON r.id = e.run_id WHERE e.workflow = ?1 ORDER BY e.occurred_at DESC, e.rowid DESC LIMIT ?2"))?;
        let rows = stmt.query_map(params![workflow, limit], event_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Removes the log rows of connector checks that failed before `before` (one per failed check, never tied to a
    /// run). What became of events that started a run stays. Returns how many went.
    pub fn prune_failed_checks(&self, before: &str) -> Result<usize> {
        Ok(self.db.conn()?.execute("DELETE FROM automation_events WHERE reason = ?1 AND run_id IS NULL AND session_id IS NULL AND occurred_at < ?2", params![EventReason::CheckFailed, before])?)
    }

    pub fn of_run(&self, run_id: &str) -> Result<Option<AutomationEvent>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {EVENT_COLS} FROM automation_events e LEFT JOIN workflow_runs r ON r.id = e.run_id WHERE e.run_id = ?1"), [run_id], event_row).optional()?)
    }
}
