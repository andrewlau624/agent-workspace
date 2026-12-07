use super::types::{WikiPage, WikiStatus};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

pub struct WikiStore<'a> {
    db: &'a Db,
}

/// One `wikis` row.
#[derive(Debug, Clone, PartialEq)]
pub struct WikiRow {
    pub repo_key: String,
    pub folder: String,
    pub commit_sha: Option<String>,
    pub synced_at: Option<String>,
    pub status: WikiStatus,
    pub error: Option<String>,
    pub cost_usd: f64,
}

fn page(r: &Row) -> rusqlite::Result<WikiPage> {
    let sources: String = r.get(7)?;
    Ok(WikiPage { repo_key: r.get(0)?, slug: r.get(1)?, title: r.get(2)?, parent_slug: r.get(3)?, position: r.get(4)?, purpose: r.get(5)?, markdown: r.get(6)?, sources: serde_json::from_str(&sources).unwrap_or_default(), commit_sha: r.get(8)?, updated_at: r.get(9)?, stale: false })
}

const PAGE_COLS: &str = "repo_key, slug, title, parent_slug, position, purpose, markdown, sources, commit_sha, updated_at";

impl<'a> WikiStore<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn wiki(&self, repo_key: &str) -> Result<Option<WikiRow>> {
        Ok(self
            .db
            .conn()?
            .query_row("SELECT repo_key, folder, commit_sha, synced_at, status, error, cost_usd FROM wikis WHERE repo_key = ?1", [repo_key], |r| {
                Ok(WikiRow { repo_key: r.get(0)?, folder: r.get(1)?, commit_sha: r.get(2)?, synced_at: r.get(3)?, status: r.get(4)?, error: r.get(5)?, cost_usd: r.get(6)? })
            })
            .optional()?)
    }

    pub fn wikis(&self) -> Result<Vec<String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT repo_key FROM wikis ORDER BY repo_key")?;
        let rows = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn save_wiki(&self, w: &WikiRow) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO wikis (repo_key, folder, commit_sha, synced_at, status, error, cost_usd) VALUES (?1,?2,?3,?4,?5,?6,?7) \
             ON CONFLICT (repo_key) DO UPDATE SET folder = ?2, commit_sha = ?3, synced_at = ?4, status = ?5, error = ?6, cost_usd = ?7",
            params![w.repo_key, w.folder, w.commit_sha, w.synced_at, w.status, w.error, w.cost_usd],
        )?;
        Ok(())
    }

    pub fn pages(&self, repo_key: &str) -> Result<Vec<WikiPage>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {PAGE_COLS} FROM wiki_pages WHERE repo_key = ?1 ORDER BY position, slug"))?;
        let rows = stmt.query_map([repo_key], page)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn page(&self, repo_key: &str, slug: &str) -> Result<Option<WikiPage>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {PAGE_COLS} FROM wiki_pages WHERE repo_key = ?1 AND slug = ?2"), [repo_key, slug], page).optional()?)
    }

    /// Replaces the wiki's plan: pages not in it are removed, pages in it keep their body.
    pub fn replace_plan(&self, repo_key: &str, plan: &[WikiPage]) -> Result<()> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction()?;
        let keep: Vec<&str> = plan.iter().map(|p| p.slug.as_str()).collect();
        let old: Vec<String> = {
            let mut stmt = tx.prepare("SELECT slug FROM wiki_pages WHERE repo_key = ?1")?;
            let rows = stmt.query_map([repo_key], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for slug in old.iter().filter(|s| !keep.contains(&s.as_str())) {
            tx.execute("DELETE FROM wiki_pages WHERE repo_key = ?1 AND slug = ?2", [repo_key, slug])?;
        }
        for p in plan {
            tx.execute(
                "INSERT INTO wiki_pages (repo_key, slug, title, parent_slug, position, purpose, sources) VALUES (?1,?2,?3,?4,?5,?6,?7) \
                 ON CONFLICT (repo_key, slug) DO UPDATE SET title = ?3, parent_slug = ?4, position = ?5, purpose = ?6, sources = ?7",
                params![repo_key, p.slug, p.title, p.parent_slug, p.position, p.purpose, serde_json::to_string(&p.sources)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn write_page(&self, repo_key: &str, slug: &str, markdown: &str, commit_sha: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE wiki_pages SET markdown = ?3, commit_sha = ?4, updated_at = ?5 WHERE repo_key = ?1 AND slug = ?2", params![repo_key, slug, markdown, commit_sha, cockpit_core::now()])?;
        Ok(())
    }

    pub fn add_cost(&self, repo_key: &str, cost: f64) -> Result<()> {
        self.db.conn()?.execute("UPDATE wikis SET cost_usd = cost_usd + ?2 WHERE repo_key = ?1", params![repo_key, cost])?;
        Ok(())
    }
}
