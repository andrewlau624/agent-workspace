use super::types::{GithubEvent, GithubEventKind, NewGithubEvent};
use anyhow::Result;
use cockpit_core::types::WorkItemSource;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

#[derive(Debug, Clone, PartialEq)]
pub struct CacheRow {
    pub etag: Option<String>,
    pub body: String,
    pub poll_interval: Option<u32>,
    pub fetched_at: String,
}

/// An issue or PR as stored in `work_items`.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemUpsert<'a> {
    pub kind: &'a str,
    pub title: &'a str,
    pub url: &'a str,
    pub repo: &'a str,
    pub number: i64,
    pub status: &'a str,
    pub created_at: &'a str,
    pub updated_at: &'a str,
}

const EVENT_COLS: &str = "id, key, kind, repo, number, work_item_id, url, author, title, body, payload, occurred_at, created_at";

fn event_from_row(r: &Row) -> rusqlite::Result<GithubEvent> {
    let payload: String = r.get(10)?;
    Ok(GithubEvent {
        id: r.get(0)?, key: r.get(1)?, kind: r.get(2)?, repo: r.get(3)?, number: r.get(4)?, work_item_id: r.get(5)?, url: r.get(6)?, author: r.get(7)?,
        title: r.get(8)?, body: r.get(9)?,
        payload: serde_json::from_str(&payload).map_err(|e| rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e)))?,
        occurred_at: r.get(11)?, created_at: r.get(12)?,
    })
}

pub struct GithubStore<'a> {
    pub db: &'a Db,
}

impl GithubStore<'_> {
    pub fn cache_get(&self, url: &str) -> Result<Option<CacheRow>> {
        Ok(self
            .db
            .conn()?
            .query_row("SELECT etag, body, poll_interval, fetched_at FROM github_cache WHERE url = ?1", [url], |r| Ok(CacheRow { etag: r.get(0)?, body: r.get(1)?, poll_interval: r.get(2)?, fetched_at: r.get(3)? }))
            .optional()?)
    }

    pub fn cache_put(&self, url: &str, row: &CacheRow) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO github_cache (url, etag, body, poll_interval, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(url) DO UPDATE SET etag = excluded.etag, body = excluded.body, poll_interval = excluded.poll_interval, fetched_at = excluded.fetched_at",
            params![url, row.etag, row.body, row.poll_interval, row.fetched_at],
        )?;
        Ok(())
    }

    /// The moment this repo was first synced, recording `now` if this is the first time.
    pub fn first_synced_at(&self, repo: &str, now: &str) -> Result<String> {
        let conn = self.db.conn()?;
        conn.execute("INSERT OR IGNORE INTO github_repos (repo, first_synced_at) VALUES (?1, ?2)", params![repo, now])?;
        Ok(conn.query_row("SELECT first_synced_at FROM github_repos WHERE repo = ?1", [repo], |r| r.get(0))?)
    }

    /// Inserts or refreshes the work item for a GitHub URL and returns its id.
    pub fn upsert_work_item(&self, item: &ItemUpsert) -> Result<String> {
        let conn = self.db.conn()?;
        conn.execute(
            "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(url) DO UPDATE SET title = excluded.title, status = excluded.status, updated_at = excluded.updated_at",
            params![cockpit_core::new_id(), WorkItemSource::Github, item.kind, item.title, item.url, item.repo, item.number, item.status, item.created_at, item.updated_at],
        )?;
        Ok(conn.query_row("SELECT id FROM work_items WHERE url = ?1", [item.url], |r| r.get(0))?)
    }

    /// Records the event unless its key was seen before. Returns whether it is new.
    pub fn insert_event(&self, e: &NewGithubEvent) -> Result<bool> {
        let n = self.db.conn()?.execute(
            "INSERT OR IGNORE INTO github_events (key, kind, repo, number, work_item_id, url, author, title, body, payload, occurred_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![e.key, e.kind, e.repo, e.number, e.work_item_id, e.url, e.author, e.title, e.body, e.payload.to_string(), e.occurred_at, cockpit_core::now()],
        )?;
        Ok(n == 1)
    }

    /// Events with an id above `after`, oldest first.
    pub fn events_after(&self, after: i64, kind: Option<GithubEventKind>, limit: u32) -> Result<Vec<GithubEvent>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {EVENT_COLS} FROM github_events WHERE id > ?1 AND (?2 IS NULL OR kind = ?2) ORDER BY id LIMIT ?3"))?;
        let rows = stmt.query_map(params![after, kind, limit], event_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The newest events first.
    pub fn recent_events(&self, kind: Option<GithubEventKind>, limit: u32) -> Result<Vec<GithubEvent>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {EVENT_COLS} FROM github_events WHERE (?1 IS NULL OR kind = ?1) ORDER BY id DESC LIMIT ?2"))?;
        let rows = stmt.query_map(params![kind, limit], event_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn event(&self, id: i64) -> Result<Option<GithubEvent>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {EVENT_COLS} FROM github_events WHERE id = ?1"), [id], event_from_row).optional()?)
    }

    pub fn max_event_id(&self) -> Result<i64> {
        Ok(self.db.conn()?.query_row("SELECT COALESCE(MAX(id), 0) FROM github_events", [], |r| r.get(0))?)
    }
}
