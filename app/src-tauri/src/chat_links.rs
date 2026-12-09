//! Ties chats to the pull requests they opened or pushed to. Most chats start in a scratch folder and `cd` into a clone,
//! so their folder never finds their PRs; their transcript's `pr-link` records do (the agents crate keeps them,
//! `cockpit_agents::session_pr`). Feature crates never call each other, so this bridge hands those links to the ops
//! crate: a session's pull requests include them, and each linked PR's repo is followed (polled, its clone found among
//! the folders the app knows) so the automations get its events without the user linking it by hand.
use cockpit_agents::claude::transcript::default_projects_root;
use cockpit_agents::session_pr::SessionPrService;
use cockpit_core::refs::Ref;
use cockpit_core::sessions::SessionService;
use cockpit_core::Db;
use cockpit_ops::places::{PlaceService, SessionPullRequests};
use cockpit_ops::project_sources::{ProjectSources, SessionTicket};
use cockpit_ops::repos::RepoService;
use cockpit_ops::reviews::Gh;
use cockpit_ops::work_items::WorkItem;
use cockpit_ops::workflows::CliAgentRunner;
use crate::types::CmdError;
use tauri::State;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// How many of the most recently updated sessions lend their folders to the search for a clone.
const CLONE_SEARCH_SESSIONS: u32 = 300;
/// How many of the most recently updated chats outside projects a ticket pass looks at.
const TICKET_SESSIONS: u32 = 50;

/// One pass on the background thread, before the GitHub poll (`background.rs`): reads new `pr-link` records, then
/// follows their repos.
pub fn refresh(db: &Db) -> anyhow::Result<()> {
    SessionPrService::new(db).scan(&default_projects_root())?;
    follow_linked_repos(db, &cockpit_core::paths::scratch())
}

/// The session's pull requests (`PlaceService::pull_requests`), with the ones its transcript links to.
pub fn session_pull_requests(db: &Db, session_id: &str) -> anyhow::Result<Vec<WorkItem>> {
    let linked = SessionPrService::new(db).of_session(session_id)?.into_iter().map(|l| Ref::GithubPr { repo: l.repo, number: l.number }).collect::<Vec<_>>();
    PlaceService::new(db, cockpit_core::paths::scratch()).pull_requests(session_id, &linked)
}

/// `session_pull_requests` of many sessions at once.
pub fn sessions_pull_requests(db: &Db, session_ids: &[String]) -> anyhow::Result<Vec<SessionPullRequests>> {
    let mut linked: HashMap<String, Vec<Ref>> = HashMap::new();
    for link in SessionPrService::new(db).list()? {
        linked.entry(link.session_id).or_default().push(Ref::GithubPr { repo: link.repo, number: link.number });
    }
    PlaceService::new(db, cockpit_core::paths::scratch()).pull_requests_by_session(session_ids, &linked)
}

/// The Linear tickets of the recent chats outside projects (`ProjectSources::chat_tickets`), on the background thread
/// every few minutes (`background.rs`): each new identifier costs one connector read. A chat that fails is logged.
pub fn find_tickets(db: &Db) -> anyhow::Result<()> {
    let runner = CliAgentRunner;
    let sources = ProjectSources::new(db, &runner, Gh::default());
    let prs = SessionPrService::new(db);
    for session in SessionService::new(db).list(None, TICKET_SESSIONS)?.into_iter().filter(|s| s.work_item_id.is_none()) {
        let linked = prs.of_session(&session.id)?.into_iter().map(|l| Ref::GithubPr { repo: l.repo, number: l.number }).collect::<Vec<_>>();
        if let Err(e) = sources.chat_tickets(&session.id, &linked) {
            db.log_error("app.chat_links.tickets", &format!("{}: {e:#}", session.id));
        }
    }
    Ok(())
}

/// The Linear tickets found for these chats outside projects (`find_tickets`).
#[tauri::command]
pub async fn sessions_tickets(db: State<'_, Db>, session_ids: Vec<String>) -> Result<Vec<SessionTicket>, CmdError> {
    let db = db.inner().clone();
    crate::ops::blocking(move || ProjectSources::new(&db, &CliAgentRunner, Gh::default()).tickets_of(&session_ids)).await
}

