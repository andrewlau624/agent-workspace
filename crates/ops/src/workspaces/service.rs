use super::store::WorkspaceStore;
use super::types::{CreateWorktree, WorkItemRef, Workspace};
use crate::exec;
use crate::repo_setup::RepoSetupService;
use crate::workflows::store::RunStore;
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::sessions::{Session, SessionService};
use cockpit_core::types::{SessionOrigin, SessionState, WorkspaceKind};
use cockpit_core::Db;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// File at the repo root listing untracked files to copy into every new worktree
/// (idea: kbwo/ccmanager, MIT, https://github.com/kbwo/ccmanager).
pub const WORKTREE_INCLUDE: &str = ".worktreeinclude";
const NODE_MODULES: &str = "node_modules";

pub struct WorkspaceService<'a> {
    store: WorkspaceStore<'a>,
    root: PathBuf,
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    exec::run_ok(Command::new("git").arg("-C").arg(dir).args(args))
}

fn git_succeeds(dir: &Path, args: &[&str]) -> bool {
    exec::run(Command::new("git").arg("-C").arg(dir).args(args), None).is_ok_and(|o| o.success())
}

/// Lowercase words joined by `-`, at most 40 characters.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    out.trim_end_matches('-').to_owned()
}

pub fn branch_for(item: &WorkItemRef) -> String {
    let words = slug(&item.title);
    match item.number {
        Some(n) if words.is_empty() => format!("cockpit/{n}"),
        Some(n) => format!("cockpit/{n}-{words}"),
        None if words.is_empty() => format!("cockpit/{}", &item.id[..item.id.len().min(8)]),
        None => format!("cockpit/{words}"),
    }
}

/// `owner/name` from a GitHub remote URL (ssh or https).
pub fn repo_slug(remote_url: &str) -> Option<String> {
    let rest = remote_url.trim().split("github.com").nth(1)?;
    let rest = rest.trim_start_matches([':', '/']).trim_end_matches('/').trim_end_matches(".git");
    (rest.split('/').count() == 2).then(|| rest.to_owned())
}

/// The base a new branch starts from: origin's default branch, else `main`/`master`, else HEAD's branch.
pub fn detect_base(repo: &Path) -> Result<String> {
    if let Ok(head) = git(repo, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]) {
        return Ok(head);
    }
    for name in ["main", "master"] {
        if git_succeeds(repo, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{name}")]) {
            return Ok(name.to_owned());
        }
    }
    git(repo, &["symbolic-ref", "--short", "HEAD"]).context("cannot detect a base branch (detached HEAD and no main/master); pass one")
}

/// The patterns in `.worktreeinclude`, validated to stay inside the repo.
fn include_patterns(repo_root: &Path) -> Result<Vec<String>> {
    let file = repo_root.join(WORKTREE_INCLUDE);
    if !file.exists() {
        return Ok(vec![]);
    }
    let mut patterns = vec![];
    for line in std::fs::read_to_string(&file)?.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let escapes = Path::new(line).components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir));
        ensure!(!escapes, "{}: `{line}` must be a relative path inside the repo", file.display());
        patterns.push(line.trim_end_matches('/').to_owned());
    }
    Ok(patterns)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if meta.is_file() && !to.exists() {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(from, to).with_context(|| format!("copy {} to {}", from.display(), to.display()))?;
    }
    Ok(())
}

/// Copies `.worktreeinclude` matches and symlinks `node_modules` (idea: johannesjo/parallel-code,
/// MIT, https://github.com/johannesjo/parallel-code). Returns the repo-relative paths it placed.
pub fn provision(repo_root: &Path, worktree: &Path) -> Result<Vec<PathBuf>> {
    let mut placed = vec![];
    for pattern in include_patterns(repo_root)? {
        let full = repo_root.join(&pattern);
        let matches = glob::glob(&full.to_string_lossy()).with_context(|| format!("bad pattern `{pattern}` in {WORKTREE_INCLUDE}"))?;
        for source in matches {
            let source = source?;
            let rel = source.strip_prefix(repo_root)?.to_path_buf();
            copy_tree(&source, &worktree.join(&rel))?;
            placed.push(rel);
        }
    }
    let modules = repo_root.join(NODE_MODULES);
    let link = worktree.join(NODE_MODULES);
    if modules.is_dir() && std::fs::symlink_metadata(&link).is_err() {
        std::os::unix::fs::symlink(&modules, &link).with_context(|| format!("symlink {}", link.display()))?;
        placed.push(PathBuf::from(NODE_MODULES));
    }
    Ok(placed)
}

