//! This crate's news, as attention items. Conditions that last (a failing check, a broken sync) are dated
//! by when they began, so they stay seen while they last and come back when they begin again.
use crate::github::GithubEventKind;
use crate::repos::RepoService;
use crate::work_items::store::{ATTENTION_KINDS, MEMBERS, PARENT};
use crate::scheduler::Trigger;
use crate::workflows::{load_dir, RunStatus};
use anyhow::Result;
use cockpit_core::attention::{AttentionItem, AttentionKind, AttentionSource, SettingsSection, Severity, Subject};
use cockpit_core::lifecycle::rfc3339;
use cockpit_core::remedy::Remedy;
use cockpit_core::Db;
use rusqlite::params;
use std::path::Path;

/// Open projects (not archived, not attached to another one) and their own open pull requests and issues
/// (not ones the user only reviews): failed checks, requested changes, open review threads, and what was
/// said since the user last looked. The same rule as `WorkItem.needs_attention`, item by item.
pub struct GithubSource;

impl GithubSource {
    fn members(db: &Db) -> Result<Vec<AttentionItem>> {
        let conn = db.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT w.id, m.id, m.title, m.review_decision, COALESCE(m.unresolved_threads, 0), m.updated_at,
                    (SELECT group_concat(c.name, ', ') FROM pr_checks c WHERE c.work_item_id = m.id AND c.failed = 1),
                    (SELECT MAX(COALESCE(c.completed_at, c.started_at)) FROM pr_checks c WHERE c.work_item_id = m.id AND c.failed = 1),
                    (SELECT MAX(e.occurred_at) FROM github_events e WHERE e.work_item_id = m.id AND e.kind = ?1),
                    (SELECT MAX(e.occurred_at) FROM github_events e WHERE e.work_item_id = m.id AND e.kind = ?2)
             FROM work_items w JOIN work_items m ON m.id IN {MEMBERS}
             WHERE w.status = 'open' AND w.archived_at IS NULL AND {PARENT} IS NULL AND m.upstream_state = 'open' AND COALESCE(m.role, '') <> 'review'"
        ))?;
        let rows = stmt.query_map(params![GithubEventKind::PrReview, GithubEventKind::PrReviewComment], |r| {
            Ok((
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, i64>(4)?, r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<String>>(8)?, r.get::<_, Option<String>>(9)?,
            ))
        })?;
        let mut out = vec![];
        for row in rows {
            let (project, member, title, decision, threads, updated_at, failed, failed_at, reviewed_at, commented_at) = row?;
            let subject = Subject::Project { id: project };
            if let Some(names) = failed {
                out.push(AttentionItem::new(format!("checks_failed:{member}"), AttentionKind::ChecksFailed, subject.clone(), Severity::Error, format!("Checks failed: {title}"), format!("Failed: {names}"), failed_at.unwrap_or_else(|| updated_at.clone())));
            }
            if decision.as_deref() == Some("changes_requested") {
                out.push(AttentionItem::new(format!("changes_requested:{member}"), AttentionKind::ChangesRequested, subject.clone(), Severity::Warning, format!("Changes requested: {title}"), String::new(), reviewed_at.unwrap_or_else(|| updated_at.clone())));
            }
            if threads > 0 {
                let reason = if threads == 1 { "1 open review thread".to_owned() } else { format!("{threads} open review threads") };
                out.push(AttentionItem::new(format!("open_threads:{member}"), AttentionKind::OpenThreads, subject, Severity::Info, format!("Review threads open: {title}"), reason, commented_at.unwrap_or(updated_at)));
            }
        }
        Ok(out)
    }

    /// Comments and reviews since the user last opened the project (events older than the project are history).
    fn said(db: &Db) -> Result<Vec<AttentionItem>> {
        let conn = db.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT w.id, w.title, COUNT(*), MAX(e.occurred_at) FROM work_items w
             JOIN github_events e ON e.work_item_id IN {MEMBERS} AND e.kind IN {ATTENTION_KINDS} AND e.occurred_at > COALESCE(w.seen_at, w.created_at)
             WHERE w.status = 'open' AND w.archived_at IS NULL AND {PARENT} IS NULL GROUP BY w.id"
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)))?;
        let mut out = vec![];
        for row in rows {
            let (project, title, n, last) = row?;
            let reason = if n == 1 { "1 comment or review since you last looked".to_owned() } else { format!("{n} comments and reviews since you last looked") };
            out.push(AttentionItem::new(format!("activity:{project}"), AttentionKind::NewActivity, Subject::Project { id: project }, Severity::Info, format!("New activity: {title}"), reason, last));
        }
        Ok(out)
    }
}

