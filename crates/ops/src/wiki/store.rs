use super::types::{WikiPage, WikiStatus};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};
use std::collections::BTreeMap;

pub struct WikiStore<'a> {
    db: &'a Db,
}

/// One `wikis` row.
#[derive(Debug, Clone, PartialEq)]
pub struct WikiRow {
    pub work_item_id: String,
    pub synced_at: Option<String>,
    pub status: WikiStatus,
    pub error: Option<String>,
    pub cost_usd: f64,
}

/// The row without the body, which lives in the page's artifact file (`path`).
fn page(r: &Row) -> rusqlite::Result<(WikiPage, Option<String>)> {
    let (sources, state): (String, String) = (r.get(6)?, r.get(7)?);
    Ok((
        WikiPage {
            work_item_id: r.get(0)?,
            slug: r.get(1)?,
            title: r.get(2)?,
            parent_slug: r.get(3)?,
            position: r.get(4)?,
            purpose: r.get(5)?,
            markdown: String::new(),
            sources: serde_json::from_str(&sources).unwrap_or_default(),
            source_state: serde_json::from_str(&state).unwrap_or_default(),
            artifact_id: r.get(8)?,
            updated_at: r.get(9)?,
            stale: false,
        },
        r.get(10)?,
    ))
}

impl<'a> WikiStore<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn wiki(&self, work_item_id: &str) -> Result<Option<WikiRow>> {
        Ok(self
            .db
            .conn()?
            .query_row("SELECT work_item_id, synced_at, status, error, cost_usd FROM wikis WHERE work_item_id = ?1", [work_item_id], |r| Ok(WikiRow { work_item_id: r.get(0)?, synced_at: r.get(1)?, status: r.get(2)?, error: r.get(3)?, cost_usd: r.get(4)? }))
            .optional()?)
    }

    pub fn wikis(&self) -> Result<Vec<String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT work_item_id FROM wikis ORDER BY work_item_id")?;
        let rows = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn save_wiki(&self, w: &WikiRow) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO wikis (work_item_id, synced_at, status, error, cost_usd) VALUES (?1,?2,?3,?4,?5) ON CONFLICT (work_item_id) DO UPDATE SET synced_at = ?2, status = ?3, error = ?4, cost_usd = ?5",
            params![w.work_item_id, w.synced_at, w.status, w.error, w.cost_usd],
        )?;
        Ok(())
    }

    /// Pages in plan order, each with its body read from its artifact's file (empty when the
    /// page was never written or the file is gone).
    pub fn pages(&self, work_item_id: &str) -> Result<Vec<WikiPage>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT p.work_item_id, p.slug, p.title, p.parent_slug, p.position, p.purpose, p.sources, p.source_state, a.id, p.updated_at, a.path \
             FROM wiki_pages p LEFT JOIN artifacts a ON a.id = p.artifact_id WHERE p.work_item_id = ?1 ORDER BY p.position, p.slug",
        )?;
        let rows = stmt.query_map([work_item_id], page)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .map(|(mut page, path)| {
                page.markdown = path.and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
                page
            })
            .collect())
    }

    /// Replaces the plan: pages in it keep their body and recorded versions; pages not in it are
    /// dropped from the table. Returns the dropped pages' `(slug, artifact id)`.
    pub fn replace_plan(&self, work_item_id: &str, plan: &[WikiPage]) -> Result<Vec<(String, Option<String>)>> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let old: Vec<(String, Option<String>)> = {
            let mut stmt = tx.prepare("SELECT slug, artifact_id FROM wiki_pages WHERE work_item_id = ?1")?;
            let rows = stmt.query_map([work_item_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let dropped: Vec<_> = old.into_iter().filter(|(slug, _)| !plan.iter().any(|p| &p.slug == slug)).collect();
        for (slug, _) in &dropped {
            tx.execute("DELETE FROM wiki_pages WHERE work_item_id = ?1 AND slug = ?2", [work_item_id, slug])?;
        }
        for p in plan {
            tx.execute(
                "INSERT INTO wiki_pages (work_item_id, slug, title, parent_slug, position, purpose, sources) VALUES (?1,?2,?3,?4,?5,?6,?7) \
                 ON CONFLICT (work_item_id, slug) DO UPDATE SET title = ?3, parent_slug = ?4, position = ?5, purpose = ?6, sources = ?7",
                params![work_item_id, p.slug, p.title, p.parent_slug, p.position, p.purpose, serde_json::to_string(&p.sources)?],
            )?;
        }
        tx.commit()?;
        Ok(dropped)
    }

    pub fn write_page(&self, work_item_id: &str, slug: &str, artifact_id: &str, state: &BTreeMap<String, String>) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE wiki_pages SET artifact_id = ?3, source_state = ?4, updated_at = ?5 WHERE work_item_id = ?1 AND slug = ?2",
            params![work_item_id, slug, artifact_id, serde_json::to_string(state)?, cockpit_core::now()],
        )?;
        Ok(())
    }

    pub fn add_cost(&self, work_item_id: &str, cost: f64) -> Result<()> {
        self.db.conn()?.execute("UPDATE wikis SET cost_usd = cost_usd + ?2 WHERE work_item_id = ?1", params![work_item_id, cost])?;
        Ok(())
    }
}
