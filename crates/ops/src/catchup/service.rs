use super::types::{CatchUp, CatchUpEntry, CatchUpGroup, CatchUpKind, ItemRef};
use anyhow::Result;
use cockpit_core::nav::NavTarget;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;

/// `kv` key: the moment the user last looked (`mark_seen`).
const LAST_SEEN: &str = "app.last_seen_at";
/// Without a recorded moment, catch-up covers this many hours.
const DEFAULT_HOURS: i64 = 24;
const SUMMARY_CHARS: usize = 240;

pub struct CatchUpService<'a> {
    db: &'a Db,
}

/// The first lines of a text, as one line.
fn brief(text: &str) -> Option<String> {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return None;
    }
    Some(if flat.chars().count() > SUMMARY_CHARS { format!("{}…", flat.chars().take(SUMMARY_CHARS).collect::<String>().trim_end()) } else { flat })
}

impl<'a> CatchUpService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn last_seen(&self) -> Result<Option<String>> {
        Ok(self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [LAST_SEEN], |r| r.get(0)).optional()?)
    }

    /// Records that the user has seen everything up to now; the next catch-up starts here.
    pub fn mark_seen(&self) -> Result<String> {
        let now = cockpit_core::now();
        self.db.conn()?.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", params![LAST_SEEN, now])?;
        Ok(now)
    }

    /// What happened since `since` (default: the last `mark_seen`, else a day ago). Reads only
    /// what is stored: a session's result is its saved summary, never a model call.
    pub fn catch_up(&self, since: Option<&str>) -> Result<CatchUp> {
        let since = match since {
            Some(since) => since.to_owned(),
            None => self.last_seen()?.unwrap_or_else(|| (chrono::Utc::now() - chrono::Duration::hours(DEFAULT_HOURS)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        };
        let conn = self.db.conn()?;
        // (project id or None, entry)
        let mut found: Vec<(Option<String>, bool, CatchUpEntry)> = vec![];
        const NAME: &str = "COALESCE(NULLIF(s.title, ''), NULLIF(s.harness_title, ''), NULLIF(s.first_prompt, ''), 'Session')";

        // Sessions that finished a turn, ended, or failed.
        let mut stmt = conn.prepare(&format!("SELECT s.id, {NAME}, s.state, s.summary, s.work_item_id, s.updated_at FROM sessions s WHERE s.updated_at > ?1 AND s.archived_at IS NULL AND s.state IN ('idle', 'done', 'failed')"))?;
        let rows = stmt.query_map([&since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?)))?;
        for row in rows {
            let (id, name, state, summary, project, at) = row?;
            let failed = state == "failed";
            found.push((project.clone(), true, CatchUpEntry {
                kind: if failed { CatchUpKind::SessionFailed } else { CatchUpKind::SessionFinished },
                at, title: brief(&name).unwrap_or(name), summary: summary.as_deref().and_then(brief), target: NavTarget::Session { session_id: id.clone(), work_item_id: project },
                inbox_item_id: None, session_id: Some(id), item: None, needs_you: failed,
            }));
        }

        // Sessions blocked on the user: every open question, permission or decision, however old.
        let mut stmt = conn.prepare(&format!(
            "SELECT i.id, i.title, i.body, i.session_id, COALESCE(s.work_item_id, i.work_item_id), i.created_at, {NAME}
             FROM inbox_items i LEFT JOIN sessions s ON s.id = i.session_id WHERE i.state = 'open' AND i.kind IN ('question', 'permission', 'decision')"
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?)))?;
        for row in rows {
            let (id, title, body, session, project, at, name) = row?;
            found.push((project.clone(), session.is_some(), CatchUpEntry {
                kind: CatchUpKind::SessionBlocked, at, title: if session.is_some() { brief(&name).unwrap_or(name) } else { title.clone() }, summary: brief(&format!("{title} {body}")),
                target: NavTarget::Inbox { inbox_item_id: id.clone(), session_id: session.clone(), work_item_id: project }, inbox_item_id: Some(id), session_id: session, item: None, needs_you: true,
            }));
        }

        let mut stmt = conn.prepare("SELECT a.id, a.title, a.session_id, COALESCE(a.work_item_id, s.work_item_id), a.created_at, a.origin FROM artifacts a LEFT JOIN sessions s ON s.id = a.session_id WHERE a.created_at > ?1")?;
        let rows = stmt.query_map([&since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?)))?;
        for row in rows {
            let (id, title, session, project, at, origin) = row?;
            if origin == "user" {
                continue; // The user knows what they wrote.
            }
            found.push((project.clone(), session.is_some(), CatchUpEntry {
                kind: CatchUpKind::Artifact, at, title, summary: None, target: NavTarget::Artifact { artifact_id: id, work_item_id: project, session_id: session.clone() },
                inbox_item_id: None, session_id: session, item: None, needs_you: false,
            }));
        }

        // GitHub: comments, reviews, CI results, merges. A passing check is one line per pull request, not one per check.
        let mut stmt = conn.prepare(
            "SELECT e.id, e.kind, e.author, e.body, e.url, e.occurred_at, json_extract(e.payload, '$.state'), json_extract(e.payload, '$.check_name'), json_extract(e.payload, '$.conclusion'),
                    w.id, w.repo, w.number, w.title, w.url, w.upstream_state,
                    COALESCE((SELECT r.work_item_id FROM project_resources r WHERE r.kind = 'github' AND r.ref_id = w.id LIMIT 1), w.id)
             FROM github_events e JOIN work_items w ON w.id = e.work_item_id WHERE e.occurred_at > ?1 ORDER BY e.id",
        )?;
        type Row = (i64, String, Option<String>, String, Option<String>, String, Option<String>, Option<String>, Option<String>, String, Option<String>, Option<i64>, String, Option<String>, Option<String>, String);
        let rows = stmt.query_map([&since], |r| -> rusqlite::Result<Row> {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?, r.get(13)?, r.get(14)?, r.get(15)?))
        })?;
        let mut passed: BTreeMap<String, (usize, CatchUpEntry, String)> = BTreeMap::new();
        for row in rows {
            let (_, kind, author, body, url, at, state, check, conclusion, item_id, repo, number, item_title, item_url, upstream, project) = row?;
            let open = upstream.as_deref().is_none_or(|s| s == "open");
            let item = ItemRef { work_item_id: item_id.clone(), repo, number, title: item_title.clone() };
            let by = author.clone().unwrap_or_default();
            let (kind, title, summary, needs_you) = match kind.as_str() {
                "pr_review_comment" => (CatchUpKind::ReviewComment, by, brief(&body), open),
                "pr_review" => (CatchUpKind::Review, format!("{by}: {}", state.clone().unwrap_or_default().replace('_', " ")), brief(&body), open && state.as_deref() == Some("changes_requested")),
                "bot_review" => (CatchUpKind::BotReview, by, brief(&body), false),
                "issue_comment" => (CatchUpKind::Comment, by, brief(&body), false),
                "review_requested" => (CatchUpKind::ReviewRequested, by, None, open),
                "ci_failed" => (CatchUpKind::CiFailed, check.unwrap_or_default(), conclusion, open),
                "ci_completed" if conclusion.as_deref() == Some("success") => (CatchUpKind::CiPassed, check.unwrap_or_default(), None, false),
                "merged" => (CatchUpKind::PrMerged, item_title.clone(), None, false),
                "closed" => (CatchUpKind::PrClosed, item_title.clone(), None, false),
                _ => continue,
            };
            let target = match url.or(item_url) {
                Some(url) => NavTarget::Url { url, work_item_id: Some(project.clone()) },
                None => NavTarget::Project { work_item_id: project.clone() },
            };
            let entry = CatchUpEntry { kind, at, title, summary, target, inbox_item_id: None, session_id: None, item: Some(item), needs_you };
            if kind == CatchUpKind::CiPassed {
                let slot = passed.entry(item_id).or_insert_with(|| (0, entry.clone(), project.clone()));
                *slot = (slot.0 + 1, entry, slot.2.clone());
            } else {
                found.push((Some(project), true, entry));
            }
        }
        for (_, (count, mut entry, project)) in passed {
            if count > 1 {
                entry.title = format!("{count} checks passed");
            }
            found.push((Some(project), true, entry));
        }

        let mut stmt = conn.prepare("SELECT r.id, r.workflow, r.status, r.error, r.output_tail, r.session_id, s.work_item_id, r.finished_at FROM workflow_runs r LEFT JOIN sessions s ON s.id = r.session_id WHERE r.finished_at > ?1 AND r.status IN ('succeeded', 'failed')")?;
        let rows = stmt.query_map([&since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, String>(7)?)))?;
        for row in rows {
            let (id, workflow, status, error, output, session, project, at) = row?;
            let failed = status == "failed";
            let summary = if failed { error.as_deref().and_then(brief) } else { output.lines().rev().find(|l| !l.trim().is_empty()).and_then(brief) };
            found.push((project, false, CatchUpEntry {
                kind: if failed { CatchUpKind::WorkflowFailed } else { CatchUpKind::WorkflowSucceeded },
                at, title: workflow.clone(), summary, target: NavTarget::WorkflowRun { workflow, run_id: id }, inbox_item_id: None, session_id: session, item: None, needs_you: failed,
            }));
        }

        // Applied learnings live in the learn crate's table, when that crate is installed.
        let has_rules: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'learn_rules')", [], |r| r.get(0))?;
        if has_rules {
            let mut stmt = conn.prepare("SELECT created_at, target_path, COALESCE(json_extract(body, '$.draft.rule'), json_extract(body, '$.line'), '') FROM learn_rules WHERE created_at > ?1 AND state = 'active'")?;
            let rows = stmt.query_map([&since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (at, path, rule) = row?;
                found.push((None, false, CatchUpEntry { kind: CatchUpKind::LearningApplied, at, title: brief(&rule).unwrap_or_else(|| "A rule was added".to_owned()), summary: Some(path), target: NavTarget::Learnings, inbox_item_id: None, session_id: None, item: None, needs_you: false }));
            }
        }
        drop(stmt);

        let order = |entries: &mut Vec<CatchUpEntry>| entries.sort_by(|a, b| b.needs_you.cmp(&a.needs_you).then_with(|| b.at.cmp(&a.at)));
        let (total, needs_you) = (found.len(), found.iter().filter(|(_, _, e)| e.needs_you).count());
        let mut by_project: BTreeMap<String, Vec<CatchUpEntry>> = BTreeMap::new();
        let mut loose = vec![];
        let mut other = vec![];
        for (project, of_session, entry) in found {
            match (project, of_session) {
                (Some(project), _) => by_project.entry(project).or_default().push(entry),
                (None, true) => loose.push(entry),
                (None, false) => other.push(entry),
            }
        }
        let mut projects = vec![];
        for (id, mut entries) in by_project {
            order(&mut entries);
            let title: Option<String> = conn.query_row("SELECT title FROM work_items WHERE id = ?1", [&id], |r| r.get(0)).optional()?;
            projects.push(CatchUpGroup { work_item_id: Some(id), title: title.unwrap_or_else(|| "Deleted project".to_owned()), needs_you: entries.iter().any(|e| e.needs_you), entries });
        }
        projects.sort_by(|a, b| b.needs_you.cmp(&a.needs_you).then_with(|| b.entries[0].at.cmp(&a.entries[0].at)));
        order(&mut loose);
        order(&mut other);
        Ok(CatchUp { since, until: cockpit_core::now(), projects, loose: CatchUpGroup { work_item_id: None, title: "Chats".to_owned(), needs_you: loose.iter().any(|e| e.needs_you), entries: loose }, other, total, needs_you })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::work_items::WorkItemService;
    use cockpit_core::inbox::{InboxService, NewInboxItem};
    use cockpit_core::types::InboxKind;

    #[test]
    fn a_seeded_timeline_comes_back_grouped_with_what_waits_first() {
        let (_dir, db) = test_db();
        let conn = db.conn().unwrap();
        let project = WorkItemService::new(&db).create("Keyset pagination").unwrap();
        let (before, since, after) = ("2026-03-01T08:00:00.000Z", "2026-03-01T09:00:00.000Z", "2026-03-01T10:00:00.000Z");
        let session = |id: &str, state: &str, item: Option<&str>, at: &str, summary: Option<&str>| {
            conn.execute("INSERT INTO sessions (id, harness, origin, state, work_item_id, first_prompt, summary, started_at, updated_at) VALUES (?1, 'claude_code', 'app', ?2, ?3, ?4, ?5, ?6, ?6)", params![id, state, item, format!("prompt of {id}"), summary, at]).unwrap();
        };
        session("old", "done", Some(&project.id), before, Some("long ago"));
        session("fin", "idle", Some(&project.id), after, Some("Added the cursor column.\nTests pass."));
        session("bad", "failed", Some(&project.id), after, None);
        session("ask", "waiting", Some(&project.id), before, None);
        session("chat", "done", None, after, Some("42"));
        session("busy", "working", None, after, None);
        let inbox = InboxService::new(&db);
        let ask = inbox.create(NewInboxItem { kind: InboxKind::Permission, session_id: Some("ask".into()), work_item_id: None, title: "Bash: rm -rf build".into(), body: String::new(), payload: serde_json::json!({}) }).unwrap();
        inbox.create(NewInboxItem { kind: InboxKind::Notice, session_id: None, work_item_id: None, title: "fyi".into(), body: String::new(), payload: serde_json::json!({}) }).unwrap();
        conn.execute("INSERT INTO artifacts (id, work_item_id, session_id, title, kind, path, origin, created_at, updated_at) VALUES ('a1', NULL, 'fin', 'Plan', 'markdown', '/x.md', 'agent', ?1, ?1), ('a2', ?2, NULL, 'Mine', 'markdown', '/y.md', 'user', ?1, ?1)", params![after, project.id]).unwrap();
        // A pull request attached to the project: its events land in the project's group and name the pull request.
        conn.execute("INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, created_at, updated_at) VALUES ('pr', 'github', 'pr', 'Add cursor', 'https://github.com/o/n/pull/7', 'o/n', 7, 'open', 'open', ?1, ?1)", [before]).unwrap();
        conn.execute("INSERT INTO project_resources (id, work_item_id, kind, value, ref_id, created_at) VALUES ('r1', ?1, 'github', 'https://github.com/o/n/pull/7', 'pr', ?2)", params![project.id, before]).unwrap();
        let event = |key: &str, kind: &str, payload: serde_json::Value, at: &str| {
            conn.execute("INSERT INTO github_events (key, kind, repo, number, work_item_id, url, author, title, body, payload, occurred_at, created_at) VALUES (?1, ?2, 'o/n', 7, 'pr', 'https://x/c', 'ann', 'Add cursor', 'rename   this\nplease', ?3, ?4, ?4)", params![key, kind, payload.to_string(), at]).unwrap();
        };
        event("e0", "pr_review_comment", serde_json::json!({}), before);
        event("e1", "pr_review_comment", serde_json::json!({ "path": "a.rs" }), after);
        event("e2", "ci_failed", serde_json::json!({ "check_name": "test", "conclusion": "failure" }), after);
        event("e3", "ci_completed", serde_json::json!({ "check_name": "lint", "conclusion": "success" }), after);
        event("e4", "ci_completed", serde_json::json!({ "check_name": "build", "conclusion": "success" }), after);
        event("e5", "merged", serde_json::json!({}), after);
        conn.execute("INSERT INTO workflow_runs (id, workflow, reason, status, error, output_tail, started_at, finished_at) VALUES ('w1', 'daily-digest', '{\"type\":\"manual\"}', 'failed', 'timed out after 60s', '', ?1, ?1), ('w0', 'daily-digest', '{\"type\":\"manual\"}', 'succeeded', NULL, 'done', ?2, ?2)", params![after, before]).unwrap();
        drop(conn);

        let svc = CatchUpService::new(&db);
        let got = svc.catch_up(Some(since)).unwrap();
        assert_eq!((got.projects.len(), got.since.as_str()), (1, since));
        let group = &got.projects[0];
        assert_eq!((group.work_item_id.as_deref(), group.title.as_str(), group.needs_you), (Some(project.id.as_str()), "Keyset pagination", true));
        let kinds: Vec<(CatchUpKind, bool)> = group.entries.iter().map(|e| (e.kind, e.needs_you)).collect();
        use CatchUpKind::*;
        assert_eq!(kinds.iter().filter(|(_, needs)| *needs).map(|(k, _)| *k).collect::<std::collections::HashSet<_>>(), [SessionBlocked, SessionFailed, ReviewComment, CiFailed].into_iter().collect());
        assert!(kinds.iter().position(|(_, needs)| !*needs).unwrap() == 4, "what waits for the user comes first: {kinds:?}");
        let rest: std::collections::HashSet<CatchUpKind> = kinds[4..].iter().map(|(k, _)| *k).collect();
        assert_eq!(rest, [SessionFinished, Artifact, CiPassed, PrMerged].into_iter().collect());

        let by = |kind: CatchUpKind| group.entries.iter().find(|e| e.kind == kind).unwrap();
        assert_eq!((by(SessionFinished).title.as_str(), by(SessionFinished).summary.as_deref()), ("prompt of fin", Some("Added the cursor column. Tests pass.")));
        assert_eq!(by(SessionBlocked).inbox_item_id.as_deref(), Some(ask.as_str()));
        assert_eq!(by(SessionBlocked).target, NavTarget::Inbox { inbox_item_id: ask.clone(), session_id: Some("ask".into()), work_item_id: Some(project.id.clone()) });
        assert_eq!(by(Artifact).target, NavTarget::Artifact { artifact_id: "a1".into(), work_item_id: Some(project.id.clone()), session_id: Some("fin".into()) });
        let comment = by(ReviewComment);
        assert_eq!((comment.summary.as_deref(), comment.item.as_ref().map(|i| (i.work_item_id.as_str(), i.number))), (Some("rename this please"), Some(("pr", Some(7)))));
        assert_eq!(comment.target, NavTarget::Url { url: "https://x/c".into(), work_item_id: Some(project.id.clone()) });
        assert_eq!(by(CiPassed).title, "2 checks passed");
        assert_eq!((by(CiFailed).title.as_str(), by(CiFailed).summary.as_deref()), ("test", Some("failure")));

        assert_eq!(got.loose.entries.iter().map(|e| (e.kind, e.session_id.as_deref(), e.summary.as_deref())).collect::<Vec<_>>(), [(SessionFinished, Some("chat"), Some("42"))]);
        assert_eq!(got.other.iter().map(|e| (e.kind, e.summary.as_deref(), e.needs_you)).collect::<Vec<_>>(), [(WorkflowFailed, Some("timed out after 60s"), true)]);
        assert_eq!((got.total, got.needs_you), (10, 5));

        // After mark_seen the default window starts now: only what still blocks is left.
        assert_eq!(svc.last_seen().unwrap(), None);
        let seen = svc.mark_seen().unwrap();
        assert_eq!(svc.last_seen().unwrap().as_deref(), Some(seen.as_str()));
        let later = svc.catch_up(None).unwrap();
        assert_eq!(later.since, seen);
        assert_eq!(later.projects.iter().flat_map(|g| &g.entries).map(|e| e.kind).collect::<Vec<_>>(), [SessionBlocked]);
        assert!(later.loose.entries.is_empty() && later.other.is_empty());
    }
}
