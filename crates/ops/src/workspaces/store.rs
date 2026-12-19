use super::types::{WorkItemRef, Workspace};
use anyhow::Result;
use cockpit_core::types::WorkspaceKind;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

const COLS: &str = "id, kind, path, repo, branch, work_item_id, created_at";

fn from_row(r: &Row) -> rusqlite::Result<Workspace> {
    Ok(Workspace { id: r.get(0)?, kind: r.get(1)?, path: r.get(2)?, repo: r.get(3)?, branch: r.get(4)?, work_item_id: r.get(5)?, created_at: r.get(6)? })
}

pub struct WorkspaceStore<'a> {
    pub db: &'a Db,
}

impl WorkspaceStore<'_> {
    pub fn insert(&self, w: &Workspace) -> Result<()> {
        self.db.conn()?.execute(
            &format!("INSERT INTO workspaces ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"),
            params![w.id, w.kind, w.path, w.repo, w.branch, w.work_item_id, w.created_at],
        )?;
        Ok(())
    }

    pub fn list(&self, work_item_id: Option<&str>) -> Result<Vec<Workspace>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!("SELECT {COLS} FROM workspaces WHERE (?1 IS NULL OR work_item_id = ?1) ORDER BY created_at, id"))?;
        let rows = stmt.query_map(params![work_item_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Looks a workspace up by id or by path.
    pub fn find(&self, id_or_path: &str) -> Result<Option<Workspace>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM workspaces WHERE id = ?1 OR path = ?1"), [id_or_path], from_row).optional()?)
    }

    /// The item's worktree of one repo (`repo` as `Workspace::repo` holds it). A project has one per repo.
    pub fn worktree_for_item_repo(&self, work_item_id: &str, repo: &str) -> Result<Option<Workspace>> {
        Ok(self
            .db
            .conn()?
            .query_row(
                &format!("SELECT {COLS} FROM workspaces WHERE work_item_id = ?1 AND kind = ?2 AND repo = ?3 ORDER BY created_at DESC LIMIT 1"),
                params![work_item_id, WorkspaceKind::Worktree, repo],
                from_row,
            )
            .optional()?)
    }

    pub fn worktree_for_item(&self, work_item_id: &str) -> Result<Option<Workspace>> {
        Ok(self
            .db
            .conn()?
            .query_row(
                &format!("SELECT {COLS} FROM workspaces WHERE work_item_id = ?1 AND kind = ?2 ORDER BY created_at DESC LIMIT 1"),
                params![work_item_id, WorkspaceKind::Worktree],
                from_row,
            )
            .optional()?)
    }

    /// Deletes the row. Sessions that ran there keep their history but lose the link.
    pub fn delete(&self, id: &str) -> Result<()> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("UPDATE sessions SET workspace_id = NULL WHERE workspace_id = ?1", [id])?;
        tx.execute("DELETE FROM workspaces WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn work_item(&self, id: &str) -> Result<Option<WorkItemRef>> {
        Ok(self
            .db
            .conn()?
            .query_row("SELECT id, title, number FROM work_items WHERE id = ?1", [id], |r| Ok(WorkItemRef { id: r.get(0)?, title: r.get(1)?, number: r.get(2)? }))
            .optional()?)
    }
}
