use super::types::{RepoSetup, SetupState, SetupStep, WorktreeSetup};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

const COLS: &str = "workspace_id, repo, path, work_item_id, state, output, queued_at, started_at, finished_at";

fn from_row(r: &Row) -> rusqlite::Result<WorktreeSetup> {
    Ok(WorktreeSetup { workspace_id: r.get(0)?, repo: r.get(1)?, path: r.get(2)?, work_item_id: r.get(3)?, state: r.get(4)?, output: r.get(5)?, queued_at: r.get(6)?, started_at: r.get(7)?, finished_at: r.get(8)? })
}

pub struct RepoSetupStore<'a> {
    pub db: &'a Db,
}

impl RepoSetupStore<'_> {
    pub fn recipe(&self, repo: &str) -> Result<RepoSetup> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached("SELECT kind, text FROM repo_setup_steps WHERE repo = ?1 ORDER BY position")?;
        let steps = stmt.query_map([repo], |r| Ok(SetupStep { kind: r.get(0)?, text: r.get(1)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(RepoSetup { repo: repo.to_owned(), steps })
    }

    /// Replaces the repo's steps with `steps`, in order.
    pub fn set_recipe(&self, repo: &str, steps: &[SetupStep]) -> Result<()> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM repo_setup_steps WHERE repo = ?1", [repo])?;
        for (position, step) in steps.iter().enumerate() {
            tx.execute("INSERT INTO repo_setup_steps (repo, position, kind, text) VALUES (?1, ?2, ?3, ?4)", params![repo, position as i64, step.kind, step.text])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Queues a run, replacing whatever ran in that worktree before.
    pub fn queue(&self, setup: &WorktreeSetup) -> Result<()> {
        self.db.conn()?.execute(
            &format!("INSERT OR REPLACE INTO worktree_setups ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"),
            params![setup.workspace_id, setup.repo, setup.path, setup.work_item_id, setup.state, setup.output, setup.queued_at, setup.started_at, setup.finished_at],
        )?;
        Ok(())
    }

    pub fn get(&self, workspace_id: &str) -> Result<Option<WorktreeSetup>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM worktree_setups WHERE workspace_id = ?1"), [workspace_id], from_row).optional()?)
    }

    pub fn in_state(&self, state: SetupState) -> Result<Vec<WorktreeSetup>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!("SELECT {COLS} FROM worktree_setups WHERE state = ?1 ORDER BY queued_at, workspace_id"))?;
        let rows = stmt.query_map([state], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The runs of a project's worktrees.
    pub fn of_work_item(&self, work_item_id: &str) -> Result<Vec<WorktreeSetup>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!("SELECT {COLS} FROM worktree_setups WHERE work_item_id = ?1 ORDER BY repo, queued_at"))?;
        let rows = stmt.query_map([work_item_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Moves a queued run to running; `false` when it was not queued (another pass took it, or it was dropped).
    pub fn claim(&self, workspace_id: &str, at: &str) -> Result<bool> {
        let n = self.db.conn()?.execute(
            "UPDATE worktree_setups SET state = ?2, started_at = ?3, finished_at = NULL, output = '' WHERE workspace_id = ?1 AND state = ?4",
            params![workspace_id, SetupState::Running, at, SetupState::Pending],
        )?;
        Ok(n == 1)
    }

    pub fn finish(&self, workspace_id: &str, state: SetupState, output: &str, at: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE worktree_setups SET state = ?2, output = ?3, finished_at = ?4 WHERE workspace_id = ?1", params![workspace_id, state, output, at])?;
        Ok(())
    }

    pub fn delete(&self, workspace_id: &str) -> Result<()> {
        self.db.conn()?.execute("DELETE FROM worktree_setups WHERE workspace_id = ?1", [workspace_id])?;
        Ok(())
    }
}