/// The main checkout a worktree belongs to, and its shared git dir.
fn main_checkout(worktree: &Path) -> Result<(PathBuf, PathBuf)> {
    let common = PathBuf::from(git(worktree, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?);
    let root = common.parent().context("git common dir has no parent")?.to_path_buf();
    Ok((root, common))
}

impl<'a> WorkspaceService<'a> {
    /// `root` is where worktrees live (`Config::worktree_root()`).
    pub fn new(db: &'a Db, root: PathBuf) -> Self {
        Self { store: WorkspaceStore { db }, root }
    }

    pub fn list(&self, work_item_id: Option<&str>) -> Result<Vec<Workspace>> {
        self.store.list(work_item_id)
    }

    pub fn get(&self, id_or_path: &str) -> Result<Option<Workspace>> {
        self.store.find(id_or_path)
    }

    /// The sessions the user has going in the worktree: started there or in it, not ended, not
    /// archived; automation runs' own sessions left out. Most recently active first. Two agents
    /// must not edit one worktree, so whatever else would work in it defers to these.
    pub fn live_sessions(&self, workspace: &Workspace) -> Result<Vec<Session>> {
        let ids: Vec<String> = {
            let conn = self.store.db.conn()?;
            let mut stmt = conn.prepare(
                "SELECT id FROM sessions WHERE (workspace_id = ?1 OR (?2 IS NOT NULL AND cwd = ?2)) AND origin <> ?3 AND state NOT IN (?4, ?5) AND archived_at IS NULL ORDER BY updated_at DESC, id",
            )?;
            let rows = stmt.query_map(rusqlite::params![workspace.id, workspace.path, SessionOrigin::Workflow, SessionState::Done, SessionState::Failed], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let sessions = SessionService::new(self.store.db);
        ids.iter().map(|id| sessions.get(id)?.with_context(|| format!("session {id} disappeared"))).collect()
    }

    /// Why the worktree must stay now, when a session (any origin) or an automation run is at work in it.
    pub fn in_use(&self, workspace: &Workspace) -> Result<Option<String>> {
        if let Some(session) = SessionService::new(self.store.db).active_in(&workspace.id, workspace.path.as_deref())?.into_iter().next() {
            return Ok(Some(format!("session \"{}\" ({}) is in it", session.title.as_deref().unwrap_or(&session.id), session.state)));
        }
        if let Some(run) = workspace.path.as_deref().map(|p| RunStore { db: self.store.db }.active_in(p)).transpose()?.and_then(|runs| runs.into_iter().next()) {
            return Ok(Some(format!("automation \"{}\" has a run ({}) in it", run.workflow, run.status)));
        }
        Ok(None)
    }

    /// What `Workspace::repo` holds for a clone: `owner/name` of its GitHub origin, else its directory name.
    pub fn repo_label(repo_root: &Path) -> String {
        git(repo_root, &["remote", "get-url", "origin"]).ok().and_then(|u| repo_slug(&u)).unwrap_or_else(|| repo_root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// Creates a worktree and records it, or returns the one the work item already has in this
    /// repo (a project that spans several repos has one worktree in each).
    pub fn create(&self, req: &CreateWorktree) -> Result<Workspace> {
        let item = match &req.work_item_id {
            Some(id) => Some(self.store.work_item(id)?.with_context(|| format!("no work item {id}"))?),
            None => None,
        };
        let repo_root = PathBuf::from(git(&req.repo_path, &["rev-parse", "--show-toplevel"]).with_context(|| format!("{} is not a git checkout", req.repo_path.display()))?);
        let repo = Self::repo_label(&repo_root);
        if let Some(item) = &item {
            if let Some(existing) = self.store.worktree_for_item_repo(&item.id, &repo)? {
                if existing.path.as_deref().is_some_and(|p| Path::new(p).is_dir()) {
                    return Ok(existing);
                }
                self.store.delete(&existing.id)?;
            }
        }
        let branch = match (&req.branch, &item) {
            (Some(b), _) => b.clone(),
            (None, Some(item)) => branch_for(item),
            (None, None) => bail!("a worktree needs a branch name or a work item to derive one from"),
        };
        if req.fetch {
            git(&repo_root, &["fetch", "origin", "--quiet"])?;
        }
        if let Some(number) = req.fetch_pull {
            // A fork's branch is not on origin; GitHub serves every pull request's head under pull/<n>/head.
            if !git_succeeds(&repo_root, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")]) && !git_succeeds(&repo_root, &["show-ref", "--verify", "--quiet", &format!("refs/remotes/origin/{branch}")]) {
                git(&repo_root, &["fetch", "origin", "--quiet", &format!("pull/{number}/head:{branch}")]).with_context(|| format!("fetch pull request #{number}"))?;
            }
        }
        // The branch is already checked out in a worktree of the user's (git refuses a second one): the work happens
        // there. It is recorded like ours, and `remove` leaves it in place, since only worktrees under `root` are ours.
        if let Some(theirs) = checkout_of(&repo_root, &branch)? {
            let workspace = Workspace {
                id: cockpit_core::new_id(),
                kind: WorkspaceKind::Worktree,
                path: Some(std::fs::canonicalize(&theirs)?.to_string_lossy().into_owned()),
                repo: Some(repo),
                branch: Some(branch),
                work_item_id: item.map(|i| i.id),
                created_at: cockpit_core::now(),
            };
            self.store.insert(&workspace)?;
            return Ok(workspace);
        }
        // Reject a bad include file before anything is created.
        include_patterns(&repo_root)?;
        let dir_name = repo_root.file_name().context("repo has no directory name")?;
        let path = self.root.join(dir_name).join(branch.replace('/', "-"));
        ensure!(!path.exists(), "{} already exists", path.display());
        let parent = path.parent().expect("worktree path has a parent");
        std::fs::create_dir_all(parent)?;
        let path_str = path.to_string_lossy().into_owned();
        let remote_ref = format!("origin/{branch}");
        let added = if git_succeeds(&repo_root, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")]) {
            git(&repo_root, &["worktree", "add", &path_str, &branch]).map(drop)
        } else if git_succeeds(&repo_root, &["show-ref", "--verify", "--quiet", &format!("refs/remotes/{remote_ref}")]) {
            git(&repo_root, &["worktree", "add", "--track", "-b", &branch, &path_str, &remote_ref]).map(drop)
        } else {
            let base = match &req.base {
                Some(b) => Ok(b.clone()),
                None => detect_base(&repo_root),
            };
            base.and_then(|base| git(&repo_root, &["worktree", "add", "--no-track", "-b", &branch, &path_str, &base]).map(drop).with_context(|| format!("create branch {branch} from {base}")))
        };
        if let Err(e) = added {
            // The repo's folder was made for this worktree: an empty one is not left behind.
            remove_if_empty(parent)?;
            return Err(e);
        }
        provision(&repo_root, &path)?;
        let workspace = Workspace {
            id: cockpit_core::new_id(),
            kind: WorkspaceKind::Worktree,
            path: Some(std::fs::canonicalize(&path)?.to_string_lossy().into_owned()),
            repo: Some(repo),
            branch: Some(branch),
            work_item_id: item.map(|i| i.id),
            created_at: cockpit_core::now(),
        };
        self.store.insert(&workspace)?;
        // The repo's setup recipe runs in the background (`RepoSetupService::run_pending`): a session can start now.
        RepoSetupService::new(self.store.db).queue(&workspace)?;
        Ok(workspace)
    }

    /// Changes in the worktree that removing it would lose, ignoring what `provision` placed.
    pub fn dirty_paths(&self, worktree: &Path) -> Result<Vec<String>> {
        let (main_root, _) = main_checkout(worktree)?;
        let mut placed: Vec<PathBuf> = include_patterns(&main_root)?.iter().flat_map(|p| glob::glob(&worktree.join(p).to_string_lossy()).into_iter().flatten().flatten()).filter_map(|p| p.strip_prefix(worktree).ok().map(Path::to_path_buf)).collect();
        placed.push(PathBuf::from(NODE_MODULES));
        // Not `git()`: trimming would eat the leading status column of the first line.
        let status = exec::run(Command::new("git").arg("-C").arg(worktree).args(["status", "--porcelain", "--untracked-files=all"]), None)?;
        ensure!(status.success(), "git status failed in {}: {}", worktree.display(), status.stderr.trim());
        Ok(status.stdout.lines().filter(|line| line.len() > 3).map(|line| line[3..].trim_matches('"').to_owned()).filter(|file| !placed.iter().any(|p| Path::new(file).starts_with(p))).collect())
    }

    /// Whether we made this worktree (it is under our root). One outside is the user's, picked up by `create`: never removed.
    pub fn is_ours(&self, workspace: &Workspace) -> Result<bool> {
        let Some(path) = workspace.path.as_deref() else { return Ok(false) };
        if !self.root.exists() {
            return Ok(false);
        }
        Ok(Path::new(path).starts_with(std::fs::canonicalize(&self.root)?))
    }

    /// Forgets a worktree of the user's that a project picked up; the folder stays.
    pub fn forget(&self, workspace: &Workspace) -> Result<()> {
        ensure!(!self.is_ours(workspace)?, "workspace {} is one of ours: remove it instead", workspace.id);
        self.store.delete(&workspace.id)
    }

    /// Removes the worktree and its row. A worktree with uncommitted work is refused unless `force`.
    pub fn remove(&self, id_or_path: &str, force: bool) -> Result<Workspace> {
        let canonical = std::fs::canonicalize(id_or_path).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| id_or_path.to_owned());
        let workspace = match self.store.find(id_or_path)? {
            Some(w) => w,
            None => self.store.find(&canonical)?.with_context(|| format!("no workspace {id_or_path}"))?,
        };
        ensure!(workspace.kind == WorkspaceKind::Worktree, "workspace {} is a {}, not a worktree; cockpit does not delete folders", workspace.id, workspace.kind);
        let path = PathBuf::from(workspace.path.as_deref().context("worktree row has no path")?);
        ensure!(self.is_ours(&workspace)?, "{} is your own worktree, so Agent Workspace leaves it in place", path.display());
        if path.is_dir() {
            let dirty = self.dirty_paths(&path)?;
            if !dirty.is_empty() && !force {
                bail!("{} has uncommitted changes ({}{}); commit them or pass --force", path.display(), dirty.iter().take(5).cloned().collect::<Vec<_>>().join(", "), if dirty.len() > 5 { ", ..." } else { "" });
            }
            let (_, common) = main_checkout(&path)?;
            // Last gate, right before git removes it (the status scan above can take a while, and an agent that starts
            // meanwhile writes files that scan did not see). `force` overrides uncommitted work, never an agent at work.
            if let Some(why) = self.in_use(&workspace)? {
                bail!("{why}");
            }
            // Our own check passed (or was overridden); --force lets git drop the provisioned untracked files.
            exec::run_ok(Command::new("git").arg("--git-dir").arg(&common).args(["worktree", "remove", "--force"]).arg(&path))?;
            // The repo's folder under the worktree root goes with its last worktree.
            let root = std::fs::canonicalize(&self.root)?;
            if let Some(parent) = path.parent().filter(|p| *p != root && p.starts_with(&root)) {
                remove_if_empty(parent)?;
            }
        }
        RepoSetupService::new(self.store.db).forget(&workspace.id)?;
        self.store.delete(&workspace.id)?;
        Ok(workspace)
    }
}

/// The worktree (or the main checkout) of `repo_root` that has `branch` checked out, from `git worktree list --porcelain`.
fn checkout_of(repo_root: &Path, branch: &str) -> Result<Option<PathBuf>> {
    let list = git(repo_root, &["worktree", "list", "--porcelain"])?;
    let wanted = format!("refs/heads/{branch}");
    let mut path: Option<&str> = None;
    for line in list.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(p);
        } else if line.strip_prefix("branch ") == Some(wanted.as_str()) {
            return Ok(path.map(PathBuf::from).filter(|p| p.is_dir()));
        }
    }
    Ok(None)
}

/// Removes `dir` when nothing is in it.
fn remove_if_empty(dir: &Path) -> Result<()> {
    if dir.is_dir() && std::fs::read_dir(dir)?.next().is_none() {
        std::fs::remove_dir(dir).with_context(|| format!("remove {}", dir.display()))?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_db;
    use crate::scheduler::types::DueReason;
    use crate::workflows::types::{RunStatus, WorkflowRun};

    pub(crate) fn temp_repo(dir: &Path) -> PathBuf {
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "T"], &["config", "commit.gpgsign", "false"]] {
            git(&repo, args).unwrap();
        }
        std::fs::write(repo.join("README.md"), "hi\n").unwrap();
        std::fs::write(repo.join(".gitignore"), ".env\nnode_modules\n").unwrap();
        git(&repo, &["add", "."]).unwrap();
        git(&repo, &["commit", "-q", "-m", "init"]).unwrap();
        repo
    }

    fn add_item(db: &Db, id: &str, title: &str, number: Option<i64>) {
        db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, number, status, created_at, updated_at) VALUES (?1, 'manual', ?2, ?3, 'open', ?4, ?4)", params_for(id, title, number)).unwrap();
    }

    fn params_for(id: &str, title: &str, number: Option<i64>) -> (String, String, Option<i64>, String) {
        (id.into(), title.into(), number, cockpit_core::now())
    }

    #[test]
    fn names() {
        assert_eq!(slug("Fix: the  Login/redirect bug!"), "fix-the-login-redirect-bug");
        assert_eq!(branch_for(&WorkItemRef { id: "abc".into(), title: "Add CI".into(), number: Some(12) }), "cockpit/12-add-ci");
        assert_eq!(branch_for(&WorkItemRef { id: "abcdefghij".into(), title: "".into(), number: None }), "cockpit/abcdefgh");
        assert_eq!(repo_slug("git@github.com:o/n.git").as_deref(), Some("o/n"));
        assert_eq!(repo_slug("https://github.com/o/n").as_deref(), Some("o/n"));
        assert_eq!(repo_slug("/tmp/x"), None);
    }

    #[test]
    fn creates_provisions_and_guards_removal() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        std::fs::write(repo.join(".env"), "SECRET=1\n").unwrap();
        std::fs::create_dir_all(repo.join("config/local")).unwrap();
        std::fs::write(repo.join("config/local/a.json"), "{}").unwrap();
        std::fs::write(repo.join(".worktreeinclude"), "# secrets\n.env\nconfig/local/*.json\nmissing.txt\n").unwrap();
        std::fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
        add_item(&db, "w1", "Fix login", Some(7));
        let svc = WorkspaceService::new(&db, dir.path().join("worktrees"));

        let ws = svc.create(&CreateWorktree { repo_path: repo.clone(), work_item_id: Some("w1".into()), ..Default::default() }).unwrap();
        let path = PathBuf::from(ws.path.clone().unwrap());
        assert_eq!(ws.branch.as_deref(), Some("cockpit/7-fix-login"));
        assert_eq!(ws.repo.as_deref(), Some("repo"));
        assert_eq!(std::fs::read_to_string(path.join(".env")).unwrap(), "SECRET=1\n");
        assert!(path.join("config/local/a.json").exists());
        assert!(std::fs::symlink_metadata(path.join("node_modules")).unwrap().file_type().is_symlink());
        assert_eq!(git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap(), "cockpit/7-fix-login");
        // Asking again for the same item returns the same worktree.
        assert_eq!(svc.create(&CreateWorktree { repo_path: repo.clone(), work_item_id: Some("w1".into()), ..Default::default() }).unwrap().id, ws.id);
        assert_eq!(svc.list(Some("w1")).unwrap().len(), 1);

        // Provisioned files alone are not "dirty"; real edits are.
        assert!(svc.dirty_paths(&path).unwrap().is_empty());
        std::fs::write(path.join("README.md"), "changed\n").unwrap();
        std::fs::write(path.join("new.txt"), "x").unwrap();
        let err = svc.remove(&ws.id, false).unwrap_err().to_string();
        assert!(err.contains("uncommitted") && err.contains("README.md") && err.contains("new.txt"), "{err}");
        assert!(path.exists());
        svc.remove(path.to_str().unwrap(), true).unwrap();
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists(), "the repo's folder goes with its last worktree");
        assert!(dir.path().join("worktrees").exists(), "the root stays");
        assert!(svc.list(None).unwrap().is_empty());

        // A worktree git cannot make leaves no empty folder behind.
        add_item(&db, "w2", "Bad base", Some(8));
        assert!(svc.create(&CreateWorktree { repo_path: repo.clone(), work_item_id: Some("w2".into()), base: Some("no-such-branch".into()), ..Default::default() }).is_err());
        assert!(!dir.path().join("worktrees/repo").exists());
        assert!(repo.join("node_modules/pkg").exists(), "the shared node_modules must survive");
    }

    #[test]
    fn a_worktree_an_agent_is_at_work_in_is_never_removed_even_forced() {
        use cockpit_core::sessions::SessionSeen;
        use cockpit_core::types::Harness;
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        add_item(&db, "w1", "Fix login", Some(7));
        let svc = WorkspaceService::new(&db, dir.path().join("worktrees"));
        let ws = svc.create(&CreateWorktree { repo_path: repo, work_item_id: Some("w1".into()), ..Default::default() }).unwrap();
        let path = PathBuf::from(ws.path.clone().unwrap());
        let sessions = SessionService::new(&db);

        // Waiting, background and an automation's own session count, not only a working chat of the user's.
        for (id, origin, state) in [("asks", SessionOrigin::App, SessionState::Waiting), ("tasks", SessionOrigin::App, SessionState::Background), ("auto", SessionOrigin::Workflow, SessionState::Working)] {
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin, state, cwd: None, transcript_path: None }).unwrap();
            sessions.set_field(id, "workspace_id", Some(&ws.id)).unwrap();
            let err = svc.remove(&ws.id, true).unwrap_err().to_string();
            assert!(err.contains(id) && err.contains("is in it"), "{err}");
            assert!(path.exists());
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        }

        // A run of an automation that is parked or going in the folder holds it too, before it has a session.
        let run = |status: RunStatus| WorkflowRun {
            id: "r1".into(), workflow: "fix".into(), reason: DueReason::Manual, status, pid: None, session_id: None, event_id: None, cwd: Some(ws.path.clone().unwrap()), output_tail: String::new(),
            error: None, started_at: cockpit_core::now(), finished_at: None, scope_key: String::new(), work_item_id: None, outcome: None, summary: None, cost_usd: 0.0, turns: 0, inbox_item_id: None, stage: None,
            published: None, failure: None, skipped_because: None,
        };
        let runs = RunStore { db: &db };
        runs.insert(&run(RunStatus::Waiting)).unwrap();
        assert!(svc.remove(&ws.id, true).unwrap_err().to_string().contains("automation \"fix\""));
        runs.update(&run(RunStatus::Succeeded)).unwrap();

        // Everything at rest: it goes.
        svc.remove(&ws.id, false).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_branch_checked_out_in_the_users_worktree_is_worked_on_there_and_never_removed() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        add_item(&db, "w1", "Fix checks", Some(9));
        let svc = WorkspaceService::new(&db, dir.path().join("worktrees"));
        // The user keeps the pull request's branch in a worktree of their own, outside ours.
        let theirs = dir.path().join("mine/fix-ci");
        git(&repo, &["worktree", "add", "-b", "fix/ci", &theirs.to_string_lossy()]).unwrap();

        let ws = svc.create(&CreateWorktree { repo_path: repo.clone(), work_item_id: Some("w1".into()), branch: Some("fix/ci".into()), ..Default::default() }).unwrap();
        assert_eq!(ws.path.as_deref(), Some(std::fs::canonicalize(&theirs).unwrap().to_string_lossy().as_ref()));
        assert!(!dir.path().join("worktrees").exists(), "no second checkout was attempted");
        // Asked again, the same one.
        assert_eq!(svc.create(&CreateWorktree { repo_path: repo.clone(), work_item_id: Some("w1".into()), branch: Some("fix/ci".into()), ..Default::default() }).unwrap().id, ws.id);

        let refused = svc.remove(&ws.id, true).unwrap_err().to_string();
        assert!(refused.contains("your own worktree"), "{refused}");
        assert!(theirs.is_dir(), "the user's worktree is still there");
        assert!(!svc.is_ours(&ws).unwrap());
        svc.forget(&ws).unwrap();
        assert!(theirs.is_dir() && svc.list(Some("w1")).unwrap().is_empty(), "forgotten, folder kept");
    }

    #[test]
    fn branch_and_base_rules() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        let svc = WorkspaceService::new(&db, dir.path().join("worktrees"));
        assert_eq!(detect_base(&repo).unwrap(), "trunk");
        assert!(svc.create(&CreateWorktree { repo_path: repo.clone(), ..Default::default() }).unwrap_err().to_string().contains("branch name"));
        assert!(svc.create(&CreateWorktree { repo_path: dir.path().to_path_buf(), branch: Some("x".into()), ..Default::default() }).unwrap_err().to_string().contains("not a git checkout"));
        // An existing local branch is checked out, not recreated.
        git(&repo, &["branch", "feature/a"]).unwrap();
        let ws = svc.create(&CreateWorktree { repo_path: repo.clone(), branch: Some("feature/a".into()), ..Default::default() }).unwrap();
        assert!(ws.path.unwrap().ends_with("worktrees/repo/feature-a"));
        std::fs::write(repo.join(".worktreeinclude"), "../outside\n").unwrap();
        assert!(svc.create(&CreateWorktree { repo_path: repo.clone(), branch: Some("b".into()), ..Default::default() }).unwrap_err().to_string().contains("inside the repo"));
    }
}
