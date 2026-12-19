use super::types::{ActivityItem, ActivityKind, Check, CheckSource, LinkedItem, ProjectPatch, ProjectResource, ResourceKind, UpstreamState, WorkIntent, WorkItem, WorkItemKind, WorkItemRole, WorkItemStatus};
use anyhow::{ensure, Context, Result};
use cockpit_core::refs::{self, Ref};
use cockpit_core::types::WorkItemSource;
use cockpit_core::Db;
use rusqlite::{params, Connection, OptionalExtension, Row};

/// The project an item is attached to, if it is a linked issue or pull request.
pub(crate) const PARENT: &str = "(SELECT r.work_item_id FROM project_resources r WHERE r.kind = 'github' AND r.ref_id = w.id LIMIT 1)";
/// The item itself and the issues and pull requests attached to it.
pub(crate) const MEMBERS: &str = "(SELECT w.id UNION SELECT r.ref_id FROM project_resources r WHERE r.work_item_id = w.id AND r.kind = 'github' AND r.ref_id IS NOT NULL)";
/// GitHub events a person has to look at.
pub(crate) const ATTENTION_KINDS: &str = "('pr_review_comment', 'issue_comment', 'pr_review', 'bot_review')";
/// GitHub's review decision (and a review's state) when the reviewer asked for changes.
pub(crate) const CHANGES_REQUESTED: &str = "changes_requested";

/// `SELECT ... FROM work_items w`: every stored column plus `parent_id`, `needs_attention` and `changed_since_seen`.
/// A project needs attention while it is open and one of its own pull requests (not one the user
/// only reviews) has a failed check, an unresolved review thread or requested changes, or
/// something was said on it since the user last looked.
fn select() -> String {
    format!(
        "SELECT w.id, w.source, w.kind, w.title, w.url, w.repo, w.number, w.status, w.created_at, w.updated_at, w.description, w.pinned_at,
                w.upstream_state, w.role, w.author, w.body, w.head_ref, w.head_sha, w.base_ref, w.review_decision, w.unresolved_threads, w.seen_at,
                {PARENT} AS parent_id,
                (w.status = 'open' AND (
                   EXISTS (SELECT 1 FROM work_items m WHERE m.id IN {MEMBERS} AND m.upstream_state = 'open' AND COALESCE(m.role, '') <> 'review'
                             AND (COALESCE(m.unresolved_threads, 0) > 0 OR m.review_decision = 'changes_requested'
                                  OR EXISTS (SELECT 1 FROM pr_checks c WHERE c.work_item_id = m.id AND c.failed = 1)))
                   OR EXISTS (SELECT 1 FROM github_events e WHERE e.work_item_id IN {MEMBERS} AND e.kind IN {ATTENTION_KINDS} AND e.occurred_at > COALESCE(w.seen_at, '')))) AS needs_attention,
                EXISTS (SELECT 1 FROM github_events e WHERE e.work_item_id IN {MEMBERS} AND e.occurred_at > COALESCE(w.seen_at, w.created_at)) AS changed_since_seen,
                (SELECT COUNT(*) FROM pr_checks c WHERE c.work_item_id = w.id AND c.failed = 1) AS checks_failed,
                MAX(w.updated_at,
                    COALESCE((SELECT MAX(COALESCE(c.completed_at, c.started_at, '')) FROM pr_checks c WHERE c.work_item_id IN {MEMBERS}), ''),
                    COALESCE((SELECT MAX(e.occurred_at) FROM github_events e WHERE e.work_item_id IN {MEMBERS}), '')) AS activity_at,
                w.is_draft, w.mergeable, w.merge_state
         FROM work_items w"
    )
}

