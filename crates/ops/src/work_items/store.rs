use super::types::{Check, WorkItem};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

const COLS: &str = "id, source, kind, title, url, repo, number, status, created_at, updated_at";

fn from_row(r: &Row) -> rusqlite::Result<WorkItem> {
    Ok(WorkItem { id: r.get(0)?, source: r.get(1)?, kind: r.get(2)?, title: r.get(3)?, url: r.get(4)?, repo: r.get(5)?, number: r.get(6)?, status: r.get(7)?, created_at: r.get(8)?, updated_at: r.get(9)? })
}

pub struct WorkItemStore<'a> {
    pub db: &'a Db,
}

impl WorkItemStore<'_> {
    pub fn insert(&self, w: &WorkItem) -> Result<()> {
        self.db.conn()?.execute(
            &format!("INSERT INTO work_items ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"),
            params![w.id, w.source, w.kind, w.title, w.url, w.repo, w.number, w.status, w.created_at, w.updated_at],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.db.conn()?.execute("DELETE FROM work_items WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Most recently updated first; `archived` picks the archived items instead of the live ones.
    pub fn list(&self, archived: bool) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let filter = if archived { "IS NOT NULL" } else { "IS NULL" };
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM work_items WHERE archived_at {filter} ORDER BY COALESCE(archived_at, updated_at) DESC, id"))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The pull requests of an item: the item itself when it is one, and every pull request of the same repo
    /// whose head branch (as GitHub events reported it) is a branch of the item's sessions or worktrees.
    pub fn pull_requests(&self, work_item_id: &str) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let cols = COLS.split(", ").map(|c| format!("p.{c}")).collect::<Vec<_>>().join(", ");
        let mut stmt = conn.prepare(&format!(
            "SELECT {cols} FROM work_items p WHERE p.kind = 'pr' AND (p.id = ?1 OR EXISTS (
               SELECT 1 FROM github_events e WHERE e.work_item_id = p.id AND json_extract(e.payload, '$.head_ref') IN (
                 SELECT branch FROM sessions WHERE work_item_id = ?1 AND branch IS NOT NULL AND (repo IS NULL OR p.repo IS NULL OR repo = p.repo)
                 UNION SELECT branch FROM workspaces WHERE work_item_id = ?1 AND branch IS NOT NULL AND (repo IS NULL OR p.repo IS NULL OR repo = p.repo))))
             ORDER BY p.updated_at DESC, p.id"
        ))?;
        let rows = stmt.query_map([work_item_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Deletes an item and what hangs off it alone: its canvas and its artifact rows. Its sessions stay, unlinked.
    pub fn remove(&self, id: &str) -> Result<()> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM canvas_edges WHERE work_item_id = ?1", [id])?;
        tx.execute("DELETE FROM canvas_nodes WHERE work_item_id = ?1", [id])?;
        tx.execute("DELETE FROM artifacts WHERE work_item_id = ?1", [id])?;
        tx.execute("UPDATE sessions SET work_item_id = NULL WHERE work_item_id = ?1", [id])?;
        tx.execute("UPDATE workspaces SET work_item_id = NULL WHERE work_item_id = ?1", [id])?;
        tx.execute("UPDATE inbox_items SET work_item_id = NULL WHERE work_item_id = ?1", [id])?;
        let n = tx.execute("DELETE FROM work_items WHERE id = ?1", [id])?;
        anyhow::ensure!(n == 1, "no work item {id}");
        tx.commit()?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Option<WorkItem>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM work_items WHERE id = ?1"), [id], from_row).optional()?)
    }

    /// The head branch of a pull request, as the newest GitHub event about it reported it.
    pub fn head_ref(&self, work_item_id: &str) -> Result<Option<String>> {
        let found: Option<String> = self
            .db
            .conn()?
            .query_row(
                "SELECT json_extract(payload, '$.head_ref') FROM github_events
                 WHERE work_item_id = ?1 AND COALESCE(json_extract(payload, '$.head_ref'), '') <> '' ORDER BY id DESC LIMIT 1",
                [work_item_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found)
    }

    /// Each CI check of a pull request with its latest conclusion, by name.
    pub fn checks(&self, work_item_id: &str) -> Result<Vec<Check>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT json_extract(payload, '$.check_name'), json_extract(payload, '$.conclusion'), url, occurred_at FROM github_events e
             WHERE work_item_id = ?1 AND kind IN ('ci_completed', 'ci_failed') AND json_extract(payload, '$.check_name') IS NOT NULL
               AND id = (SELECT MAX(id) FROM github_events l WHERE l.work_item_id = e.work_item_id AND l.kind IN ('ci_completed', 'ci_failed')
                         AND json_extract(l.payload, '$.check_name') = json_extract(e.payload, '$.check_name'))
             ORDER BY 1",
        )?;
        let rows = stmt
            .query_map([work_item_id], |r| Ok(Check { name: r.get(0)?, conclusion: r.get::<_, Option<String>>(1)?.unwrap_or_default(), url: r.get(2)?, completed_at: r.get(3)? }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