impl AttentionSource for GithubSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        let mut out = Self::members(db)?;
        out.extend(Self::said(db)?);
        Ok(out)
    }
}

/// Automations whose latest run for an issue, pull request or folder failed. A later run that did more
/// than skip settles it.
pub struct AutomationSource;

impl AttentionSource for AutomationSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        let conn = db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT r.workflow, r.scope_key, COALESCE(r.summary, r.error, ''), COALESCE(r.finished_at, r.started_at) FROM workflow_runs r
             WHERE r.status = ?1 AND NOT EXISTS (SELECT 1 FROM workflow_runs n WHERE n.workflow = r.workflow AND n.scope_key = r.scope_key AND n.status <> ?2 AND n.started_at > r.started_at)",
        )?;
        let rows = stmt.query_map(params![RunStatus::Failed, RunStatus::Skipped], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
        let mut out = vec![];
        for row in rows {
            let (workflow, scope, reason, at) = row?;
            out.push(AttentionItem::new(format!("automation:{workflow}:{scope}"), AttentionKind::AutomationFailed, Subject::Automation { name: workflow.clone() }, Severity::Error, format!("Automation failed: {workflow}"), reason, at));
        }
        Ok(out)
    }
}

/// How long a sync failure lasts before it is news: a network blip or a GitHub hiccup clears on the next sync (every
/// 30 s), and the user can do nothing about it while it lasts.
const SYNC_GRACE_MINUTES: i64 = 10;

/// The GitHub sync: a failure that stops it as a whole, each linked repository that fails to sync (each once it has
/// lasted `SYNC_GRACE_MINUTES`), and each automation that starts on GitHub events while no repository is linked (so it
/// can never start).
pub struct SyncSource;

impl AttentionSource for SyncSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        let subject = Subject::Settings { section: SettingsSection::Repositories };
        let settled = (chrono::Utc::now() - chrono::Duration::minutes(SYNC_GRACE_MINUTES)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let mut out = vec![];
        if let Some((error, since)) = RepoService::new(db).sync_failure()?.filter(|(_, since)| *since <= settled) {
            out.push(AttentionItem::new("sync".to_owned(), AttentionKind::SyncFailed, subject.clone(), Severity::Error, "GitHub sync is not running".to_owned(), error, since));
        }
        let conn = db.conn()?;
        // A repository has been failing since it last synced (or since it was linked).
        let mut stmt = conn.prepare("SELECT repo, last_error, COALESCE(last_ok_at, added_at, first_synced_at) FROM github_repos WHERE removed_at IS NULL AND last_error IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        for row in rows {
            let (repo, error, since) = row?;
            if since > settled {
                continue;
            }
            out.push(AttentionItem::new(format!("sync:{repo}"), AttentionKind::SyncFailed, subject.clone(), Severity::Warning, format!("{repo} does not sync"), error, since));
        }
        out.extend(no_repo_items(db, &cockpit_core::paths::workflows_dir())?);
        Ok(out)
    }
}

/// An enabled automation started by GitHub events, while no repository is linked: dated by its file.
fn no_repo_items(db: &Db, workflows: &Path) -> Result<Vec<AttentionItem>> {
    let repos = RepoService::new(db);
    let subject = Subject::Settings { section: SettingsSection::Repositories };
    let mut on = vec![];
    for (path, workflow) in load_dir(workflows)? {
        let Ok(workflow) = workflow else { continue };
        if workflow.enabled && matches!(workflow.trigger, Trigger::Github { .. }) {
            on.push((path, workflow.name));
        }
    }
    if on.is_empty() {
        return Ok(vec![]);
    }
    // A repo followed for a chat's pull request gets its events, but an automation cannot cut a worktree without a clone.
    if !repos.list()?.is_empty() {
        let names = on.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>().join(", ");
        return Ok(repos
            .followed_without_clone()?
            .into_iter()
            .map(|(repo, followed_at)| AttentionItem {
                remedy: Some(Remedy::LinkRepository { repo: repo.clone() }),
                ..AttentionItem::new(
                    format!("sync:no-clone:{repo}"),
                    AttentionKind::SyncFailed,
                    subject.clone(),
                    Severity::Warning,
                    format!("{repo} has no local clone"),
                    format!("A chat opened a pull request in {repo}, so its GitHub events reach {names}, which need a clone to work in: link its clone in Settings → Repositories."),
                    followed_at,
                )
            })
            .collect());
    }
    let mut out = vec![];
    for (path, name) in on {
        let modified = std::fs::metadata(&path)?.modified()?;
        out.push(AttentionItem::new(
            format!("sync:no-repo:{name}"),
            AttentionKind::SyncFailed,
            subject.clone(),
            Severity::Warning,
            format!("{name} is on, but no repository is linked"),
            "It starts on GitHub events from linked repositories; link one in Settings → Repositories.".to_owned(),
            rfc3339(modified.into()),
        ));
    }
    Ok(out)
}