fn from_row(r: &Row) -> rusqlite::Result<WorkItem> {
    Ok(WorkItem {
        id: r.get(0)?, source: r.get(1)?, kind: r.get(2)?, title: r.get(3)?, url: r.get(4)?, repo: r.get(5)?, number: r.get(6)?, status: r.get(7)?, created_at: r.get(8)?, updated_at: r.get(9)?,
        description: r.get(10)?, pinned_at: r.get(11)?, upstream_state: r.get(12)?, role: r.get(13)?, author: r.get(14)?, body: r.get(15)?, head_ref: r.get(16)?, head_sha: r.get(17)?,
        base_ref: r.get(18)?, review_decision: r.get(19)?, unresolved_threads: r.get(20)?, seen_at: r.get(21)?, parent_id: r.get(22)?, needs_attention: r.get(23)?, changed_since_seen: r.get(24)?, checks_failed: r.get(25)?,
        activity_at: r.get(26)?, stale: false, is_draft: r.get(27)?, mergeable: r.get(28)?, merge_state: r.get(29)?,
    })
    .and_then(|mut w| {
        w.stale = crate::project_sources::service::is_stale(Some(&w.activity_at), None, chrono::Utc::now())
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(26, rusqlite::types::Type::Text, e.into()))?;
        Ok(w)
    })
}

/// A GitHub issue or pull request URL as a work item: `owner/name`, number, kind and the URL in its canonical form.
pub fn github_item(url: &str) -> Option<(String, i64, WorkItemKind, String)> {
    let found = refs::parse(url)?;
    let canonical = found.url();
    match found {
        Ref::GithubPr { repo, number } => Some((repo, number, WorkItemKind::Pr, canonical)),
        Ref::GithubIssue { repo, number } => Some((repo, number, WorkItemKind::Issue, canonical)),
        Ref::Linear { .. } | Ref::Web { .. } => None,
    }
}

pub struct WorkItemStore<'a> {
    pub db: &'a Db,
}