/// Follows the repo of every linked pull request (`RepoService::follow`: one the user unlinked stays unlinked). A repo
/// with no clone yet gets one found among the known folders: the places of the chats that link to it (their folders,
/// worktrees and child sessions'), the folders of recent sessions outside the scratch folder, and the linked repos'.
pub fn follow_linked_repos(db: &Db, scratch: &Path) -> anyhow::Result<()> {
    let repos = RepoService::new(db);
    let mut sessions_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for link in SessionPrService::new(db).list()? {
        sessions_of.entry(link.repo).or_default().push(link.session_id);
    }
    let mut known: Option<Vec<PathBuf>> = None;
    for (repo, linking) in sessions_of {
        if repos.was_unlinked(&repo)? || repos.path(&repo)?.is_some() {
            continue;
        }
        let places = PlaceService::new(db, scratch.to_path_buf());
        let mut folders = vec![];
        for session_id in &linking {
            if SessionService::new(db).get(session_id)?.is_some() {
                folders.extend(places.for_session(session_id)?.into_iter().map(|p| PathBuf::from(p.path)));
            }
        }
        if known.is_none() {
            known = Some(known_folders(db, scratch)?);
        }
        folders.extend(known.iter().flatten().cloned());
        let clone = repos.find_clone(&repo, &folders)?;
        repos.follow(&repo, clone.as_deref())?;
    }
    Ok(())
}

