use super::types::*;
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

pub struct RecordingStore<'a> {
    db: &'a Db,
}

const COLS: &str = "id, work_item_id, session_id, folder, title, status, trigger, plan_source, run_command, url, head_sha, summary, error, cost_usd, dir, started_at, finished_at";

fn recording(r: &Row) -> rusqlite::Result<Recording> {
    Ok(Recording {
        id: r.get(0)?,
        work_item_id: r.get(1)?,
        session_id: r.get(2)?,
        folder: r.get(3)?,
        title: r.get(4)?,
        status: r.get(5)?,
        trigger: r.get(6)?,
        plan_source: r.get(7)?,
        run_command: r.get(8)?,
        url: r.get(9)?,
        head_sha: r.get(10)?,
        summary: r.get(11)?,
        error: r.get(12)?,
        cost_usd: r.get(13)?,
        dir: r.get(14)?,
        started_at: r.get(15)?,
        finished_at: r.get(16)?,
        steps: Vec::new(),
    })
}

fn step(r: &Row) -> rusqlite::Result<RecordingStep> {
    Ok(RecordingStep { index: r.get(0)?, title: r.get(1)?, instruction: r.get(2)?, status: r.get(3)?, started_at: r.get(4)?, duration_ms: r.get(5)?, image: r.get(6)?, note: r.get(7)? })
}

impl<'a> RecordingStore<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn insert(&self, r: &Recording, pid: u32) -> Result<()> {
        self.db.conn()?.execute(
            &format!("INSERT INTO recordings ({COLS}, pid) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)"),
            params![r.id, r.work_item_id, r.session_id, r.folder, r.title, r.status, r.trigger, r.plan_source, r.run_command, r.url, r.head_sha, r.summary, r.error, r.cost_usd, r.dir, r.started_at, r.finished_at, pid],
        )?;
        Ok(())
    }

    pub fn update(&self, r: &Recording) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE recordings SET title = ?2, status = ?3, plan_source = ?4, run_command = ?5, url = ?6, summary = ?7, error = ?8, cost_usd = ?9, finished_at = ?10 WHERE id = ?1",
            params![r.id, r.title, r.status, r.plan_source, r.run_command, r.url, r.summary, r.error, r.cost_usd, r.finished_at],
        )?;
        Ok(())
    }

    pub fn put_step(&self, recording_id: &str, s: &RecordingStep) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT OR REPLACE INTO recording_steps (recording_id, idx, title, instruction, status, started_at, duration_ms, image, note) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![recording_id, s.index, s.title, s.instruction, s.status, s.started_at, s.duration_ms, s.image, s.note],
        )?;
        Ok(())
    }

    pub fn steps(&self, recording_id: &str) -> Result<Vec<RecordingStep>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT idx, title, instruction, status, started_at, duration_ms, image, note FROM recording_steps WHERE recording_id = ?1 ORDER BY idx")?;
        let rows = stmt.query_map([recording_id], step)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get(&self, id: &str) -> Result<Option<Recording>> {
        let found = self.db.conn()?.query_row(&format!("SELECT {COLS} FROM recordings WHERE id = ?1"), [id], recording).optional()?;
        found.map(|mut r| self.steps(&r.id).map(|steps| { r.steps = steps; r })).transpose()
    }

    /// Newest first, steps included.
    pub fn list(&self, work_item_id: Option<&str>, session_id: Option<&str>, limit: u32) -> Result<Vec<Recording>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM recordings WHERE (?1 IS NULL OR work_item_id = ?1) AND (?2 IS NULL OR session_id = ?2) ORDER BY started_at DESC, rowid DESC LIMIT ?3"))?;
        let mut rows = stmt.query_map(params![work_item_id, session_id, limit], recording)?.collect::<rusqlite::Result<Vec<_>>>()?;
        for r in &mut rows {
            r.steps = self.steps(&r.id)?;
        }
        Ok(rows)
    }

    /// Runs the database still calls running, with the process that owns each.
    pub fn running(&self) -> Result<Vec<(String, Option<u32>)>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id, pid FROM recordings WHERE status = ?1")?;
        let rows = stmt.query_map([RecordingStatus::Running], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn clear_images(&self, recording_id: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE recording_steps SET image = NULL WHERE recording_id = ?1", [recording_id])?;
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.db.conn()?.execute("DELETE FROM recordings WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn verify_settings(&self, work_item_id: &str) -> Result<VerifySettings> {
        let found = self.db.conn()?.query_row("SELECT run_command, url FROM verify_settings WHERE work_item_id = ?1", [work_item_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let (run_command, url) = found.unwrap_or((None, None));
        Ok(VerifySettings { work_item_id: work_item_id.to_owned(), run_command, url })
    }

    pub fn set_verify_settings(&self, s: &VerifySettings) -> Result<()> {
        self.db.conn()?.execute("INSERT OR REPLACE INTO verify_settings (work_item_id, run_command, url, updated_at) VALUES (?1,?2,?3,?4)", params![s.work_item_id, s.run_command, s.url, cockpit_core::now()])?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db.conn()?.query_row("SELECT value FROM rrw_settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.conn()?.execute("INSERT OR REPLACE INTO rrw_settings (key, value) VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    /// Projects that have a run command.
    pub fn projects_with_run_command(&self) -> Result<Vec<String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT work_item_id FROM verify_settings WHERE TRIM(COALESCE(run_command, '')) <> '' ORDER BY work_item_id")?;
        let rows = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Whether a run was already started for the pull request at this head commit (or, with no
    /// commit known, for any pull request of the project).
    pub fn has_auto_recording(&self, work_item_id: &str) -> Result<bool> {
        Ok(self.db.conn()?.query_row("SELECT EXISTS (SELECT 1 FROM recordings WHERE work_item_id = ?1 AND trigger = ?2)", params![work_item_id, RecordingTrigger::PrOpened], |r| r.get(0))?)
    }
}
