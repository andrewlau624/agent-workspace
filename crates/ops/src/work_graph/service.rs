//! How tickets, pull requests, chats and projects group on Home: every tracked pull request and issue has exactly one
//! home row, decided by typed relations in a fixed order (`HomeRule`); everything else it touches is a reference, never a
//! merge (a chat that touched 20 PRs in 4 repos must not fuse them all into one blob). Tickets never decide a home: they
//! show on each row whose project or chat holds them. Computed on read, not stored.
use super::types::{HomeRule, ItemHome, RowKey, RowTicket, WorkRows};
use crate::places::service::PlaceService;
use crate::project_sources::store as tickets;
use crate::work_items::store::WorkItemStore;
use crate::work_items::{ResourceKind, WorkItem, WorkItemKind};
use anyhow::{bail, Context, Result};
use cockpit_core::refs::{self, Ref};
use cockpit_core::session_links::SessionLinkService;
use cockpit_core::sessions::SessionService;
use cockpit_core::types::{SessionOrigin, WorkItemSource};
use cockpit_core::Db;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;

/// How many of the most recently updated sessions are asked which branch their own folder has checked out (rule 3).
pub(super) const OWN_PLACE_SESSIONS: u32 = 300;
/// Sessions nest (a child's child); deeper than this is a loop in the data.
const MAX_DEPTH: usize = 32;

pub struct WorkGraphService<'a> {
    pub(super) db: &'a Db,
    pub(super) places: PlaceService<'a>,
    /// Session → its home row (`None`: a workflow run's session with nowhere to go), for the life of the service.
    session_homes: RefCell<HashMap<String, Option<RowKey>>>,
    /// Pull request id → the session whose own folder has its head checked out off the default branch (rule 3).
    own_places: OnceCell<HashMap<String, String>>,
    /// The recent sessions whose own folder is on a branch off its repo's default one: (session, repo, branch), the
    /// earliest started first.
    own_branches: OnceCell<Vec<(String, String, String)>>,
}

impl<'a> WorkGraphService<'a> {
    pub fn new(db: &'a Db, scratch: PathBuf) -> Self {
        Self { db, places: PlaceService::new(db, scratch), session_homes: RefCell::default(), own_places: OnceCell::new(), own_branches: OnceCell::new() }
    }

