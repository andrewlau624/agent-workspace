//! News about a session's project for its next turn (`cockpit_core::next_turn::SessionNotes`):
//! failed checks, reviews that request changes, new review comments on threads still open, and
//! resources added to the project, read from what GitHub sync and the project already store.
use super::store::WorkItemStore;
use super::types::ResourceKind;
use crate::github::GithubEventKind;
use anyhow::{Context, Result};
use cockpit_core::next_turn::SessionNotes;
use cockpit_core::sessions::SessionService;
use cockpit_core::Db;
use rusqlite::params;

/// The project's own item and the issues and pull requests attached to it (`?1`: the project).
const MEMBERS: &str = "(SELECT ?1 UNION SELECT r.ref_id FROM project_resources r WHERE r.work_item_id = ?1 AND r.kind = ?3 AND r.ref_id IS NOT NULL)";

/// Reads a session's project news. Owns its `Db` handle so the app and the CLI can hand it to the
/// agent service as a `&dyn SessionNotes`.
pub struct ProjectNotes {
    db: Db,
}

impl ProjectNotes {
    pub fn new(db: Db) -> Self {
        Self { db }
    }
}

/// `owner/name#7`, or the title when the item has no number.
fn item_name(repo: Option<String>, number: Option<i64>, title: String) -> String {
    match (repo, number) {
        (Some(repo), Some(number)) => format!("{repo}#{number}"),
        _ => title,
    }
}

