//! Sessions waiting on a pull request's CI checks (the MCP tool `watch_checks`) hear how they finished. The agents
//! crate holds the watches and wakes sessions; the ops crate's GitHub sync knows each pull request's checks. Feature
//! crates never call each other, so this pass, run after every GitHub poll (`background.rs`), bridges the two.
use crate::agents::Agents;
use cockpit_agents::check_watch::CheckWatchService;
use cockpit_agents::service::AgentService;
use cockpit_core::Db;
use cockpit_ops::work_items::WorkItemService;
use tauri::{AppHandle, Manager};

/// One pass on the background thread (`background.rs`).
pub fn settle_now(app: &AppHandle, db: &Db) -> anyhow::Result<()> {
    let agents = app.state::<Agents>().inner().clone();
    tauri::async_runtime::block_on(settle(&agents, db))
}

/// Tells every session whose watched checks finished (or whose pull request closed, merged or is not followed)
/// once, and forgets those watches; the others wait for the next poll. A watch that fails is logged, the rest go on.
pub async fn settle(agents: &AgentService, db: &Db) -> anyhow::Result<()> {
    let items = WorkItemService::new(db);
    for watch in CheckWatchService::new(db).list()? {
        let told = async {
            match items.checks_outcome(&watch.repo, watch.number, &watch.created_at)?.news(&watch.url) {
                Some(news) => agents.settle_check_watch(&watch, &news).await,
                None => Ok(()),
            }
        };
        if let Err(e) = told.await {
            db.log_error("app.check_watches", &format!("{} waiting on {}: {e:#}", watch.session_id, watch.url));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_core::next_turn::{NextTurnService, NoteKind};
    use cockpit_core::sessions::{SessionSeen, SessionService};
    use cockpit_core::types::{Harness, SessionOrigin, SessionState};
    use cockpit_ops::repos::RepoService;
    use std::sync::Arc;

    /// A finished check run tells the waiting session once; running checks tell nothing; a merged pull request
    /// ends the wait. The session here is not open, so the news waits in its next-turn note.
    #[tokio::test]
    async fn finished_checks_tell_the_waiting_session_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cockpit.db")).unwrap();
        cockpit_agents::init(&db).unwrap();
        cockpit_ops::init(&db).unwrap();
        let agents = AgentService::new(db.clone(), Arc::new(cockpit_ops::work_items::ProjectHost::new(db.clone())), None, vec![]);
        SessionService::new(&db).seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Done, cwd: None, transcript_path: None }).unwrap();
        let conn = db.conn().unwrap();
        conn.execute("INSERT INTO github_repos (repo, first_synced_at) VALUES ('acme/web', '2026-01-01T00:00:00Z')", []).unwrap();
        for (id, number) in [("pr7", 7), ("pr8", 8)] {
            conn.execute(
                "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, role, created_at, updated_at) VALUES (?1, 'github', 'pr', 'T', ?2, 'acme/web', ?3, 'open', 'open', 'author', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                rusqlite::params![id, format!("https://github.com/acme/web/pull/{number}"), number],
            )
            .unwrap();
        }
        conn.execute("INSERT INTO pr_checks (work_item_id, check_id, name, status, conclusion, outcome, failed) VALUES ('pr7', 1, 'test', 'completed', 'failure', 'failed', 1), ('pr7', 2, 'lint', 'in_progress', '', 'running', 0)", []).unwrap();
        let watches = CheckWatchService::new(&db);
        watches.watch("s1", "https://github.com/acme/web/pull/7").unwrap();
        watches.watch("s1", "https://github.com/acme/web/pull/8").unwrap();
        // A sync that started after the watches (the poll's).
        RepoService::new(&db).record_sync("acme/web", "2999-01-01T00:00:00Z", None).unwrap();
        let notes = || NextTurnService::new(&db).pending("s1").unwrap().into_iter().map(|(_, kind, text)| (kind, text)).collect::<Vec<_>>();

        settle(&agents, &db).await.unwrap();
        assert!(notes().is_empty(), "lint still runs; #8 has no check yet");
        assert_eq!(watches.list().unwrap().len(), 2);

        conn.execute("UPDATE pr_checks SET status = 'completed', conclusion = 'success', outcome = 'passed' WHERE name = 'lint'", []).unwrap();
        conn.execute("UPDATE work_items SET upstream_state = 'merged' WHERE id = 'pr8'", []).unwrap();
        settle(&agents, &db).await.unwrap();
        settle(&agents, &db).await.unwrap();
        assert_eq!(
            notes(),
            [
                (NoteKind::Notice, "The CI checks of https://github.com/acme/web/pull/7 finished: 1 of 2 failed: test; 1 passed.".to_owned()),
                (NoteKind::Notice, "https://github.com/acme/web/pull/8 was merged; its checks are no longer watched.".to_owned()),
            ]
        );
        assert!(watches.list().unwrap().is_empty());
    }
}
