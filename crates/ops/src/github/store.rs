use super::types::{GithubEvent, GithubEventKind, NewGithubEvent};
use crate::work_items::types::{CheckOutcome, CheckSource, UpstreamState, WorkItemKind, WorkItemRole};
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

/// An issue or PR as GitHub reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemUpsert<'a> {
    pub kind: WorkItemKind,
    pub title: &'a str,
    pub url: &'a str,
    pub repo: &'a str,
    pub number: i64,
    pub state: UpstreamState,
    pub created_at: &'a str,
    pub updated_at: &'a str,
    pub closed_at: Option<&'a str>,
    pub body: &'a str,
    pub author: &'a str,
    /// Why it is tracked; `None` keeps what is stored. A stronger reason replaces a weaker one.
    pub role: Option<WorkItemRole>,
}

/// What an upsert found: the row's id and the state it had before (`None`: it is new).
#[derive(Debug, Clone, PartialEq)]
pub struct Upserted {
    pub id: String,
    pub previous: Option<UpstreamState>,
    pub role: Option<WorkItemRole>,
}

/// One check run, as stored in `pr_checks`.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckRow {
    /// GitHub's id of the check run: a name is not unique on a commit.
    pub source: CheckSource,
    pub check_id: i64,
    pub name: String,
    pub status: String,
    pub conclusion: String,
    pub outcome: CheckOutcome,
    pub url: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
}