/// This crate's sources, read after `cockpit_core::attention::CORE_SOURCES`.
pub const OPS_SOURCES: [&dyn AttentionSource; 3] = [&GithubSource, &AutomationSource, &SyncSource];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::work_items::service::tests::tracked;
    use crate::work_items::{ResourceKind, WorkItemService};

    fn kinds(items: &[AttentionItem]) -> Vec<(String, AttentionKind, Severity)> {
        let mut out: Vec<_> = items.iter().map(|i| (i.key.clone(), i.kind, i.severity)).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    #[test]
    fn a_projects_pull_requests_give_one_item_per_thing_to_do() {
        let (_dir, db) = test_db();
        let svc = WorkItemService::new(&db);
        let project = svc.create("Pagination").unwrap();
        tracked(&db, "pr7", "pr", "acme/web", 7, "Keyset pagination", Some("feat/keyset"));
        tracked(&db, "pr8", "pr", "acme/web", 8, "Someone else's", Some("x"));
        svc.add_resource(&project.id, ResourceKind::Github, "https://github.com/acme/web/pull/7", None, false).unwrap();
        let conn = db.conn().unwrap();
        conn.execute("UPDATE work_items SET review_decision = 'changes_requested', unresolved_threads = 2 WHERE id = 'pr7'", []).unwrap();
        conn.execute("UPDATE work_items SET role = 'review', review_decision = 'changes_requested' WHERE id = 'pr8'", []).unwrap();
        conn.execute("INSERT INTO pr_checks (work_item_id, check_id, name, status, conclusion, outcome, failed, completed_at) VALUES ('pr7', 1, 'test', 'completed', 'failure', 'failed', 1, '2999-01-01T00:00:00Z'), ('pr7', 2, 'lint', 'completed', 'success', 'passed', 0, NULL)", []).unwrap();
        conn.execute("INSERT INTO github_events (key, kind, repo, number, work_item_id, title, occurred_at, created_at) VALUES ('k1', 'pr_review_comment', 'acme/web', 7, 'pr7', 'nit', '2999-01-01T00:00:00Z', '2999-01-01T00:00:00Z')", []).unwrap();

        let items = GithubSource.items(&db).unwrap();
        assert_eq!(kinds(&items), vec![
            (format!("activity:{}", project.id), AttentionKind::NewActivity, Severity::Info),
            ("changes_requested:pr7".into(), AttentionKind::ChangesRequested, Severity::Warning),
            ("checks_failed:pr7".into(), AttentionKind::ChecksFailed, Severity::Error),
            ("open_threads:pr7".into(), AttentionKind::OpenThreads, Severity::Info),
            // pr8 is its own project; the user only reviews it, so it asks nothing of them.
        ]);
        let failed = items.iter().find(|i| i.kind == AttentionKind::ChecksFailed).unwrap();
        assert_eq!((&failed.subject, failed.reason.as_str(), failed.created_at.as_str()), (&Subject::Project { id: project.id.clone() }, "Failed: test", "2999-01-01T00:00:00Z"));

        // Looking at the project clears what was said, not what is still to be done.
        svc.mark_seen(&project.id).unwrap();
        db.conn().unwrap().execute("UPDATE work_items SET seen_at = '3000-01-01T00:00:00Z' WHERE id = ?1", [&project.id]).unwrap();
        assert_eq!(GithubSource.items(&db).unwrap().len(), 3);
        db.conn().unwrap().execute("UPDATE work_items SET status = 'done' WHERE id = ?1", [&project.id]).unwrap();
        assert!(GithubSource.items(&db).unwrap().is_empty(), "a finished project asks nothing");
    }

    #[test]
    fn an_automation_is_failing_until_a_later_run_settles_it() {
        let (_dir, db) = test_db();
        let run = |id: &str, status: RunStatus, at: &str| {
            db.conn().unwrap().execute("INSERT INTO workflow_runs (id, workflow, reason, status, error, started_at, finished_at, scope_key) VALUES (?1, 'nightly', 'schedule', ?2, 'tests failed', ?3, ?3, '')", params![id, status, at]).unwrap();
        };
        run("r1", RunStatus::Failed, "2026-01-01T00:00:00Z");
        run("r2", RunStatus::Skipped, "2026-01-02T00:00:00Z");
        let items = AutomationSource.items(&db).unwrap();
        assert_eq!(items.iter().map(|i| (i.key.as_str(), i.reason.as_str(), &i.subject)).collect::<Vec<_>>(), vec![("automation:nightly:", "tests failed", &Subject::Automation { name: "nightly".into() })]);
        run("r3", RunStatus::Succeeded, "2026-01-03T00:00:00Z");
        assert!(AutomationSource.items(&db).unwrap().is_empty());
    }

    #[test]
    fn a_sync_failure_is_dated_from_when_it_began() {
        let (_dir, db) = test_db();
        let repos = RepoService::new(&db);
        repos.record_run("2026-03-01T00:00:00Z", Some("me"), None).unwrap();
        assert!(SyncSource.items(&db).unwrap().is_empty());
        repos.record_run("2026-03-01T00:01:00Z", None, Some("gh: not logged in")).unwrap();
        repos.record_run("2026-03-01T00:02:00Z", None, Some("gh: not logged in")).unwrap();
        let items = SyncSource.items(&db).unwrap();
        assert_eq!(items.iter().map(|i| (i.key.as_str(), i.created_at.as_str(), &i.subject)).collect::<Vec<_>>(), vec![("sync", "2026-03-01T00:01:00Z", &Subject::Settings { section: SettingsSection::Repositories })]);
        db.conn().unwrap().execute("INSERT INTO github_repos (repo, first_synced_at, last_ok_at, last_error) VALUES ('acme/web', '2026-01-01T00:00:00Z', '2026-02-01T00:00:00Z', 'HTTP 404')", []).unwrap();
        assert_eq!(SyncSource.items(&db).unwrap().iter().find(|i| i.key == "sync:acme/web").map(|i| i.created_at.as_str()), Some("2026-02-01T00:00:00Z"));

        // A failure that began moments ago (a network blip) is not news until it has lasted the grace period.
        let now = cockpit_core::now();
        repos.record_run(&now, Some("me"), None).unwrap();
        repos.record_run(&now, None, Some("gh api user: error connecting to api.github.com")).unwrap();
        db.conn().unwrap().execute("UPDATE github_repos SET last_ok_at = ?1", [&now]).unwrap();
        assert!(SyncSource.items(&db).unwrap().iter().all(|i| i.key.starts_with("sync:no-repo:")), "{:?}", SyncSource.items(&db).unwrap());
    }

    #[test]
    fn a_github_automation_with_no_linked_repository_says_so() {
        let (dir, db) = test_db();
        let workflows = dir.path().join("workflows");
        std::fs::create_dir_all(&workflows).unwrap();
        let write = |name: &str, trigger: &str, enabled: bool| std::fs::write(workflows.join(format!("{name}.yaml")), format!("name: {name}\ntrigger: {trigger}\nenabled: {enabled}\nprompt: go\n")).unwrap();
        write("ci-fix", "{ github: [ci_failed] }", true);
        write("pr-feedback", "{ github: [pr_review] }", false);
        write("nightly", "{ at: \"03:00\" }", true);
        let items = no_repo_items(&db, &workflows).unwrap();
        assert_eq!(items.iter().map(|i| (i.key.as_str(), i.kind, i.severity, &i.subject, i.title.as_str())).collect::<Vec<_>>(), vec![("sync:no-repo:ci-fix", AttentionKind::SyncFailed, Severity::Warning, &Subject::Settings { section: SettingsSection::Repositories }, "ci-fix is on, but no repository is linked")]);
        db.conn().unwrap().execute("INSERT INTO github_repos (repo, first_synced_at) VALUES ('acme/web', '2026-01-01T00:00:00Z')", []).unwrap();
        assert!(no_repo_items(&db, &workflows).unwrap().is_empty(), "a linked repository lets it start");

        // A repo followed for a chat's pull request, with no clone: named, until a clone is found.
        let repos = RepoService::new(&db);
        repos.follow("acme/api", None).unwrap();
        let items = no_repo_items(&db, &workflows).unwrap();
        assert_eq!(items.iter().map(|i| (i.key.as_str(), i.title.as_str())).collect::<Vec<_>>(), [("sync:no-clone:acme/api", "acme/api has no local clone")]);
        assert!(items[0].reason.contains("ci-fix"), "{}", items[0].reason);
        assert_eq!(items[0].remedy, Some(cockpit_core::remedy::Remedy::LinkRepository { repo: "acme/api".into() }));
        repos.follow("acme/api", Some(dir.path())).unwrap();
        assert!(no_repo_items(&db, &workflows).unwrap().is_empty());
    }
}