    pub(super) fn store(&self) -> WorkItemStore<'a> {
        WorkItemStore { db: self.db }
    }

    /// A session's home row: its project; else its parent's home (a child, a fork); else itself. A workflow run's
    /// session is never a row of its own: with no project and no parent it has no home (`None`).
    pub fn session_home(&self, session_id: &str) -> Result<Option<RowKey>> {
        self.session_home_at(session_id, 0)
    }

    fn session_home_at(&self, session_id: &str, depth: usize) -> Result<Option<RowKey>> {
        if let Some(home) = self.session_homes.borrow().get(session_id) {
            return Ok(home.clone());
        }
        if depth > MAX_DEPTH {
            bail!("session {session_id} is nested more than {MAX_DEPTH} deep: its parents form a loop");
        }
        let sessions = SessionService::new(self.db);
        let session = sessions.get(session_id)?.with_context(|| format!("no session {session_id}"))?;
        let home = match (&session.work_item_id, sessions.parent_of(session_id)?) {
            (Some(item), _) => Some(RowKey::item(&self.store().project_of(item)?)),
            (None, Some(parent)) => self.session_home_at(&parent, depth + 1)?,
            (None, None) if session.origin == SessionOrigin::Workflow => None,
            (None, None) => Some(RowKey::session(session_id)),
        };
        self.session_homes.borrow_mut().insert(session_id.to_owned(), home.clone());
        Ok(home)
    }

    /// The home row of a tracked pull request or issue, and the rule that decided it.
    pub fn home(&self, work_item_id: &str) -> Result<(RowKey, HomeRule)> {
        let item = self.store().get(work_item_id)?.with_context(|| format!("no work item {work_item_id}"))?;
        self.home_of(&item, 0)
    }

    pub(super) fn home_of(&self, item: &WorkItem, depth: usize) -> Result<(RowKey, HomeRule)> {
        let store = self.store();
        // 1. Attached to a project.
        let project = store.project_of(&item.id)?;
        if project != item.id {
            return Ok((RowKey::item(&project), HomeRule::Member));
        }
        if item.kind == Some(WorkItemKind::Pr) {
            let (Some(repo), Some(number)) = (item.repo.as_deref(), item.number) else { return Ok((RowKey::item(&item.id), HomeRule::Itself)) };
            // 2. The first chat that acted on it (record timestamps, so a fork's copied lines do not win).
            for link in SessionLinkService::new(self.db).of_pull_request(repo, number)? {
                if let Some(home) = self.session_home(&link.session_id)? {
                    return Ok((home, HomeRule::SessionLink));
                }
            }
            // 3. Its head checked out in a chat's own folder, off the default branch.
            if let Some(session) = self.own_places()?.get(&item.id) {
                if let Some(home) = self.session_home(session)? {
                    return Ok((home, HomeRule::OwnPlace));
                }
            }
            // 4. Stacked on a tracked pull request of the same repo: that one's home.
            if let Some(base) = item.base_ref.as_deref().filter(|b| !b.is_empty()) {
                if depth > MAX_DEPTH {
                    bail!("{} is stacked more than {MAX_DEPTH} deep: its bases form a loop", item.id);
                }
                if let Some(under) = store.pull_requests_from(repo, base)?.into_iter().find(|p| p.repo.as_deref() == Some(repo) && p.id != item.id) {
                    let (home, _) = self.home_of(&under, depth + 1)?;
                    return Ok((home, HomeRule::Stack));
                }
            }
        }
        Ok((RowKey::item(&item.id), HomeRule::Itself))
    }

    /// Pull request → the earliest-started recent session whose own folder (not a sibling worktree) has its head branch
    /// checked out, when that is not the repo's default branch.
    fn own_places(&self) -> Result<&HashMap<String, String>> {
        if let Some(map) = self.own_places.get() {
            return Ok(map);
        }
        let store = self.store();
        let mut map = HashMap::new();
        for (session, repo, branch) in self.own_branches()? {
            for pr in store.pull_requests_from(repo, branch)? {
                map.entry(pr.id).or_insert_with(|| session.clone());
            }
        }
        Ok(self.own_places.get_or_init(|| map))
    }

    /// The recent sessions whose own folder is on a feature branch: (session, repo, branch), the earliest started first.
    pub(super) fn own_branches(&self) -> Result<&[(String, String, String)]> {
        if let Some(found) = self.own_branches.get() {
            return Ok(found);
        }
        let mut sessions = SessionService::new(self.db).list(None, OWN_PLACE_SESSIONS)?;
        sessions.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.id.cmp(&b.id)));
        let mut found = vec![];
        for session in &sessions {
            if let Some((repo, branch)) = session.cwd.as_deref().map(|cwd| self.places.own_feature_branch(cwd)).transpose()?.flatten() {
                found.push((session.id.clone(), repo, branch));
            }
        }
        Ok(self.own_branches.get_or_init(|| found))
    }

    /// Every live tracked pull request's and issue's home, the other chats that touched it, and the rows' tickets.
    pub fn rows(&self) -> Result<WorkRows> {
        let store = self.store();
        let links = SessionLinkService::new(self.db);
        let items: Vec<WorkItem> = store.list(false)?;
        let mut out = WorkRows::default();
        for item in items.iter().filter(|i| i.source == WorkItemSource::Github) {
            let (home, rule) = self.home_of(item, 0)?;
            let mut also_touched = vec![];
            if let (Some(WorkItemKind::Pr), Some(repo), Some(number)) = (item.kind, item.repo.as_deref(), item.number) {
                for link in links.of_pull_request(repo, number)? {
                    if self.session_home(&link.session_id)?.is_some_and(|h| h != home) && !also_touched.contains(&link.session_id) {
                        also_touched.push(link.session_id);
                    }
                }
            }
            out.homes.push(ItemHome { work_item_id: item.id.clone(), home, rule, also_touched });
        }
        // Tickets: a project's Linear sources on its row; a chat's found tickets on the chat's row.
        for item in items.iter().filter(|i| i.parent_id.is_none()) {
            for resource in store.resources(&item.id)?.into_iter().filter(|r| r.kind == ResourceKind::Linear) {
                let identifier = match refs::parse(&resource.value) {
                    Some(Ref::Linear { identifier, .. }) => Some(identifier),
                    _ => None,
                };
                out.tickets.push(RowTicket { row: RowKey::item(&item.id), title: resource.label.clone().or(identifier.clone()).unwrap_or_else(|| resource.value.clone()), identifier, url: resource.value, state: resource.state });
            }
        }
        for ticket in tickets::found(self.db, None)? {
            let Some(row) = self.session_home(&ticket.session_id)? else { continue };
            if !out.tickets.iter().any(|t| t.row == row && t.url == ticket.url) {
                out.tickets.push(RowTicket { row, identifier: Some(ticket.identifier), url: ticket.url, title: ticket.title, state: ticket.state });
            }
        }
        Ok(out)
    }

    /// The pull requests and issues whose home is `row`.
    pub fn members(&self, row: &RowKey) -> Result<Vec<WorkItem>> {
        let store = self.store();
        let mut out = vec![];
        for home in self.rows()?.homes.into_iter().filter(|h| &h.home == row) {
            out.extend(store.get(&home.work_item_id)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::test_db;
    use crate::work_items::WorkItemService;
    use crate::workspaces::service::tests::temp_repo;
    use cockpit_core::session_links::LinkSource;
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{Harness, SessionState};
    use std::path::Path;
    use std::process::Command;

    pub(in crate::work_graph) fn session(db: &Db, id: &str, cwd: &Path, origin: SessionOrigin) {
        std::fs::create_dir_all(cwd).unwrap();
        SessionService::new(db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin, state: SessionState::Idle, cwd: cwd.to_str(), transcript_path: None }).unwrap();
    }

    pub(in crate::work_graph) fn pr(db: &Db, id: &str, repo: &str, number: i64, head: &str, base: &str) {
        db.conn().unwrap().execute(
            "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, role, head_ref, head_repo, base_ref, created_at, updated_at) VALUES (?1, 'github', 'pr', ?1, ?2, ?3, ?4, 'open', 'open', 'author', ?5, ?3, ?6, ?7, ?7)",
            rusqlite::params![id, format!("https://github.com/{repo}/pull/{number}"), repo, number, head, base, cockpit_core::now()],
        ).unwrap();
    }

    pub(in crate::work_graph) fn link(db: &Db, session: &str, repo: &str, number: i64, at: &str) {
        SessionLinkService::new(db).record(session, &format!("https://github.com/{repo}/pull/{number}"), LinkSource::Transcript, Some(at)).unwrap();
    }

    pub(in crate::work_graph) fn git(cwd: &Path, args: &[&str]) {
        crate::exec::run_ok(Command::new("git").arg("-C").arg(cwd).args(args)).unwrap();
    }

    #[test]
    fn each_pull_request_gets_one_home_by_the_first_rule_that_applies() {
        let (dir, db) = test_db();
        let scratch = dir.path().join("scratch");
        let graph = || WorkGraphService::new(&db, scratch.clone());
        let home = |id: &str| graph().home(id).unwrap();
        for (id, origin) in [("chat", SessionOrigin::Terminal), ("other", SessionOrigin::Terminal), ("kid", SessionOrigin::App), ("run", SessionOrigin::Workflow), ("in-project", SessionOrigin::App)] {
            session(&db, id, &scratch.join(id), origin);
        }
        SessionService::new(&db).set_field("kid", "parent_session_id", Some("chat")).unwrap();

        // A chat with pull requests in two repos: both home to the chat (real case: "Agent Speed Up", server + site).
        pr(&db, "server7164", "acme/server", 7164, "andrew/speed", "main");
        pr(&db, "site1091", "acme/site", 1091, "andrew/speed", "main");
        link(&db, "chat", "acme/server", 7164, "2026-03-01T10:00:00Z");
        link(&db, "chat", "acme/site", 1091, "2026-03-01T11:00:00Z");
        assert_eq!(home("server7164"), (RowKey::session("chat"), HomeRule::SessionLink));
        assert_eq!(home("site1091"), (RowKey::session("chat"), HomeRule::SessionLink));
        // Same branch name in two repos is not a stack: neither is on the other.

        // One pull request, two chats: the opener (earliest sighting) is home, the other only touched it.
        pr(&db, "server7169", "acme/server", 7169, "fix/x", "main");
        link(&db, "other", "acme/server", 7169, "2026-03-02T09:00:00Z");
        link(&db, "chat", "acme/server", 7169, "2026-03-02T10:00:00Z");
        assert_eq!(home("server7169"), (RowKey::session("other"), HomeRule::SessionLink));

        // A child's pull request homes to its parent's row.
        pr(&db, "kid1", "acme/server", 1, "kid/branch", "main");
        link(&db, "kid", "acme/server", 1, "2026-03-03T10:00:00Z");
        assert_eq!(home("kid1"), (RowKey::session("chat"), HomeRule::SessionLink));

        // A workflow run's session is never a row: its link does not count, so the next rule decides.
        pr(&db, "run1", "acme/server", 2, "bot/branch", "main");
        link(&db, "run", "acme/server", 2, "2026-03-03T10:00:00Z");
        assert_eq!(home("run1"), (RowKey::item("run1"), HomeRule::Itself));

        // A chat in a project: its pull requests home to the project.
        let project = WorkItemService::new(&db).create("Login").unwrap();
        SessionService::new(&db).set_work_item("in-project", Some(&project.id)).unwrap();
        pr(&db, "proj3", "acme/server", 3, "login", "main");
        link(&db, "in-project", "acme/server", 3, "2026-03-03T10:00:00Z");
        assert_eq!(home("proj3"), (RowKey::item(&project.id), HomeRule::SessionLink));

        // Stacked on a tracked pull request of the same repo: the base's home. The same base branch in another repo is not.
        pr(&db, "stacked", "acme/server", 4, "andrew/speed-2", "andrew/speed");
        assert_eq!(home("stacked"), (RowKey::session("chat"), HomeRule::Stack));
        pr(&db, "elsewhere", "acme/docs", 5, "andrew/speed-3", "andrew/speed");
        assert_eq!(home("elsewhere"), (RowKey::item("elsewhere"), HomeRule::Itself));

        // Explicit membership wins over a chat's link.
        WorkItemStore { db: &db }.attach(&project.id, "server7164", "https://github.com/acme/server/pull/7164").unwrap();
        assert_eq!(home("server7164"), (RowKey::item(&project.id), HomeRule::Member));
        assert_eq!(home("stacked"), (RowKey::item(&project.id), HomeRule::Stack), "a stack follows its base");

        // Rows: every tracked PR's home, the other chats that touched it, and the rows' tickets.
        crate::project_sources::store::put(&db, "chat", "ENG-12", Some(&crate::project_sources::LinearIssue { identifier: "ENG-12".into(), title: "Speed".into(), url: "https://linear.app/acme/issue/ENG-12".into(), state: None, updated_at: None, cycle: None })).unwrap();
        let rows = graph().rows().unwrap();
        let of = |id: &str| rows.homes.iter().find(|h| h.work_item_id == id).unwrap().clone();
        assert_eq!(of("server7169").also_touched, ["chat"]);
        assert!(of("site1091").also_touched.is_empty());
        assert_eq!(rows.tickets.iter().map(|t| (&t.row, t.identifier.as_deref())).collect::<Vec<_>>(), [(&RowKey::session("chat"), Some("ENG-12"))]);
        let members = graph().members(&RowKey::session("chat")).unwrap().into_iter().map(|w| w.id).collect::<Vec<_>>();
        assert_eq!(members, ["kid1", "site1091"]);
    }

    /// How long `rows` takes with ~300 recent chats in real git checkouts (6 repos, 4 worktrees each). Prints the numbers:
    /// `cargo test -p cockpit-ops --release rows_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn rows_timing() {
        let (dir, db) = test_db();
        let mut folders = vec![];
        for r in 0..6 {
            let root = dir.path().join(format!("r{r}"));
            std::fs::create_dir_all(&root).unwrap();
            let repo = temp_repo(&root);
            git(&repo, &["remote", "add", "origin", &format!("https://github.com/o/app{r}.git")]);
            git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
            folders.push(repo.clone());
            for w in 0..4 {
                let path = root.join(format!("w{w}"));
                git(&repo, &["worktree", "add", "-q", "-b", &format!("feat/{w}"), path.to_str().unwrap()]);
                std::fs::create_dir_all(path.join("src")).unwrap();
                folders.push(path.join("src"));
                folders.push(path);
                pr(&db, &format!("pr{r}-{w}"), &format!("o/app{r}"), (w + 1) as i64, &format!("feat/{w}"), "trunk");
            }
        }
        for n in 0..300 {
            let cwd = if n % 15 == 0 { dir.path().join("scratch").join(format!("s{n}")) } else { folders[n % folders.len()].clone() };
            session(&db, &format!("s{n:03}"), &cwd, SessionOrigin::Terminal);
        }
        let scratch = dir.path().join("scratch");
        for round in 0..4 {
            let started = std::time::Instant::now();
            let rows = WorkGraphService::new(&db, scratch.clone()).rows().unwrap();
            println!("rows round {round}: {:?} ({} homes, {} own-place)", started.elapsed(), rows.homes.len(), rows.homes.iter().filter(|h| h.rule == HomeRule::OwnPlace).count());
        }
    }

    #[test]
    fn a_head_branch_in_a_chats_own_folder_homes_there_but_not_a_sibling_worktree() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        git(&repo, &["remote", "add", "origin", "https://github.com/o/app.git"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        git(&repo, &["worktree", "add", "-q", "-b", "feat/a", a.to_str().unwrap()]);
        git(&repo, &["worktree", "add", "-q", "-b", "feat/b", b.to_str().unwrap()]);
        session(&db, "in-a", &a, SessionOrigin::Terminal);
        session(&db, "on-trunk", &repo, SessionOrigin::Terminal);
        pr(&db, "pa", "o/app", 1, "feat/a", "main");
        pr(&db, "pb", "o/app", 2, "feat/b", "main");
        pr(&db, "pt", "o/app", 3, "trunk", "release");
        let graph = WorkGraphService::new(&db, dir.path().join("scratch"));
        assert_eq!(graph.home("pa").unwrap(), (RowKey::session("in-a"), HomeRule::OwnPlace));
        assert_eq!(graph.home("pb").unwrap(), (RowKey::item("pb"), HomeRule::Itself), "a sibling worktree is not the chat's own folder");
        assert_eq!(graph.home("pt").unwrap(), (RowKey::item("pt"), HomeRule::Itself), "the default branch is no one's");
    }
}