impl WorkItemStore<'_> {
    pub fn insert_manual(&self, id: &str, title: &str, description: &str) -> Result<()> {
        let now = cockpit_core::now();
        self.db.conn()?.execute(
            "INSERT INTO work_items (id, source, title, description, status, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, WorkItemSource::Manual, title, description, WorkItemStatus::Open, now],
        )?;
        Ok(())
    }

    /// The tracked row of an issue or pull request, created when GitHub sync has not seen it yet
    /// (the next sync fills in its title and state). Returns its id.
    pub fn ensure_tracked(&self, url: &str, title: Option<&str>) -> Result<String> {
        let (repo, number, kind, canonical) = github_item(url).with_context(|| format!("`{url}` is not a GitHub issue or pull request URL"))?;
        let conn = self.db.conn()?;
        if let Some(id) = conn.query_row("SELECT id FROM work_items WHERE url = ?1", [&canonical], |r| r.get::<_, String>(0)).optional()? {
            return Ok(id);
        }
        let id = cockpit_core::new_id();
        let now = cockpit_core::now();
        let placeholder = format!("{repo}#{number}");
        conn.execute(
            "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, role, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'open', 'open', 'linked', ?8, ?8)",
            params![id, WorkItemSource::Github, kind, title.unwrap_or(&placeholder), canonical, repo, number, now],
        )?;
        if title.is_some() {
            conn.execute("UPDATE work_items SET title_edited_at = ?2 WHERE id = ?1", params![id, now])?;
        }
        Ok(id)
    }

    /// Most recently updated first, pinned ones before the rest; `archived` picks the archived items instead of the live ones.
    pub fn list(&self, archived: bool) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let filter = if archived { "IS NOT NULL" } else { "IS NULL" };
        let mut stmt = conn.prepare_cached(&format!("{} WHERE w.archived_at {filter} ORDER BY w.pinned_at IS NULL, COALESCE(w.archived_at, w.updated_at) DESC, w.id", select()))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get(&self, id: &str) -> Result<Option<WorkItem>> {
        Ok(self.db.conn()?.query_row(&format!("{} WHERE w.id = ?1", select()), [id], from_row).optional()?)
    }

    pub fn by_url(&self, url: &str) -> Result<Option<WorkItem>> {
        Ok(self.db.conn()?.query_row(&format!("{} WHERE w.url = ?1", select()), [url], from_row).optional()?)
    }

    /// The project an item belongs to: the one it is attached to, else itself.
    pub fn project_of(&self, id: &str) -> Result<String> {
        let parent: Option<String> = self.db.conn()?.query_row("SELECT work_item_id FROM project_resources WHERE kind = 'github' AND ref_id = ?1 LIMIT 1", [id], |r| r.get(0)).optional()?;
        Ok(parent.unwrap_or_else(|| id.to_owned()))
    }

    /// The project's own issue or pull request (when it is one) and the ones attached to it.
    pub fn members(&self, id: &str) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!(
            "{} WHERE (w.id = ?1 AND w.source = 'github') OR w.id IN (SELECT ref_id FROM project_resources WHERE work_item_id = ?1 AND kind = 'github' AND ref_id IS NOT NULL) ORDER BY w.id <> ?1, w.created_at, w.id",
            select()
        ))?;
        let rows = stmt.query_map([id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The pull requests of a project: itself when it is one, the ones attached to it, and every pull request
    /// of the same repo whose head branch is a branch of the project's sessions or worktrees.
    pub fn pull_requests(&self, work_item_id: &str) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!(
            "{} WHERE w.kind = 'pr' AND (w.id = ?1
               OR w.id IN (SELECT ref_id FROM project_resources WHERE work_item_id = ?1 AND kind = 'github' AND ref_id IS NOT NULL)
               OR (COALESCE(w.head_ref, '') <> '' AND w.head_ref IN (
                 SELECT branch FROM sessions WHERE work_item_id = ?1 AND branch IS NOT NULL AND (repo IS NULL OR w.repo IS NULL OR repo = w.repo)
                 UNION SELECT branch FROM workspaces WHERE work_item_id = ?1 AND branch IS NOT NULL AND (repo IS NULL OR w.repo IS NULL OR repo = w.repo))))
             ORDER BY w.updated_at DESC, w.id",
            select()
        ))?;
        let rows = stmt.query_map([work_item_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The live (not archived) pull requests whose head is `branch` of `repo`: the repo the head commit
    /// lives in (`head_repo`, GitHub's `owner/name`, which GitHub compares without case), so a fork's
    /// pull request from its own `main` is not one of a checkout of the upstream's `main`.
    pub fn pull_requests_from(&self, repo: &str, branch: &str) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("{} WHERE w.kind = 'pr' AND w.archived_at IS NULL AND w.head_ref = ?2 AND w.head_repo = ?1 COLLATE NOCASE ORDER BY w.updated_at DESC, w.id", select()))?;
        let rows = stmt.query_map([repo, branch], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The live (not archived) pull requests of `repo` whose base is `branch`: the ones stacked on the pull request whose head it is.
    pub fn pull_requests_onto(&self, repo: &str, branch: &str) -> Result<Vec<WorkItem>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("{} WHERE w.kind = 'pr' AND w.archived_at IS NULL AND w.base_ref = ?2 AND w.repo = ?1 COLLATE NOCASE ORDER BY w.updated_at DESC, w.id", select()))?;
        let rows = stmt.query_map([repo, branch], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Every resource of this kind as (project, value), oldest first: the projects holding a Linear ticket are the ones
    /// whose value parses to its URL.
    pub fn resources_of_kind(&self, kind: ResourceKind) -> Result<Vec<(String, String)>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT work_item_id, value FROM project_resources WHERE kind = ?1 ORDER BY created_at, work_item_id")?;
        let rows = stmt.query_map(params![kind], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, String)>>>()?;
        Ok(rows)
    }

    /// The live (not archived) tracked pull request `number` of `repo` (`owner/name`, compared without case as GitHub does).
    pub fn live_pull_request(&self, repo: &str, number: i64) -> Result<Option<WorkItem>> {
        let sql = format!("{} WHERE w.source = 'github' AND w.kind = 'pr' AND w.archived_at IS NULL AND w.repo = ?1 COLLATE NOCASE AND w.number = ?2 ORDER BY w.created_at LIMIT 1", select());
        Ok(self.db.conn()?.query_row(&sql, params![repo, number], from_row).optional()?)
    }

    /// What GitHub item `number` of `repo` is tracked as (a pull request or an issue share one numbering), if it is tracked.
    pub fn github_kind(&self, repo: &str, number: i64) -> Result<Option<WorkItemKind>> {
        let kind: Option<Option<WorkItemKind>> = self.db.conn()?.query_row("SELECT kind FROM work_items WHERE source = 'github' AND repo = ?1 COLLATE NOCASE AND number = ?2 AND kind IS NOT NULL ORDER BY created_at LIMIT 1", params![repo, number], |r| r.get(0)).optional()?;
        Ok(kind.flatten())
    }

    pub fn update(&self, id: &str, patch: &ProjectPatch) -> Result<()> {
        let now = cockpit_core::now();
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let known: i64 = tx.query_row("SELECT COUNT(*) FROM work_items WHERE id = ?1", [id], |r| r.get(0))?;
        ensure!(known == 1, "no work item {id}");
        if let Some(title) = &patch.title {
            let title = title.trim();
            ensure!(!title.is_empty(), "a project needs a title");
            tx.execute("UPDATE work_items SET title = ?2, title_edited_at = ?3 WHERE id = ?1", params![id, title, now])?;
        }
        if let Some(description) = &patch.description {
            tx.execute("UPDATE work_items SET description = ?2 WHERE id = ?1", params![id, description.trim()])?;
        }
        if let Some(pinned) = patch.pinned {
            tx.execute("UPDATE work_items SET pinned_at = CASE WHEN ?2 THEN COALESCE(pinned_at, ?3) ELSE NULL END WHERE id = ?1", params![id, pinned, now])?;
        }
        if let Some(done) = patch.done {
            let status = if done { WorkItemStatus::Done } else { WorkItemStatus::Open };
            tx.execute("UPDATE work_items SET status = ?2, updated_at = ?3 WHERE id = ?1", params![id, status, now])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_seen(&self, id: &str) -> Result<()> {
        let n = self.db.conn()?.execute("UPDATE work_items SET seen_at = ?2 WHERE id = ?1", params![id, cockpit_core::now()])?;
        ensure!(n == 1, "no work item {id}");
        Ok(())
    }

    /// Brings a project's state in line with its issues and pull requests, after one of them changed
    /// state on GitHub or was attached or detached: done (`merged` when a pull request merged, else
    /// `closed`) once every one of them is merged or closed, open again when one is open. A project
    /// the user marked done stays done, and one without any issue or pull request is left alone.
    /// It runs only on such a change, so a project the user reopened stays open.
    pub fn recompute_status(&self, project_id: &str) -> Result<()> {
        let members = self.members(project_id)?;
        let Some(project) = self.get(project_id)? else { return Ok(()) };
        if members.is_empty() || project.status == WorkItemStatus::Done {
            return Ok(());
        }
        let open = members.iter().any(|m| m.upstream_state.is_none_or(|s| s == UpstreamState::Open));
        let merged = members.iter().any(|m| m.upstream_state == Some(UpstreamState::Merged));
        let status = match (open, merged) {
            (true, _) => WorkItemStatus::Open,
            (false, true) => WorkItemStatus::Merged,
            (false, false) => WorkItemStatus::Closed,
        };
        if status != project.status {
            self.db.conn()?.execute("UPDATE work_items SET status = ?2, updated_at = ?3 WHERE id = ?1", params![project_id, status, cockpit_core::now()])?;
        }
        Ok(())
    }

    /// Deletes an item and what hangs off it alone: its resources, its artifacts (rows and
    /// files). Its sessions stay, unlinked, and the issues and pull requests attached to it become
    /// projects of their own again.
    pub fn remove(&self, id: &str) -> Result<()> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let files: Vec<String> = {
            let mut stmt = tx.prepare("SELECT path FROM artifacts WHERE work_item_id = ?1")?;
            let rows = stmt.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        tx.execute("DELETE FROM artifacts WHERE work_item_id = ?1", [id])?;
        tx.execute("DELETE FROM project_resources WHERE work_item_id = ?1 OR ref_id = ?1", [id])?;
        tx.execute("DELETE FROM pr_checks WHERE work_item_id = ?1", [id])?;
        tx.execute("UPDATE sessions SET work_item_id = NULL WHERE work_item_id = ?1", [id])?;
        tx.execute("UPDATE workspaces SET work_item_id = NULL WHERE work_item_id = ?1", [id])?;
        tx.execute("UPDATE inbox_items SET work_item_id = NULL WHERE work_item_id = ?1", [id])?;
        let n = tx.execute("DELETE FROM work_items WHERE id = ?1", [id])?;
        ensure!(n == 1, "no work item {id}");
        tx.commit()?;
        for file in files {
            if let Err(e) = std::fs::remove_file(&file) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    self.db.log_error("work_items.remove_file", &format!("{file}: {e}"));
                }
            }
        }
        Ok(())
    }

    /// The current check runs of the project's pull requests, by pull request and name.
    pub fn checks(&self, work_item_id: &str) -> Result<Vec<Check>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT c.work_item_id, p.number, c.name, c.status, c.conclusion, c.outcome, c.failed, c.url, c.completed_at FROM pr_checks c JOIN work_items p ON p.id = c.work_item_id
             WHERE c.work_item_id = ?1 OR c.work_item_id IN (SELECT ref_id FROM project_resources WHERE work_item_id = ?1 AND kind = 'github' AND ref_id IS NOT NULL)
             ORDER BY p.number, c.name, c.source, c.check_id",
        )?;
        let rows = stmt
            .query_map([work_item_id], |r| Ok(Check { work_item_id: r.get(0)?, number: r.get(1)?, name: r.get(2)?, status: r.get(3)?, conclusion: r.get(4)?, outcome: r.get(5)?, failed: r.get(6)?, url: r.get(7)?, completed_at: r.get(8)? }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// What happened on the project's pull requests and issues, newest first: comments, reviews, bot
    /// reviews and state changes from `github_events`, and the current check runs.
    pub fn activity(&self, project_id: &str, limit: u32) -> Result<Vec<ActivityItem>> {
        let project = self.get(project_id)?.with_context(|| format!("no work item {project_id}"))?;
        let seen = project.seen_at.clone().unwrap_or_default();
        let members = self.members(project_id)?;
        let mut out = vec![];
        let conn = self.db.conn()?;
        for member in &members {
            let open = member.upstream_state.is_none_or(|s| s == UpstreamState::Open);
            // The user can have an agent fix only what is theirs to change: an open pull request they do not just review.
            let actionable = open && member.kind == Some(WorkItemKind::Pr) && member.role != Some(WorkItemRole::Review);
            let base = |id: String, kind: ActivityKind, occurred_at: String| ActivityItem {
                id, kind, work_item_id: member.id.clone(), repo: member.repo.clone(), number: member.number, item_title: member.title.clone(), item_kind: member.kind,
                author: None, body: String::new(), state: None, name: None, path: None, line: None, url: None, occurred_at, needs_attention: false, event_id: None, intent: None,
            };
            let mut stmt = conn.prepare(
                "SELECT id, kind, author, body, url, occurred_at, json_extract(payload, '$.state'), json_extract(payload, '$.path'), json_extract(payload, '$.line')
                 FROM github_events WHERE work_item_id = ?1 AND kind NOT IN ('ci_completed', 'ci_failed') ORDER BY id DESC LIMIT ?2",
            )?;
            type EventRow = (i64, String, Option<String>, String, Option<String>, String, Option<String>, Option<String>, Option<i64>);
            let events = stmt.query_map(params![member.id, limit], |r| -> rusqlite::Result<EventRow> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)) })?;
            for event in events {
                let (id, kind, author, body, url, occurred_at, state, path, line) = event?;
                let kind = match kind.as_str() {
                    "pr_review_comment" => ActivityKind::ReviewComment,
                    "pr_review" => ActivityKind::Review,
                    "bot_review" => ActivityKind::BotReview,
                    "issue_comment" => ActivityKind::Comment,
                    "review_requested" => ActivityKind::ReviewRequested,
                    "merged" => ActivityKind::Merged,
                    "closed" => ActivityKind::Closed,
                    "reopened" => ActivityKind::Reopened,
                    _ => continue,
                };
                let unseen = occurred_at.as_str() > seen.as_str();
                // An inline comment stops asking for attention once its pull request has no open thread left.
                let needs_attention = open && match kind {
                    ActivityKind::ReviewComment => member.unresolved_threads.map_or(unseen, |n| n > 0),
                    ActivityKind::Review => state.as_deref() == Some("changes_requested") || unseen,
                    ActivityKind::BotReview | ActivityKind::Comment => unseen,
                    _ => false,
                };
                let intent = match kind {
                    ActivityKind::ReviewComment | ActivityKind::BotReview if member.unresolved_threads.is_some_and(|n| n > 0) => Some(WorkIntent::AddressReview),
                    ActivityKind::Review if state.as_deref() == Some(CHANGES_REQUESTED) && member.review_decision.as_deref() == Some(CHANGES_REQUESTED) => Some(WorkIntent::AddressReview),
                    _ => None,
                }
                .filter(|_| actionable);
                out.push(ActivityItem { author, body, state, path, line, url, needs_attention, event_id: Some(id), intent, ..base(format!("event:{id}"), kind, occurred_at) });
            }
            let mut stmt = conn.prepare("SELECT source, check_id, name, status, conclusion, failed, url, COALESCE(completed_at, started_at, '') FROM pr_checks WHERE work_item_id = ?1")?;
            let checks = stmt.query_map([&member.id], |r| Ok((r.get::<_, CheckSource>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, bool>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, String>(7)?)))?;
            for check in checks {
                let (source, check_id, name, status, conclusion, failed, url, at) = check?;
                let state = if conclusion.is_empty() { status } else { conclusion };
                out.push(ActivityItem { state: Some(state), name: Some(name.clone()), url, needs_attention: failed && open, intent: (failed && actionable).then_some(WorkIntent::FixChecks), ..base(format!("check:{}:{source}:{check_id}", member.id), ActivityKind::Check, at) });
            }
        }
        out.sort_by(|a, b| b.occurred_at.cmp(&a.occurred_at).then_with(|| a.id.cmp(&b.id)));
        out.truncate(limit as usize);
        Ok(out)
    }

    // ───────── resources ─────────

    /// A tracked pull request's state and check counts, by repository and number.
    pub fn pull_request(&self, repo: &str, number: i64) -> Result<Option<LinkedItem>> {
        let conn = self.db.conn()?;
        let id: Option<String> = conn
            .query_row("SELECT id FROM work_items WHERE source = ?1 AND kind = ?2 AND repo = ?3 AND number = ?4 ORDER BY created_at LIMIT 1", params![WorkItemSource::Github, WorkItemKind::Pr, repo, number], |r| r.get(0))
            .optional()?;
        match id {
            Some(id) => Self::linked_item(&conn, &id),
            None => Ok(None),
        }
    }

    fn linked_item(conn: &Connection, id: &str) -> Result<Option<LinkedItem>> {
        Ok(conn
            .query_row(
                "SELECT w.id, w.kind, w.repo, w.number, w.title, w.upstream_state, w.head_ref, w.review_decision, w.unresolved_threads,
                        (SELECT COUNT(*) FROM pr_checks c WHERE c.work_item_id = w.id),
                        (SELECT COUNT(*) FROM pr_checks c WHERE c.work_item_id = w.id AND c.failed = 1),
                        (SELECT COUNT(*) FROM pr_checks c WHERE c.work_item_id = w.id AND c.outcome = 'passed'),
                        (SELECT COUNT(*) FROM pr_checks c WHERE c.work_item_id = w.id AND c.outcome = 'running'),
                        CASE WHEN w.merge_state_sha = w.head_sha THEN w.merge_state END
                 FROM work_items w WHERE w.id = ?1",
                [id],
                |r| Ok(LinkedItem { id: r.get(0)?, kind: r.get(1)?, repo: r.get(2)?, number: r.get(3)?, title: r.get(4)?, upstream_state: r.get(5)?, head_ref: r.get(6)?, review_decision: r.get(7)?, unresolved_threads: r.get(8)?, checks_total: r.get(9)?, checks_failed: r.get(10)?, checks_passed: r.get(11)?, checks_running: r.get(12)?, merge_state: r.get(13)? }),
            )
            .optional()?)
    }

    /// The project's own issue or pull request first, then what was attached, oldest first.
    pub fn resources(&self, project_id: &str) -> Result<Vec<ProjectResource>> {
        let project = self.get(project_id)?.with_context(|| format!("no work item {project_id}"))?;
        let conn = self.db.conn()?;
        let mut out = vec![];
        if let (WorkItemSource::Github, Some(url)) = (project.source, &project.url) {
            out.push(ProjectResource { id: format!("self:{}", project.id), work_item_id: project.id.clone(), kind: ResourceKind::Github, value: url.clone(), label: None, is_primary: true, created_at: project.created_at.clone(), item: Self::linked_item(&conn, &project.id)?, state: None });
        }
        let rows: Vec<(ProjectResource, Option<String>)> = {
            let mut stmt = conn.prepare("SELECT id, work_item_id, kind, value, label, is_primary, created_at, ref_id, state FROM project_resources WHERE work_item_id = ?1 ORDER BY created_at, rowid")?;
            let rows = stmt
                .query_map([project_id], |r| Ok((ProjectResource { id: r.get(0)?, work_item_id: r.get(1)?, kind: r.get(2)?, value: r.get(3)?, label: r.get(4)?, is_primary: r.get(5)?, created_at: r.get(6)?, item: None, state: r.get(8)? }, r.get(7)?)))?
                .collect::<rusqlite::Result<_>>()?;
            rows
        };
        for (mut resource, ref_id) in rows {
            if let Some(ref_id) = ref_id {
                resource.item = Self::linked_item(&conn, &ref_id)?;
            }
            out.push(resource);
        }
        Ok(out)
    }

    pub fn resource(&self, id: &str) -> Result<Option<(ProjectResource, Option<String>)>> {
        Ok(self
            .db
            .conn()?
            .query_row("SELECT id, work_item_id, kind, value, label, is_primary, created_at, ref_id, state FROM project_resources WHERE id = ?1", [id], |r| {
                Ok((ProjectResource { id: r.get(0)?, work_item_id: r.get(1)?, kind: r.get(2)?, value: r.get(3)?, label: r.get(4)?, is_primary: r.get(5)?, created_at: r.get(6)?, item: None, state: r.get(8)? }, r.get(7)?))
            })
            .optional()?)
    }

    /// Adds the resource, or returns the id of the row that already holds this value. The first
    /// folder (or repo) of a project is its primary one; `primary` makes this one it.
    pub fn add_resource(&self, project_id: &str, kind: ResourceKind, value: &str, label: Option<&str>, primary: bool, ref_id: Option<&str>) -> Result<String> {
        let mut conn = self.db.conn()?;
        // Immediate: it reads, then writes. A deferred transaction whose snapshot another connection
        // wrote past (a session's events) cannot take the write lock and fails at once with
        // "database is locked"; an immediate one waits its turn (busy timeout).
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let known: i64 = tx.query_row("SELECT COUNT(*) FROM work_items WHERE id = ?1", [project_id], |r| r.get(0))?;
        ensure!(known == 1, "no work item {project_id}");
        let place = matches!(kind, ResourceKind::Folder | ResourceKind::Repo);
        let has_primary: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM project_resources WHERE work_item_id = ?1 AND is_primary = 1)", [project_id], |r| r.get(0))?;
        let primary = place && (primary || !has_primary);
        if primary {
            tx.execute("UPDATE project_resources SET is_primary = 0 WHERE work_item_id = ?1", [project_id])?;
        }
        let existing: Option<String> = tx.query_row("SELECT id FROM project_resources WHERE work_item_id = ?1 AND kind = ?2 AND value = ?3", params![project_id, kind, value], |r| r.get(0)).optional()?;
        let id = match existing {
            Some(id) => {
                tx.execute("UPDATE project_resources SET label = COALESCE(?2, label), is_primary = MAX(is_primary, ?3), ref_id = COALESCE(?4, ref_id) WHERE id = ?1", params![id, label, primary, ref_id])?;
                id
            }
            None => {
                let id = cockpit_core::new_id();
                tx.execute(
                    "INSERT INTO project_resources (id, work_item_id, kind, value, label, is_primary, ref_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![id, project_id, kind, value, label, primary, ref_id, cockpit_core::now()],
                )?;
                id
            }
        };
        tx.commit()?;
        Ok(id)
    }

    /// Attaches a tracked issue or pull request to a project: it stops being a card of its own, and
    /// what it had (sessions, worktrees, artifacts, its own attachments) moves to the project.
    pub fn attach(&self, project_id: &str, child_id: &str, url: &str) -> Result<String> {
        ensure!(project_id != child_id, "a project cannot be attached to itself");
        ensure!(self.project_of(project_id)? == project_id, "work item {project_id} is itself attached to a project; attach to that one");
        {
            let conn = self.db.conn()?;
            conn.execute("DELETE FROM project_resources WHERE kind = 'github' AND ref_id = ?1 AND work_item_id <> ?2", params![child_id, project_id])?;
            conn.execute("UPDATE OR IGNORE project_resources SET work_item_id = ?2 WHERE work_item_id = ?1", params![child_id, project_id])?;
            conn.execute("DELETE FROM project_resources WHERE work_item_id = ?1", [child_id])?;
            for table in ["sessions", "workspaces", "artifacts", "inbox_items"] {
                conn.execute(&format!("UPDATE {table} SET work_item_id = ?2 WHERE work_item_id = ?1"), params![child_id, project_id])?;
            }
        }
        let id = self.add_resource(project_id, ResourceKind::Github, url, None, false, Some(child_id))?;
        self.recompute_status(project_id)?;
        Ok(id)
    }

    /// Sets what a source's service says about it: its title (kept as the label) and its state. Absent values stay.
    pub fn set_resource_detail(&self, id: &str, label: Option<&str>, state: Option<&str>) -> Result<()> {
        let n = self.db.conn()?.execute("UPDATE project_resources SET label = COALESCE(?2, label), state = COALESCE(?3, state) WHERE id = ?1", params![id, label, state])?;
        ensure!(n == 1, "no resource {id}");
        Ok(())
    }

    pub fn remove_resource(&self, id: &str) -> Result<()> {
        let (resource, ref_id) = self.resource(id)?.with_context(|| format!("no resource {id}"))?;
        let conn = self.db.conn()?;
        conn.execute("DELETE FROM project_resources WHERE id = ?1", [id])?;
        if resource.is_primary {
            // The oldest remaining folder or repo takes over as the place sessions start.
            conn.execute(
                "UPDATE project_resources SET is_primary = 1 WHERE id = (SELECT id FROM project_resources WHERE work_item_id = ?1 AND kind IN ('folder', 'repo') ORDER BY created_at, rowid LIMIT 1)",
                [&resource.work_item_id],
            )?;
        }
        if let Some(child) = ref_id {
            // An item that was only tracked because of this link, and has nothing of its own, goes away with it.
            let orphan: bool = conn.query_row(
                "SELECT role = 'linked' AND NOT EXISTS (SELECT 1 FROM sessions WHERE work_item_id = w.id) AND NOT EXISTS (SELECT 1 FROM workspaces WHERE work_item_id = w.id) FROM work_items w WHERE w.id = ?1",
                [&child],
                |r| r.get(0),
            ).optional()?.unwrap_or(false);
            if !orphan {
                // Sync links a pull request to its issue by itself; not this one again.
                conn.execute("INSERT OR REPLACE INTO kv (k, v) VALUES (?1, ?2)", params![format!("github.detached:{child}"), resource.work_item_id])?;
            }
            drop(conn);
            if orphan {
                self.remove(&child)?;
            }
            self.recompute_status(&resource.work_item_id)?;
        }
        Ok(())
    }

    pub fn set_primary_resource(&self, id: &str) -> Result<()> {
        let (resource, _) = self.resource(id)?.with_context(|| format!("no resource {id}"))?;
        ensure!(matches!(resource.kind, ResourceKind::Folder | ResourceKind::Repo), "only a folder or a repo can be where sessions start");
        let conn = self.db.conn()?;
        conn.execute("UPDATE project_resources SET is_primary = (id = ?2) WHERE work_item_id = ?1", params![resource.work_item_id, id])?;
        Ok(())
    }
}
