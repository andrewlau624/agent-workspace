use super::store::WorkItemStore;
use super::types::{Check, WorkItem, WorkItemKind, WorkItemStatus};
use crate::config::Config;
use crate::workspaces::{CreateWorktree, Workspace, WorkspaceService};
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::sessions::SessionService;
use cockpit_core::types::WorkItemSource;
use cockpit_core::Db;
use std::path::PathBuf;

pub struct WorkItemService<'a> {
    db: &'a Db,
    store: WorkItemStore<'a>,
}

impl<'a> WorkItemService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db, store: WorkItemStore { db } }
    }

    /// Most recently updated first, without the archived ones.
    pub fn list(&self) -> Result<Vec<WorkItem>> {
        self.store.list(false)
    }

    pub fn list_archived(&self) -> Result<Vec<WorkItem>> {
        self.store.list(true)
    }

    /// The item itself when it is a pull request, plus the pull requests opened from its sessions' or worktrees' branches.
    pub fn pull_requests(&self, id: &str) -> Result<Vec<WorkItem>> {
        self.store.pull_requests(id)
    }

    /// A manual item with no session yet.
    pub fn create(&self, title: &str) -> Result<WorkItem> {
        let title = title.trim();
        ensure!(!title.is_empty(), "a work item needs a title");
        let now = cockpit_core::now();
        let item = WorkItem { id: cockpit_core::new_id(), source: WorkItemSource::Manual, kind: None, title: title.to_owned(), url: None, repo: None, number: None, status: WorkItemStatus::Open, created_at: now.clone(), updated_at: now };
        self.store.insert(&item)?;
        Ok(item)
    }

    /// Deletes the item with its canvas and artifact rows; its sessions stay, unlinked.
    pub fn remove(&self, id: &str) -> Result<()> {
        self.store.remove(id)
    }

    pub fn get(&self, id: &str) -> Result<Option<WorkItem>> {
        self.store.get(id)
    }

    /// The CI checks of a pull request, each with its latest conclusion. Empty until GitHub sync has seen a run.
    pub fn checks(&self, id: &str) -> Result<Vec<Check>> {
        self.store.checks(id)
    }

    /// Turns a plain session into a manual work item and links the session to it.
    pub fn promote(&self, session_id: &str, title: &str) -> Result<WorkItem> {
        let title = title.trim();
        ensure!(!title.is_empty(), "a work item needs a title");
        let sessions = SessionService::new(self.db);
        let session = sessions.get(session_id)?.with_context(|| format!("no session {session_id}"))?;
        if let Some(existing) = &session.work_item_id {
            bail!("session {session_id} already belongs to work item {existing}");
        }
        let now = cockpit_core::now();
        let item = WorkItem {
            id: cockpit_core::new_id(),
            source: WorkItemSource::Manual,
            kind: None,
            title: title.to_owned(),
            url: None,
            repo: session.repo,
            number: None,
            status: WorkItemStatus::Open,
            created_at: now.clone(),
            updated_at: now,
        };
        self.store.insert(&item)?;
        if let Err(e) = sessions.set_field(session_id, "work_item_id", Some(&item.id)) {
            // No orphan item when the link could not be made.
            self.store.delete(&item.id)?;
            return Err(e);
        }
        Ok(item)
    }

    /// Creates the item's worktree, or returns the one it already has.
    /// The clone is `repo_path`, else the one `[workspaces.repos]` maps the item's repo to.
    /// A pull request is checked out on its head branch (`branch`, else the one GitHub events
    /// reported); anything else gets a branch named after the item.
    pub fn create_worktree(&self, config: &Config, id: &str, repo_path: Option<PathBuf>, branch: Option<String>) -> Result<Workspace> {
        let item = self.store.get(id)?.with_context(|| format!("no work item {id}"))?;
        let repo_path = match (repo_path, &item.repo) {
            (Some(path), _) => path,
            (None, Some(repo)) => config.repo_path(repo).with_context(|| format!("no local clone configured for {0}; add `\"{0}\" = \"/path/to/clone\"` under [workspaces.repos] in {1}", repo, Config::path().display()))?,
            (None, None) => bail!("work item {id} has no repo; say which clone to branch from"),
        };
        let branch = match (branch, item.kind) {
            (Some(branch), _) => Some(branch),
            (None, Some(WorkItemKind::Pr)) => Some(self.store.head_ref(id)?.with_context(|| format!("the head branch of pull request `{}` is not known yet (no GitHub event names it); pass the branch", item.title))?),
            (None, _) => None,
        };
        let fetch = item.source == WorkItemSource::Github;
        WorkspaceService::new(self.db, config.worktree_root()).create(&CreateWorktree { repo_path, work_item_id: Some(item.id), branch, base: None, fetch })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::workspaces::service::tests::temp_repo;
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{Harness, SessionOrigin, SessionState};

    #[test]
    fn promotes_a_session_and_gives_the_item_a_worktree() {
        let (dir, db) = test_db();
        let svc = WorkItemService::new(&db);
        let sessions = SessionService::new(&db);
        sessions.seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();

        assert!(svc.promote("s1", "  ").is_err());
        assert!(svc.promote("missing", "x").is_err());
        let item = svc.promote("s1", " Tidy the importer ").unwrap();
        assert_eq!((item.source, item.kind, item.title.as_str(), item.status), (WorkItemSource::Manual, None, "Tidy the importer", WorkItemStatus::Open));
        assert_eq!(sessions.get("s1").unwrap().unwrap().work_item_id.as_deref(), Some(item.id.as_str()));
        assert!(format!("{:#}", svc.promote("s1", "again").unwrap_err()).contains("already belongs"));
        assert_eq!(svc.list().unwrap(), vec![item.clone()]);

        let mut config = Config::default();
        config.workspaces.root = Some(dir.path().join("wt").to_string_lossy().into_owned());
        assert!(format!("{:#}", svc.create_worktree(&config, &item.id, None, None).unwrap_err()).contains("has no repo"));
        let repo = temp_repo(dir.path());
        let ws = svc.create_worktree(&config, &item.id, Some(repo.clone()), None).unwrap();
        assert_eq!((ws.branch.as_deref(), ws.work_item_id.as_deref()), (Some("cockpit/tidy-the-importer"), Some(item.id.as_str())));
        // Asking again returns the same worktree.
        assert_eq!(svc.create_worktree(&config, &item.id, Some(repo), None).unwrap().id, ws.id);
    }

    #[test]
    fn a_pull_request_needs_its_head_branch() {
        let (dir, db) = test_db();
        let svc = WorkItemService::new(&db);
        let now = cockpit_core::now();
        let pr = WorkItem { id: "pr1".into(), source: WorkItemSource::Manual, kind: Some(WorkItemKind::Pr), title: "Add CI".into(), url: None, repo: None, number: Some(7), status: WorkItemStatus::Open, created_at: now.clone(), updated_at: now.clone() };
        svc.store.insert(&pr).unwrap();
        let mut config = Config::default();
        config.workspaces.root = Some(dir.path().join("wt").to_string_lossy().into_owned());
        let repo = temp_repo(dir.path());
        assert!(format!("{:#}", svc.create_worktree(&config, "pr1", Some(repo.clone()), None).unwrap_err()).contains("head branch"));
        db.conn().unwrap().execute("INSERT INTO github_events (key, kind, repo, number, work_item_id, payload, occurred_at, created_at) VALUES ('k', 'pr_review', 'o/n', 7, 'pr1', '{\"head_ref\":\"feat/ci\"}', ?1, ?1)", [&now]).unwrap();
        assert_eq!(svc.create_worktree(&config, "pr1", Some(repo), None).unwrap().branch.as_deref(), Some("feat/ci"));

        // Checks: the latest conclusion of each check name, and nothing from other items.
        assert!(svc.checks("pr1").unwrap().is_empty());
        let event = |key: &str, kind: &str, item: &str, name: &str, conclusion: &str| {
            let payload = serde_json::json!({ "check_name": name, "conclusion": conclusion }).to_string();
            db.conn().unwrap().execute("INSERT INTO github_events (key, kind, repo, number, work_item_id, url, payload, occurred_at, created_at) VALUES (?1, ?2, 'o/n', 7, ?3, 'https://x/run', ?4, ?5, ?5)", rusqlite::params![key, kind, item, payload, now]).unwrap();
        };
        event("c1", "ci_failed", "pr1", "test", "failure");
        event("c2", "ci_completed", "pr1", "lint", "success");
        event("c3", "ci_completed", "pr1", "test", "success");
        event("c4", "ci_failed", "other", "test", "failure");
        let checks = svc.checks("pr1").unwrap();
        assert_eq!(checks.iter().map(|c| (c.name.as_str(), c.conclusion.as_str())).collect::<Vec<_>>(), [("lint", "success"), ("test", "success")]);
        assert_eq!(checks[0].url.as_deref(), Some("https://x/run"));
    }

    #[test]
    fn items_can_be_archived_matched_to_pull_requests_and_removed() {
        use cockpit_core::archive::{Archivable, ArchiveService};
        let (_dir, db) = test_db();
        let svc = WorkItemService::new(&db);
        let sessions = SessionService::new(&db);
        assert!(svc.create(" ").is_err());
        let item = svc.create("Keyset pagination").unwrap();
        sessions.seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        sessions.set_field("s1", "work_item_id", Some(&item.id)).unwrap();

        // A pull request belongs to the item once a session of the item works on its head branch.
        let now = cockpit_core::now();
        let pr = |id: &str, n: i64| WorkItem { id: id.into(), source: WorkItemSource::Github, kind: Some(WorkItemKind::Pr), title: id.into(), url: None, repo: Some("o/n".into()), number: Some(n), status: WorkItemStatus::Open, created_at: now.clone(), updated_at: now.clone() };
        for (id, n, head) in [("pr-ours", 7, "feat/keyset"), ("pr-other", 8, "feat/else")] {
            svc.store.insert(&pr(id, n)).unwrap();
            db.conn().unwrap().execute("INSERT INTO github_events (key, kind, repo, number, work_item_id, payload, occurred_at, created_at) VALUES (?1, 'pr_review', 'o/n', ?2, ?1, ?3, ?4, ?4)", rusqlite::params![id, n, serde_json::json!({ "head_ref": head }).to_string(), now]).unwrap();
        }
        let prs = |id: &str| svc.pull_requests(id).unwrap().into_iter().map(|p| p.id).collect::<Vec<_>>();
        assert!(prs(&item.id).is_empty());
        sessions.set_field("s1", "branch", Some("feat/keyset")).unwrap();
        assert_eq!(prs(&item.id), ["pr-ours"]);
        assert_eq!(prs("pr-other"), ["pr-other"], "a pull request item lists itself");

        let archive = ArchiveService::new(&db);
        archive.archive(Archivable::WorkItem, &item.id).unwrap();
        assert!(!svc.list().unwrap().contains(&item));
        assert_eq!(svc.list_archived().unwrap(), vec![item.clone()]);
        archive.unarchive(Archivable::WorkItem, &item.id).unwrap();
        assert!(svc.list().unwrap().contains(&item) && svc.list_archived().unwrap().is_empty());

        db.conn().unwrap().execute("INSERT INTO artifacts (id, work_item_id, title, kind, path, created_at) VALUES ('a1', ?1, 'Flow', 'markdown', '/x.md', ?2)", [&item.id, &now]).unwrap();
        cockpit_core::canvas::CanvasService::new(&db).load(&item.id).unwrap();
        svc.remove(&item.id).unwrap();
        assert!(svc.get(&item.id).unwrap().is_none() && svc.remove(&item.id).is_err());
        assert_eq!(sessions.get("s1").unwrap().unwrap().work_item_id, None, "the session outlives the item");
        let left: i64 = db.conn().unwrap().query_row("SELECT (SELECT COUNT(*) FROM artifacts) + (SELECT COUNT(*) FROM canvas_nodes)", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
