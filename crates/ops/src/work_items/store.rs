use super::types::WorkItem;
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

    /// Most recently updated first.
    pub fn list(&self) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM work_items ORDER BY updated_at DESC, id"))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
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
}