fn rank(role: Option<WorkItemRole>) -> u8 {
    match role {
        Some(WorkItemRole::Author) => 0,
        Some(WorkItemRole::Assignee) => 1,
        Some(WorkItemRole::Review) => 2,
        Some(WorkItemRole::Linked) => 3,
        None => 4,
    }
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

    /// Stores an answer. Writes nothing when the stored row already says the same; `fetched_at` alone moves only
    /// for a row with a poll interval, the one thing that reads it as "asked at" (see `GithubService::fetch`).
    pub fn cache_put(&self, url: &str, row: &CacheRow) -> Result<()> {
        self.db.conn()?.prepare_cached(
            "INSERT INTO github_cache (url, etag, body, poll_interval, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(url) DO UPDATE SET etag = excluded.etag, body = excluded.body, poll_interval = excluded.poll_interval, fetched_at = excluded.fetched_at
             WHERE etag IS NOT excluded.etag OR body IS NOT excluded.body OR poll_interval IS NOT excluded.poll_interval
                OR (excluded.poll_interval IS NOT NULL AND fetched_at IS NOT excluded.fetched_at)",
        )?
        .execute(params![url, row.etag, row.body, row.poll_interval, row.fetched_at])?;
        Ok(())
    }

    /// A 304 for a cached row: the body stays; the ETag, poll interval and (with a poll interval) `fetched_at` are
    /// refreshed only when they differ.
    pub fn cache_not_modified(&self, url: &str, etag: Option<&str>, poll_interval: Option<u32>, fetched_at: &str) -> Result<()> {
        self.db.conn()?.prepare_cached(
            "UPDATE github_cache SET etag = ?2, poll_interval = ?3, fetched_at = CASE WHEN ?3 IS NULL THEN fetched_at ELSE ?4 END
             WHERE url = ?1 AND (etag IS NOT ?2 OR poll_interval IS NOT ?3 OR (?3 IS NOT NULL AND fetched_at IS NOT ?4))",
        )?
        .execute(params![url, etag, poll_interval, fetched_at])?;
        Ok(())
    }

    /// The moment this repo was first synced, recording `now` if this is the first time.
    pub fn first_synced_at(&self, repo: &str, now: &str) -> Result<String> {
        let conn = self.db.conn()?;
        conn.execute("INSERT OR IGNORE INTO github_repos (repo, first_synced_at) VALUES (?1, ?2)", params![repo, now])?;
        // A repo linked but never synced has no first sync yet.
        conn.execute("UPDATE github_repos SET first_synced_at = ?2 WHERE repo = ?1 AND first_synced_at = ''", params![repo, now])?;
        Ok(conn.query_row("SELECT first_synced_at FROM github_repos WHERE repo = ?1", [repo], |r| r.get(0))?)
    }

    /// Inserts or refreshes the work item for a GitHub URL. A title the user set is kept. The
    /// project's own `status` is set only for a new row; the caller recomputes it on a state change.
    pub fn upsert_work_item(&self, item: &ItemUpsert) -> Result<Upserted> {
        // Immediate: it reads the stored state, then writes the new one. Two syncs (the background pass and Settings'
        // button) that both read `open` would both report the merge, and complete the project twice.
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing: Option<(String, Option<UpstreamState>, Option<WorkItemRole>)> = tx.prepare_cached("SELECT id, upstream_state, role FROM work_items WHERE url = ?1")?.query_row([item.url], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        match existing {
            Some((id, previous, stored)) => {
                let role = if rank(item.role) < rank(stored) { item.role } else { stored };
                // Only when GitHub says something new: an unchanged item writes nothing.
                tx.prepare_cached(
                    "UPDATE work_items SET title = CASE WHEN title_edited_at IS NULL THEN ?2 ELSE title END, upstream_state = ?3, updated_at = MAX(updated_at, ?4), closed_at = ?5, body = ?6, author = ?7, role = ?8, kind = ?9 WHERE id = ?1
                       AND (CASE WHEN title_edited_at IS NULL THEN ?2 ELSE title END IS NOT title OR upstream_state IS NOT ?3 OR MAX(updated_at, ?4) IS NOT updated_at OR closed_at IS NOT ?5
                            OR body IS NOT ?6 OR author IS NOT ?7 OR role IS NOT ?8 OR kind IS NOT ?9)",
                )?
                .execute(params![id, item.title, item.state, item.updated_at, item.closed_at, item.body, item.author, role, item.kind])?;
                tx.commit()?;
                Ok(Upserted { id, previous: Some(previous.unwrap_or(UpstreamState::Open)), role })
            }
            None => {
                let id = cockpit_core::new_id();
                tx.execute(
                    "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, created_at, updated_at, closed_at, body, author, role) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    params![id, WorkItemSource::Github, item.kind, item.title, item.url, item.repo, item.number, item.state, item.created_at, item.updated_at, item.closed_at, item.body, item.author, item.role],
                )?;
                tx.commit()?;
                Ok(Upserted { id, previous: None, role: item.role })
            }
        }
    }

    /// Puts back the state a transition started from, so the next sync finds the same change again and redoes what failed.
    pub fn set_upstream_state(&self, id: &str, state: UpstreamState) -> Result<()> {
        self.db.conn()?.execute("UPDATE work_items SET upstream_state = ?2 WHERE id = ?1", params![id, state])?;
        Ok(())
    }

    /// Open issues and pull requests tracked in the repo: `(id, number, is a pull request)`.
    pub fn tracked_open(&self, repo: &str) -> Result<Vec<(String, i64, bool)>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id, number, kind = 'pr' FROM work_items WHERE source = 'github' AND repo = ?1 AND upstream_state = 'open' AND number IS NOT NULL ORDER BY number")?;
        let rows = stmt.query_map([repo], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn set_heads(&self, id: &str, head_ref: &str, head_sha: &str, base_ref: &str, head_repo: &str) -> Result<()> {
        self.db.conn()?.prepare_cached(
            "UPDATE work_items SET head_ref = ?2, head_sha = ?3, base_ref = ?4, head_repo = ?5 WHERE id = ?1
               AND (head_ref IS NOT ?2 OR head_sha IS NOT ?3 OR base_ref IS NOT ?4 OR head_repo IS NOT ?5)",
        )?
        .execute(params![id, head_ref, head_sha, base_ref, head_repo])?;
        Ok(())
    }

    pub fn set_review(&self, id: &str, decision: Option<&str>, unresolved_threads: Option<i64>) -> Result<()> {
        self.db.conn()?.prepare_cached(
            "UPDATE work_items SET review_decision = ?2, unresolved_threads = ?3 WHERE id = ?1 AND (review_decision IS NOT ?2 OR unresolved_threads IS NOT ?3)",
        )?
        .execute(params![id, decision, unresolved_threads])?;
        Ok(())
    }

    pub(crate) fn set_merge(&self, id: &str, merge: &super::types::PrMerge) -> Result<()> {
        self.db.conn()?.prepare_cached(
            "UPDATE work_items SET is_draft = ?2, mergeable = ?3, merge_state = ?4, merge_state_sha = ?5 WHERE id = ?1 AND (is_draft IS NOT ?2 OR mergeable IS NOT ?3 OR merge_state IS NOT ?4 OR merge_state_sha IS NOT ?5)",
        )?
        .execute(params![id, merge.is_draft, merge.mergeable, merge.merge_state, merge.head_sha])?;
        Ok(())
    }

    /// GitHub could not be asked for the merge state, so the one stored is no longer known to hold.
    pub(crate) fn forget_merge_state(&self, id: &str) -> Result<()> {
        self.db.conn()?.prepare_cached("UPDATE work_items SET merge_state = NULL, merge_state_sha = NULL WHERE id = ?1 AND (merge_state IS NOT NULL OR merge_state_sha IS NOT NULL)")?.execute([id])?;
        Ok(())
    }

    /// The pull request's stored check runs, by name.
    pub fn checks(&self, id: &str) -> Result<Vec<CheckRow>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached("SELECT source, check_id, name, status, conclusion, outcome, url, started_at, completed_at FROM pr_checks WHERE work_item_id = ?1 ORDER BY name, source, check_id")?;
        let rows = stmt
            .query_map([id], |r| Ok(CheckRow { source: r.get(0)?, check_id: r.get(1)?, name: r.get(2)?, status: r.get(3)?, conclusion: r.get(4)?, outcome: r.get(5)?, url: r.get(6)?, started_at: r.get(7)?, completed_at: r.get(8)? }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Replaces the pull request's check runs with the ones of its current head commit; writes nothing when they
    /// are the ones stored.
    pub fn replace_checks(&self, id: &str, checks: &[CheckRow]) -> Result<()> {
        let mut wanted = checks.to_vec();
        wanted.sort_by(|a, b| a.name.cmp(&b.name).then(a.source.to_string().cmp(&b.source.to_string())).then(a.check_id.cmp(&b.check_id)));
        if self.checks(id)? == wanted {
            return Ok(());
        }
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM pr_checks WHERE work_item_id = ?1", [id])?;
        for c in &wanted {
            tx.execute(
                "INSERT OR REPLACE INTO pr_checks (work_item_id, source, check_id, name, status, conclusion, outcome, failed, url, started_at, completed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![id, c.source, c.check_id, c.name, c.status, c.conclusion, c.outcome, c.outcome == CheckOutcome::Failed, c.url, c.started_at, c.completed_at],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The project (not `pr_id` itself) that has a worktree of `repo` on `branch`: its own, or one a
    /// session of it works in (a child session's worktree belongs to no project itself).
    pub fn project_on_branch(&self, repo: &str, branch: &str, pr_id: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .conn()?
            .query_row(
                "SELECT work_item_id FROM (
                   SELECT work_item_id, created_at FROM workspaces WHERE repo = ?1 AND branch = ?2 AND work_item_id IS NOT NULL
                   UNION ALL
                   SELECT s.work_item_id, w.created_at FROM workspaces w JOIN sessions s ON s.workspace_id = w.id WHERE w.repo = ?1 AND w.branch = ?2 AND s.work_item_id IS NOT NULL
                 ) WHERE work_item_id <> ?3 ORDER BY created_at LIMIT 1",
                params![repo, branch, pr_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The user took this issue or pull request out of a project, so sync must not put it back.
    pub fn was_detached(&self, id: &str) -> Result<bool> {
        Ok(self.db.conn()?.query_row("SELECT EXISTS (SELECT 1 FROM kv WHERE k = ?1)", [format!("github.detached:{id}")], |r| r.get(0))?)
    }

    /// Records the event unless its key was seen before. Returns whether it is new.
    pub fn insert_event(&self, e: &NewGithubEvent) -> Result<bool> {
        let n = self.db.conn()?.execute(
            "INSERT OR IGNORE INTO github_events (key, kind, repo, number, work_item_id, url, author, title, body, payload, occurred_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![e.key, e.kind, e.repo, e.number, e.work_item_id, e.url, e.author, e.title, e.body, e.payload.to_string(), e.occurred_at, cockpit_core::now()],
        )?;
        Ok(n == 1)
    }

    /// Removes events that happened before `before` on merged pull requests, the one state that cannot come back. An
    /// event's `key` is what stops sync from recording it again as new (and triggering automations a second time), so
    /// the events of anything that is still listed, reopenable (closed) or not tied to an item are kept with their keys.
    /// Returns how many went.
    pub fn prune_events(&self, before: &str) -> Result<usize> {
        Ok(self.db.conn()?.execute(
            "DELETE FROM github_events WHERE occurred_at < ?1 AND work_item_id IN (SELECT id FROM work_items WHERE upstream_state = ?2)",
            params![before, UpstreamState::Merged],
        )?)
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