impl SessionNotes for ProjectNotes {
    fn since(&self, session_id: &str, since: &str) -> Result<Vec<String>> {
        let session = SessionService::new(&self.db).get(session_id)?.with_context(|| format!("no session {session_id}"))?;
        let Some(item) = session.work_item_id else {
            return Ok(Vec::new());
        };
        let project = WorkItemStore { db: &self.db }.project_of(&item)?;
        let conn = self.db.conn()?;
        let mut lines = Vec::new();

        // Checks of the project's pull requests that are failing now and finished since.
        let mut stmt = conn.prepare(&format!(
            "SELECT w.repo, w.number, w.title, c.name, c.conclusion FROM pr_checks c JOIN work_items w ON w.id = c.work_item_id
             WHERE c.work_item_id IN {MEMBERS} AND c.failed = 1 AND c.completed_at > ?2 ORDER BY c.completed_at, c.name"
        ))?;
        let rows = stmt.query_map(params![project, since, ResourceKind::Github], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?)))?;
        for row in rows {
            let (repo, number, title, check, conclusion) = row?;
            lines.push(format!("{}: check {check} failed ({conclusion})", item_name(repo, number, title)));
        }

        // Reviews that request changes (GitHub's review `state`, kept lowercased on the event).
        let mut stmt = conn.prepare(&format!(
            "SELECT e.repo, e.number, e.title, e.author FROM github_events e
             WHERE e.work_item_id IN {MEMBERS} AND e.kind IN (?4, ?5) AND json_extract(e.payload, '$.state') = 'changes_requested' AND e.occurred_at > ?2 ORDER BY e.id"
        ))?;
        let rows = stmt.query_map(params![project, since, ResourceKind::Github, GithubEventKind::PrReview, GithubEventKind::BotReview], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, Option<String>>(3)?)))?;
        for row in rows {
            let (repo, number, title, author) = row?;
            lines.push(format!("{}: {} requested changes", item_name(Some(repo), number, title), author.as_deref().unwrap_or("a reviewer")));
        }

        // New review comments on pull requests whose threads are not all resolved.
        let mut stmt = conn.prepare(&format!(
            "SELECT w.repo, w.number, w.title, COUNT(*), w.unresolved_threads FROM github_events e JOIN work_items w ON w.id = e.work_item_id
             WHERE e.work_item_id IN {MEMBERS} AND e.kind = ?4 AND e.occurred_at > ?2 AND COALESCE(w.unresolved_threads, 1) > 0
             GROUP BY w.id ORDER BY MIN(e.id)"
        ))?;
        let rows = stmt.query_map(params![project, since, ResourceKind::Github, GithubEventKind::PrReviewComment], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)?, r.get::<_, Option<i64>>(4)?)))?;
        for row in rows {
            let (repo, number, title, comments, unresolved) = row?;
            let open = unresolved.map(|n| format!(", {n} thread{} unresolved", if n == 1 { "" } else { "s" })).unwrap_or_default();
            lines.push(format!("{}: {comments} new review comment{}{open}", item_name(repo, number, title), if comments == 1 { "" } else { "s" }));
        }

        // Resources added to the project, by the user or by another session's agent.
        let mut stmt = conn.prepare("SELECT kind, value, label FROM project_resources WHERE work_item_id = ?1 AND created_at > ?2 AND linked_by_session IS NOT ?3 ORDER BY created_at, id")?;
        let rows = stmt.query_map(params![project, since, session_id], |r| Ok((r.get::<_, ResourceKind>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))?;
        for row in rows {
            let (kind, value, label) = row?;
            let what = match label.filter(|l| !l.trim().is_empty()) {
                Some(label) => format!("{label} ({value})"),
                None => value,
            };
            lines.push(format!("{kind} linked to the project: {what}"));
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::store::GithubStore;
    use crate::github::types::NewGithubEvent;
    use crate::test_db;
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{Harness, SessionOrigin, SessionState};
    use serde_json::json;

    const BEFORE: &str = "2026-12-08T09:00:00Z";
    const SINCE: &str = "2026-12-08T10:00:00Z";
    const AFTER: &str = "2026-12-08T11:00:00Z";

    fn session(db: &Db, id: &str, project: Option<&str>) {
        let sessions = SessionService::new(db);
        sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        if let Some(project) = project {
            sessions.set_field(id, "work_item_id", Some(project)).unwrap();
        }
    }

    fn event(db: &Db, item: &str, number: i64, kind: GithubEventKind, payload: serde_json::Value, at: &str) {
        GithubStore { db }.insert_event(&NewGithubEvent {
            key: format!("{kind}:{}", cockpit_core::new_id()), kind, repo: "o/n".into(), number: Some(number), work_item_id: Some(item.into()), url: None,
            author: Some("ann".into()), title: "Add CI".into(), body: String::new(), payload, occurred_at: at.into(),
        }).unwrap();
    }

    #[test]
    fn tells_what_changed_in_the_sessions_project_since_a_moment() {
        let (_dir, db) = test_db();
        let conn = db.conn().unwrap();
        // A manual project with its own pull request #7 attached, and an unrelated pull request #9.
        conn.execute("INSERT INTO work_items (id, source, kind, title, status, created_at, updated_at) VALUES ('p', 'manual', NULL, 'Keyset pagination', 'open', ?1, ?1)", [BEFORE]).unwrap();
        for (id, number, unresolved) in [("pr7", 7, Some(2)), ("pr8", 8, Some(0)), ("pr9", 9, None)] {
            conn.execute("INSERT INTO work_items (id, source, kind, title, url, repo, number, status, unresolved_threads, created_at, updated_at) VALUES (?1, 'github', 'pr', 'Add CI', ?2, 'o/n', ?3, 'open', ?4, ?5, ?5)", params![id, format!("https://github.com/o/n/pull/{number}"), number, unresolved, BEFORE]).unwrap();
        }
        for (id, ref_id, at) in [("r7", "pr7", BEFORE), ("r8", "pr8", BEFORE)] {
            conn.execute("INSERT INTO project_resources (id, work_item_id, kind, value, ref_id, created_at) VALUES (?1, 'p', 'github', ?2, ?3, ?4)", params![id, format!("https://github.com/o/n/pull/{ref_id}"), ref_id, at]).unwrap();
        }
        conn.execute("INSERT INTO project_resources (id, work_item_id, kind, value, label, created_at) VALUES ('doc', 'p', 'url', 'https://docs.x/spec', 'Spec', ?1)", [AFTER]).unwrap();
        conn.execute("INSERT INTO project_resources (id, work_item_id, kind, value, created_at) VALUES ('old', 'p', 'folder', '/old', ?1)", [BEFORE]).unwrap();
        // Failing now and finished since; failing but older; passing; failing on a PR of no project.
        for (check_id, (item, name, failed, at)) in [("pr7", "test", 1, AFTER), ("pr7", "lint", 1, BEFORE), ("pr7", "build", 0, AFTER), ("pr9", "test", 1, AFTER)].into_iter().enumerate() {
            conn.execute("INSERT INTO pr_checks (work_item_id, check_id, name, status, conclusion, outcome, failed, completed_at) VALUES (?1, ?2, ?3, 'completed', ?4, ?5, ?6, ?7)", params![item, check_id as i64, name, if failed == 1 { "failure" } else { "success" }, if failed == 1 { "failed" } else { "passed" }, failed, at]).unwrap();
        }
        drop(conn);
        event(&db, "pr7", 7, GithubEventKind::PrReview, json!({ "state": "changes_requested" }), AFTER);
        event(&db, "pr7", 7, GithubEventKind::PrReview, json!({ "state": "approved" }), AFTER);
        event(&db, "pr7", 7, GithubEventKind::PrReview, json!({ "state": "changes_requested" }), BEFORE);
        event(&db, "pr7", 7, GithubEventKind::PrReviewComment, json!({ "path": "a.rs" }), AFTER);
        event(&db, "pr7", 7, GithubEventKind::PrReviewComment, json!({ "path": "b.rs" }), AFTER);
        // Every thread on #8 is resolved already; #9 is not in the project.
        event(&db, "pr8", 8, GithubEventKind::PrReviewComment, json!({}), AFTER);
        event(&db, "pr9", 9, GithubEventKind::PrReviewComment, json!({}), AFTER);
        event(&db, "pr9", 9, GithubEventKind::PrReview, json!({ "state": "changes_requested" }), AFTER);
        session(&db, "s1", Some("p"));
        session(&db, "loose", None);

        let notes = ProjectNotes::new(db.clone());
        assert_eq!(notes.since("s1", SINCE).unwrap(), [
            "o/n#7: check test failed (failure)",
            "o/n#7: ann requested changes",
            "o/n#7: 2 new review comments, 2 threads unresolved",
            "url linked to the project: Spec (https://docs.x/spec)",
        ]);
        assert!(notes.since("s1", "2026-12-08T12:00:00Z").unwrap().is_empty(), "nothing after the last change");
        assert!(notes.since("loose", SINCE).unwrap().is_empty(), "a session in no project has no project news");
        assert!(notes.since("ghost", SINCE).is_err());

        // A session of the attached pull request hears about the whole project.
        session(&db, "s7", Some("pr7"));
        assert_eq!(notes.since("s7", SINCE).unwrap().len(), 4);

        // What a session's own agent linked is news to the project's other sessions, not to it.
        db.conn().unwrap().execute("INSERT INTO project_resources (id, work_item_id, kind, value, label, created_at, linked_by_session) VALUES ('mine', 'p', 'url', 'https://x/mine', 'Mine', ?1, 's1')", [AFTER]).unwrap();
        assert_eq!(notes.since("s1", SINCE).unwrap().len(), 4);
        assert!(notes.since("s7", SINCE).unwrap().contains(&"url linked to the project: Mine (https://x/mine)".to_owned()));
    }
}