/// The folders of recent sessions outside the scratch folder, and the linked repos' clones; each once.
fn known_folders(db: &Db, scratch: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let scratch = scratch.canonicalize().unwrap_or_else(|_| scratch.to_path_buf());
    let mut out: Vec<PathBuf> = vec![];
    let cwds = SessionService::new(db).list(None, CLONE_SEARCH_SESSIONS)?.into_iter().filter_map(|s| s.cwd).map(PathBuf::from);
    let clones = RepoService::new(db).list()?.into_iter().filter_map(|r| r.path).map(PathBuf::from);
    for folder in cwds.chain(clones) {
        let real = folder.canonicalize().unwrap_or(folder);
        if !real.starts_with(&scratch) && !out.contains(&real) {
            out.push(real);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{Harness, SessionOrigin, SessionState};
    use cockpit_ops::config::Config;
    use cockpit_ops::exec;
    use cockpit_ops::github::store::GithubStore;
    use cockpit_ops::github::types::NewGithubEvent;
    use cockpit_ops::github::GithubEventKind;
    use cockpit_ops::workflows::{FakeAgentRunner, RunStatus, WorkflowService};
    use std::process::Command;

    fn git(cwd: &Path, args: &[&str]) -> String {
        exec::run_ok(Command::new("git").arg("-C").arg(cwd).args(args)).unwrap()
    }

    fn session(db: &Db, id: &str, cwd: &Path, transcript: Option<&Path>) {
        std::fs::create_dir_all(cwd).unwrap();
        let transcript = transcript.map(|t| t.to_string_lossy().into_owned());
        SessionService::new(db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Done, cwd: Some(&cwd.to_string_lossy()), transcript_path: transcript.as_deref() }).unwrap();
    }

    /// A chat with no project, started in a scratch folder, opens a pull request in a clone it `cd`'d into. Its repo is
    /// followed with that clone, the PR is the chat's, and a CI failure on it reaches ci-fix's worktree.
    #[test]
    fn a_ci_failure_on_a_chats_pull_request_reaches_ci_fix_in_the_prs_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cockpit.db")).unwrap();
        cockpit_agents::init(&db).unwrap();
        cockpit_ops::init(&db).unwrap();
        // The "GitHub" origin is a local repo whose path reads as github.com/acme/web, so fetches work offline.
        let origin = dir.path().join("github.com").join("acme").join("web");
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        git(&origin, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        git(&origin, &["branch", "fix-ci"]);
        let clone = dir.path().join("code").join("web");
        exec::run_ok(Command::new("git").args(["clone", "-q"]).arg(&origin).arg(&clone)).unwrap();

        let scratch = dir.path().join("scratch");
        let transcript = dir.path().join("projects").join("chat.jsonl");
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{\"type\":\"pr-link\",\"sessionId\":\"chat\",\"prNumber\":5,\"prUrl\":\"https://github.com/acme/web/pull/5\",\"prRepository\":\"acme/web\",\"timestamp\":\"2026-03-01T10:00:00Z\"}\n").unwrap();
        session(&db, "chat", &scratch.join("chat"), Some(&transcript));
        // Another session once ran in the clone: that is how its folder is known.
        session(&db, "earlier", &clone, None);
        // A repo the user unlinked is not followed again.
        RepoService::new(&db).follow("acme/old", None).unwrap();
        RepoService::new(&db).remove("acme/old").unwrap();
        SessionPrService::new(&db).record("chat", "https://github.com/acme/old/pull/1", None).unwrap();

        SessionPrService::new(&db).scan(&dir.path().join("projects")).unwrap();
        follow_linked_repos(&db, &scratch).unwrap();
        let repos = RepoService::new(&db);
        assert_eq!(repos.path("acme/web").unwrap(), Some(clone.canonicalize().unwrap()));
        assert!(repos.get("acme/old").unwrap().is_none());

        // The sync tracks the user's PR and records the failed check as an event on it.
        let conn = db.conn().unwrap();
        conn.execute(
            "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, role, head_ref, head_repo, created_at, updated_at) VALUES ('pr5', 'github', 'pr', 'Fix CI', 'https://github.com/acme/web/pull/5', 'acme/web', 5, 'open', 'open', 'author', 'fix-ci', 'acme/web', ?1, ?1)",
            [cockpit_core::now()],
        )
        .unwrap();
        assert_eq!(session_pull_requests(&db, "chat").unwrap().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["pr5"]);
        assert_eq!(sessions_pull_requests(&db, &["chat".into()]).unwrap()[0].pull_request_ids, ["pr5"]);
        let workflows = dir.path().join("workflows");
        std::fs::create_dir_all(&workflows).unwrap();
        std::fs::write(workflows.join("ci-fix.yaml"), "name: ci-fix\ntrigger: { github: ci_failed }\nworkspace: item_worktree\ncheckin: never\nprompt: Fix {{pr.url}}\n").unwrap();
        let mut config = Config::default();
        config.workspaces.root = Some(dir.path().join("wt").to_string_lossy().into_owned());
        let runner = FakeAgentRunner::default();
        let svc = WorkflowService::new(&db, workflows, config, &runner);
        // The automation starts watching events before the failure (its cursor starts at the newest event).
        assert!(svc.tick(&chrono::Utc::now()).unwrap().runs.is_empty());
        let events = GithubStore { db: &db };
        events
            .insert_event(&NewGithubEvent {
                key: "check:acme/web:1".into(), kind: GithubEventKind::CiFailed, repo: "acme/web".into(), number: Some(5), work_item_id: Some("pr5".into()),
                url: Some("https://github.com/acme/web/pull/5".into()), author: None, title: "Fix CI".into(), body: "test failed".into(),
                payload: serde_json::json!({ "item_url": "https://github.com/acme/web/pull/5", "head_ref": "fix-ci" }), occurred_at: cockpit_core::now(),
            })
            .unwrap();
        let event_id = events.max_event_id().unwrap();

        // The scheduler matches the event (kind and repo) and runs ci-fix in the PR's own worktree, cut from the clone found.
        let report = svc.tick(&chrono::Utc::now()).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let [run] = &report.runs[..] else { panic!("one run: {:?}", report.runs) };
        assert_eq!(run.event_id, Some(event_id));

        assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
        let cwd = PathBuf::from(run.cwd.clone().unwrap());
        assert_eq!(git(&cwd, &["rev-parse", "--abbrev-ref", "HEAD"]), "fix-ci");
        assert_eq!(git(&cwd, &["rev-parse", "--path-format=absolute", "--git-common-dir"]), clone.canonicalize().unwrap().join(".git").to_string_lossy());
        assert_eq!(run.work_item_id.as_deref(), Some("pr5"), "the PR is its own project");
    }
}
