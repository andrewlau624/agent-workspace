use super::store::{PlaceStore, SessionFolder};
use super::types::{Place, PlaceKind, PlacePullRequest, SessionPullRequests};
use crate::exec;
use crate::repos::service::RepoService;
use crate::work_items::store::WorkItemStore;
use crate::work_items::{ResourceKind, WorkItem, WorkItemKind};
use crate::workspaces::store::WorkspaceStore;
use crate::workspaces::WorkspaceService;
use anyhow::{Context, Result};
use cockpit_core::session_links::SessionLinkService;
use cockpit_core::sessions::SessionService;
use cockpit_core::Db;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::SystemTime;

/// What git said about a folder's own checkout (`PlaceService::own_feature_branch`), for the life of the process, with the
/// files whose change would change the answer.
static OWN_BRANCHES: Mutex<Option<HashMap<PathBuf, OwnBranch>>> = Mutex::new(None);

/// What git said about folders and repos (`PlaceService::resolve`), for the life of the process, each answer with the
/// files whose change would change it: the app reads the places of every listed chat on each change, and asking git
/// again each time cost a run per folder and per repo, several times a second while a chat works.
static GIT: Mutex<Option<GitAnswers>> = Mutex::new(None);

#[derive(Default)]
struct GitAnswers {
    /// Folder → its repo's shared git dir (`None`: not in a git checkout).
    common_dirs: HashMap<PathBuf, Stamped<Option<PathBuf>>>,
    /// Shared git dir → the repo's worktrees.
    worktrees: HashMap<PathBuf, Stamped<Vec<Worktree>>>,
    /// Shared git dir → its default branch (`origin/HEAD`), `None` when the repo has none.
    default_branches: HashMap<PathBuf, Stamped<Option<String>>>,
    /// Shared git dir → its `owner/name` (`WorkspaceService::repo_label`).
    labels: HashMap<PathBuf, Stamped<String>>,
}

/// One answer of git's and the modification times of the files it holds for (`None`: the file is not there).
#[derive(Clone)]
struct Stamped<T> {
    files: Vec<PathBuf>,
    stamps: Vec<Option<SystemTime>>,
    answer: T,
}

impl<T: Clone> Stamped<T> {
    fn new(files: Vec<PathBuf>, answer: T) -> Self {
        Self { stamps: stamps(&files), files, answer }
    }

    fn fresh(&self) -> bool {
        stamps(&self.files) == self.stamps
    }
}

/// The answer under `key` in one of `GIT`'s maps while its files are unchanged (and `valid` holds), else `read`'s, kept.
fn remembered<T: Clone>(map: fn(&mut GitAnswers) -> &mut HashMap<PathBuf, Stamped<T>>, key: &Path, valid: impl Fn(&T) -> bool, read: impl FnOnce() -> Result<Stamped<T>>) -> Result<T> {
    let known = map(GIT.lock().expect("git answers lock").get_or_insert_with(GitAnswers::default)).get(key).cloned();
    if let Some(known) = known.filter(|k| k.fresh() && valid(&k.answer)) {
        return Ok(known.answer);
    }
    let read = read()?;
    let answer = read.answer.clone();
    map(GIT.lock().expect("git answers lock").get_or_insert_with(GitAnswers::default)).insert(key.to_owned(), read);
    Ok(answer)
}

/// One folder's answer and what it was read at.
#[derive(Clone)]
struct OwnBranch {
    /// The modification times the answer holds for: the checkout's `HEAD` (a switch of branch rewrites it), its repo's
    /// `refs/remotes/origin/HEAD` (the default branch) and `config` (the remote); the folder's own when it is not in git.
    stamps: Vec<Option<SystemTime>>,
    /// The files `stamps` are of.
    files: Vec<PathBuf>,
    /// `(repo, branch)` when the folder is on a branch that is not its repo's default one.
    answer: Option<(String, String)>,
}

fn stamps(files: &[PathBuf]) -> Vec<Option<SystemTime>> {
    files.iter().map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok()).collect()
}

/// The places of a session or a project: every folder the app knows for it (the session's own
/// folder and worktree, its project's worktrees, folders and sessions, the folders of the sessions
/// it started), and every worktree `git worktree list` reports for the repos those folders are in.
/// Git is the source of truth for worktrees, so ones an agent made with `git worktree add` are listed too.
pub struct PlaceService<'a> {
    db: &'a Db,
    /// Where the app makes a folder for a session started without one (`cockpit_core::paths::scratch()`).
    scratch: PathBuf,
}

/// A folder the app knows, with the workspace row it came from.
struct Seed {
    path: String,
    workspace_id: Option<String>,
}

/// One entry of `git worktree list --porcelain`.
#[derive(Clone)]
struct Worktree {
    path: PathBuf,
    branch: Option<String>,
}

/// A repo the places were found in: its name and its worktrees.
struct Repo {
    common_dir: PathBuf,
    label: String,
    worktrees: Vec<Worktree>,
}

impl<'a> PlaceService<'a> {
    pub fn new(db: &'a Db, scratch: PathBuf) -> Self {
        Self { db, scratch }
    }

    /// The session's pull requests: every tracked one whose head is the branch checked out in one of
    /// its places (`for_session`: its folders, its project's, its child sessions'), and the ones its
    /// project holds. Matched on (repo, branch) as GitHub records the head; a place whose repo is not
    /// a GitHub `owner/name` has none. The pull requests it or its child sessions acted on (`cockpit_core::session_links`,
    /// its transcript's `pr-link` records) count as its own: the tracked live ones. The ones on the session's own folder
    /// or linked first, then the most recently updated.
    pub fn pull_requests(&self, session_id: &str) -> Result<Vec<WorkItem>> {
        let session = SessionService::new(self.db).get(session_id)?.with_context(|| format!("no session {session_id}"))?;
        let store = WorkItemStore { db: self.db };
        let mut own: Vec<WorkItem> = vec![];
        let mut rest: Vec<WorkItem> = vec![];
        for link in SessionLinkService::new(self.db).of_session(session_id)? {
            own.extend(store.live_pull_request(&link.repo, link.number)?);
        }
        for place in self.for_session(session_id)? {
            let (Some(repo), Some(branch)) = (&place.repo, &place.branch) else { continue };
            let found = store.pull_requests_from(repo, branch)?;
            if place.is_cwd { own.extend(found) } else { rest.extend(found) }
        }
        if let Some(item) = &session.work_item_id {
            rest.extend(store.members(&store.project_of(item)?)?.into_iter().filter(|m| m.kind == Some(WorkItemKind::Pr)));
        }
        own.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        rest.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        let mut seen = HashSet::new();
        Ok(own.into_iter().chain(rest).filter(|pr| seen.insert(pr.id.clone())).collect())
    }

    /// `pull_requests` of each session, by id: what a list of sessions marks each row with.
    pub fn pull_requests_by_session(&self, session_ids: &[String]) -> Result<Vec<SessionPullRequests>> {
        session_ids.iter().map(|id| Ok(SessionPullRequests { session_id: id.clone(), pull_request_ids: self.pull_requests(id)?.into_iter().map(|pr| pr.id).collect(), feature_branch: self.feature_branch(id)? })).collect()
    }

    /// The branch of the session's own folder, when git says it is not the repo's default branch.
    pub fn feature_branch(&self, session_id: &str) -> Result<Option<String>> {
        let Some(own) = self.for_session(session_id)?.into_iter().find(|p| p.is_cwd) else { return Ok(None) };
        let Some(branch) = own.branch else { return Ok(None) };
        let Some(common_dir) = self.common_dir(Path::new(&own.path))? else { return Ok(None) };
        Ok(match self.default_branch(&common_dir)? {
            Some(default) if default != branch => Some(branch),
            _ => None,
        })
    }

    /// The `(repo, branch)` checked out in this folder itself (not its project's, children's or sibling worktrees), when
    /// git says the branch is not the repo's default one; `None` for a scratch folder, a folder that is gone or not in
    /// git, or a detached or default checkout. Git is asked once per folder per process, and again only when the
    /// checkout's `HEAD` or its repo's `origin/HEAD` or `config` changes, so reading it for hundreds of chats costs a
    /// few `stat`s each.
    pub fn own_feature_branch(&self, cwd: &str) -> Result<Option<(String, String)>> {
        let path = Path::new(cwd);
        if !path.is_dir() || self.is_scratch(cwd) {
            return Ok(None);
        }
        let path = PathBuf::from(canonical(path)?);
        let known = OWN_BRANCHES.lock().expect("own branches lock").as_ref().and_then(|m| m.get(&path).cloned());
        if let Some(known) = known.filter(|k| stamps(&k.files) == k.stamps) {
            return Ok(known.answer);
        }
        let read = self.read_own_feature_branch(&path)?;
        OWN_BRANCHES.lock().expect("own branches lock").get_or_insert_with(HashMap::new).insert(path, read.clone());
        Ok(read.answer)
    }

    fn read_own_feature_branch(&self, path: &Path) -> Result<OwnBranch> {
        // One git run: the checkout's git dir, its repo's shared one, and what `HEAD` names (`HEAD` itself when detached).
        let out = exec::run(Command::new("git").arg("-C").arg(path).args(["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir", "--symbolic-full-name", "HEAD"]), None)?;
        let mut lines = out.stdout.lines();
        let (true, Some(git_dir), Some(common), Some(head)) = (out.success(), lines.next(), lines.next(), lines.next()) else {
            // Not in git (or no commit yet): it may become a checkout (`git init` here changes the folder).
            let files = vec![path.to_owned()];
            return Ok(OwnBranch { stamps: stamps(&files), files, answer: None });
        };
        let (git_dir, common) = (PathBuf::from(git_dir.trim()), std::fs::canonicalize(common.trim()).with_context(|| format!("resolve the git dir of {}", path.display()))?);
        let files = vec![git_dir.join("HEAD"), common.join("refs/remotes/origin/HEAD"), common.join("config")];
        let stamped = stamps(&files);
        let branch = head.trim().strip_prefix("refs/heads/").map(str::to_owned);
        let answer = match branch {
            // As `feature_branch`: a repo with no `origin/HEAD` has no default branch to be off.
            Some(branch) if self.default_branch(&common)?.is_some_and(|d| d != branch) => {
                // Labelled from the main worktree, as `resolve` does, so both read the same label for the repo.
                let main = self.worktree_list(&common, path)?.first().map(|w| w.path.clone()).unwrap_or_else(|| path.to_owned());
                Some((self.repo_label(&common, &main)?, branch))
            }
            _ => None,
        };
        Ok(OwnBranch { stamps: stamped, files, answer })
    }

    /// The repo's `owner/name` (its folder's name when it has no GitHub remote), asked again when its `config` (the remote) changes.
    fn repo_label(&self, common_dir: &Path, path: &Path) -> Result<String> {
        remembered(|g| &mut g.labels, common_dir, |_| true, || Ok(Stamped::new(vec![common_dir.join("config")], WorkspaceService::repo_label(path))))
    }

    /// The session's own places, its own folder first: the folders the app knows for it (`session_seeds`: its own, its
    /// workspace, its project's, its child sessions') and their repos' main checkouts. Not the other worktrees git lists
    /// for those repos: they are other chats', other tickets' and other tools' checkouts, and reading their branches
    /// gave every chat in a busy repo the same dozen pull requests and tickets. A pull request a subagent pushed from a
    /// worktree of its own reaches the session through its transcript's link (`SessionLinkService`).
    pub fn for_session(&self, session_id: &str) -> Result<Vec<Place>> {
        let (seeds, cwd) = self.session_seeds(session_id)?;
        let mut places = self.resolve(seeds, cwd.as_deref())?;
        places.retain(|p| p.kind != PlaceKind::Worktree);
        Ok(places)
    }

    /// What a terminal of the session can open in: the chat's own places only. The folders the app knows for it
    /// (`session_seeds`) and their repos' main checkouts, the main checkout of the repo of each of its pull requests
    /// (`pull_requests`), and the worktree on the head branch of each pull request it linked or its project holds, so the
    /// user's own `git worktree add` of one in another linked repo is listed too. No other worktree git lists for those
    /// repos. A place on one of its pull requests' head branches carries it. Its own folder first, then the places of
    /// its pull requests, then the rest.
    pub fn for_terminal(&self, session_id: &str) -> Result<Vec<Place>> {
        let (mut seeds, cwd) = self.session_seeds(session_id)?;
        let prs = self.pull_requests(session_id)?;
        let repos = RepoService::new(self.db);
        for pr in &prs {
            if let Some(clone) = pr.repo.as_deref().map(|repo| repos.path(repo)).transpose()?.flatten() {
                push_seed(&mut seeds, &clone.to_string_lossy(), None)?;
            }
        }
        let mut places = self.resolve(seeds, cwd.as_deref())?;
        let store = WorkItemStore { db: self.db };
        for place in &mut places {
            let (Some(repo), Some(branch)) = (&place.repo, &place.branch) else { continue };
            // Matched as `pull_requests` matches them: on the head GitHub records, a fork's branch of the same name is not it.
            let here = store.pull_requests_from(repo, branch)?;
            place.pull_request = prs.iter().find(|pr| here.iter().any(|h| h.id == pr.id)).map(|pr| PlacePullRequest { id: pr.id.clone(), number: pr.number.unwrap_or_default() });
        }
        // Of the worktrees git lists beside them, only the ones on the head branch of a pull request the chat linked (its
        // transcript, or its child sessions') or its project holds: a sibling worktree's pull request counts toward the
        // chat's list (`pull_requests`), but that worktree is another chat's place, not this one's.
        let mut anchored: HashSet<String> = HashSet::new();
        for link in SessionLinkService::new(self.db).of_session(session_id)? {
            anchored.extend(store.live_pull_request(&link.repo, link.number)?.map(|pr| pr.id));
        }
        if let Some(item) = SessionService::new(self.db).get(session_id)?.and_then(|s| s.work_item_id) {
            anchored.extend(store.members(&store.project_of(&item)?)?.into_iter().filter(|m| m.kind == Some(WorkItemKind::Pr)).map(|m| m.id));
        }
        places.retain(|p| p.kind != PlaceKind::Worktree || p.pull_request.as_ref().is_some_and(|pr| anchored.contains(&pr.id)));
        places.sort_by_key(|p| (!p.is_cwd, p.pull_request.is_none()));
        Ok(places)
    }

    /// The folders the app knows for the session (`for_session`), and its own folder when it still exists.
    fn session_seeds(&self, session_id: &str) -> Result<(Vec<Seed>, Option<String>)> {
        let session = SessionService::new(self.db).get(session_id)?.with_context(|| format!("no session {session_id}"))?;
        let mut seeds = vec![];
        self.add_session(&mut seeds, &SessionFolder { id: session.id.clone(), cwd: session.cwd.clone(), workspace_id: session.workspace_id.clone() })?;
        if let Some(item) = &session.work_item_id {
            self.add_project(&mut seeds, item)?;
        }
        // The sessions it started, and the ones they started.
        let store = PlaceStore { db: self.db };
        let mut seen = HashSet::from([session.id.clone()]);
        let mut parents = vec![session.id.clone()];
        while let Some(parent) = parents.pop() {
            for child in store.children(&parent)? {
                if seen.insert(child.id.clone()) {
                    self.add_session(&mut seeds, &child)?;
                    parents.push(child.id);
                }
            }
        }
        let cwd = match session.cwd.as_deref().map(Path::new).filter(|c| c.is_dir()) {
            Some(cwd) => Some(canonical(cwd)?),
            None => None,
        };
        // The session's own folder is a place even when it is a scratch folder; no other scratch folder is.
        seeds.retain(|s| cwd.as_deref() == Some(s.path.as_str()) || !self.is_scratch(&s.path));
        Ok((seeds, cwd))
    }

    /// Where a new session of the project can run: its worktrees, folders and repos, the folders its sessions use, and their repos' worktrees.
    pub fn for_project(&self, work_item_id: &str) -> Result<Vec<Place>> {
        let mut seeds = vec![];
        self.add_project(&mut seeds, work_item_id)?;
        seeds.retain(|s| !self.is_scratch(&s.path));
        self.resolve(seeds, None)
    }

    /// A folder the app made for a session started with no folder.
    pub(crate) fn is_scratch(&self, path: &str) -> bool {
        std::fs::canonicalize(&self.scratch).is_ok_and(|root| Path::new(path).starts_with(root))
    }

    fn add_session(&self, seeds: &mut Vec<Seed>, session: &SessionFolder) -> Result<()> {
        if let Some(cwd) = &session.cwd {
            push_seed(seeds, cwd, None)?;
        }
        if let Some(id) = &session.workspace_id {
            // A row can be gone (its worktree removed) while sessions still name it.
            let workspace = WorkspaceStore { db: self.db }.find(id)?;
            if let Some(path) = workspace.and_then(|w| w.path) {
                push_seed(seeds, &path, Some(id.clone()))?;
            }
        }
        Ok(())
    }

    fn add_project(&self, seeds: &mut Vec<Seed>, work_item_id: &str) -> Result<()> {
        let project = WorkItemStore { db: self.db }.project_of(work_item_id)?;
        let workspaces = WorkspaceStore { db: self.db }.list(Some(&project))?;
        for workspace in workspaces {
            if let Some(path) = &workspace.path {
                push_seed(seeds, path, Some(workspace.id.clone()))?;
            }
        }
        let resources = WorkItemStore { db: self.db }.resources(&project)?;
        for resource in resources {
            if matches!(resource.kind, ResourceKind::Folder | ResourceKind::Repo) {
                push_seed(seeds, &resource.value, None)?;
            }
        }
        // The clone of each pull request's repo, so the worktree on its head branch is a place even when it is in another repo.
        let store = WorkItemStore { db: self.db };
        let repos = RepoService::new(self.db);
        for pr in store.members(&project)?.into_iter().filter(|m| m.kind == Some(WorkItemKind::Pr)) {
            if let Some(clone) = pr.repo.as_deref().map(|repo| repos.path(repo)).transpose()?.flatten() {
                push_seed(seeds, &clone.to_string_lossy(), None)?;
            }
        }
        for session in SessionService::new(self.db).of_work_item(&project)? {
            self.add_session(seeds, &SessionFolder { id: session.id, cwd: session.cwd, workspace_id: session.workspace_id })?;
        }
        Ok(())
    }

    /// Every seed, and every worktree of each seed's repo, once each; `cwd` first.
    fn resolve(&self, seeds: Vec<Seed>, cwd: Option<&str>) -> Result<Vec<Place>> {
        let workspaces = WorkspaceStore { db: self.db };
        let mut repos: Vec<Repo> = vec![];
        let mut places: Vec<Place> = vec![];
        // `known`: a seed, not only a worktree git listed beside one.
        let mut add = |path: &Path, repo: Option<&Repo>, workspace_id: Option<String>, known: bool| -> Result<()> {
            let path_str = path.to_string_lossy().into_owned();
            let kind = match repo.and_then(|r| r.worktrees.first()) {
                Some(main) if main.path == path => PlaceKind::Clone,
                _ if known => PlaceKind::Folder,
                _ => PlaceKind::Worktree,
            };
            if let Some(listed) = places.iter_mut().find(|p| p.path == path_str) {
                listed.workspace_id = listed.workspace_id.take().or(workspace_id);
                if listed.kind == PlaceKind::Worktree {
                    listed.kind = kind;
                }
                return Ok(());
            }
            // The worktree the folder is in: the deepest one that contains it.
            let worktree = repo.and_then(|r| r.worktrees.iter().filter(|w| path.starts_with(&w.path)).max_by_key(|w| w.path.components().count()));
            let branch = worktree.and_then(|w| w.branch.clone());
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path_str.clone());
            let label = match (repo, worktree) {
                (Some(repo), Some(worktree)) => {
                    // A detached worktree is told apart by its folder; a folder inside a worktree by its path there.
                    let at = branch.clone().unwrap_or_else(|| worktree.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                    let inside = path.strip_prefix(&worktree.path).ok().filter(|rel| !rel.as_os_str().is_empty()).map(|rel| format!(" · {}", rel.display())).unwrap_or_default();
                    format!("{} · {at}{inside}", short(&repo.label))
                }
                (Some(repo), None) => format!("{} · {name}", short(&repo.label)),
                (None, _) => name,
            };
            let workspace_id = match workspace_id {
                Some(id) => Some(id),
                None => workspaces.find(&path_str)?.map(|w| w.id),
            };
            places.push(Place { is_cwd: cwd == Some(path_str.as_str()), path: path_str, repo: repo.map(|r| r.label.clone()), branch, label, workspace_id, kind, pull_request: None });
            Ok(())
        };
        for seed in seeds {
            let path = PathBuf::from(&seed.path);
            let Some(common_dir) = self.common_dir(&path)? else {
                add(&path, None, seed.workspace_id, true)?;
                continue;
            };
            let at = match repos.iter().position(|r| r.common_dir == common_dir) {
                Some(at) => at,
                None => {
                    let worktrees = self.worktree_list(&common_dir, &path)?;
                    let main = worktrees.first().map(|w| w.path.clone()).unwrap_or_else(|| path.clone());
                    let label = self.repo_label(&common_dir, &main)?;
                    repos.push(Repo { common_dir, label, worktrees });
                    let repo = repos.last().expect("just pushed");
                    for worktree in &repo.worktrees {
                        add(&worktree.path, Some(repo), None, false)?;
                    }
                    repos.len() - 1
                }
            };
            add(&path, Some(&repos[at]), seed.workspace_id, true)?;
        }
        places.sort_by_key(|p| !p.is_cwd);
        Ok(places)
    }

    fn common_dir(&self, path: &Path) -> Result<Option<PathBuf>> {
        remembered(|g| &mut g.common_dirs, path, |_| true, || common_dir(path))
    }

    /// Asked again when `origin/HEAD` is set or moved.
    fn default_branch(&self, common_dir: &Path) -> Result<Option<String>> {
        remembered(|g| &mut g.default_branches, common_dir, |_| true, || Ok(Stamped::new(vec![common_dir.join("refs/remotes/origin/HEAD")], default_branch(common_dir)?)))
    }

    /// Asked again when a worktree is added or removed (`worktrees/` changes), any checkout's `HEAD` moves (a switch of
    /// branch), or a listed worktree's folder is gone.
    fn worktree_list(&self, common_dir: &Path, path: &Path) -> Result<Vec<Worktree>> {
        remembered(|g| &mut g.worktrees, common_dir, |list: &Vec<Worktree>| list.iter().all(|w| w.path.is_dir()), || {
            let mut files = vec![common_dir.join("HEAD"), common_dir.join("worktrees")];
            match std::fs::read_dir(common_dir.join("worktrees")) {
                Ok(entries) => {
                    for entry in entries {
                        files.push(entry?.path().join("HEAD"));
                    }
                }
                // A repo with no linked worktree has no `worktrees/`.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("list the worktrees of {}", common_dir.display())),
            }
            Ok(Stamped::new(files, worktree_list(path)?))
        })
    }
}

/// Adds a folder that exists, canonical, once. A folder that is gone is not a place.
fn push_seed(seeds: &mut Vec<Seed>, path: &str, workspace_id: Option<String>) -> Result<()> {
    let path = Path::new(path);
    if !path.is_dir() {
        return Ok(());
    }
    let path = canonical(path)?;
    match seeds.iter_mut().find(|s| s.path == path) {
        Some(known) => known.workspace_id = known.workspace_id.take().or(workspace_id),
        None => seeds.push(Seed { path, workspace_id }),
    }
    Ok(())
}

fn canonical(path: &Path) -> Result<String> {
    Ok(std::fs::canonicalize(path).with_context(|| format!("resolve {}", path.display()))?.to_string_lossy().into_owned())
}


/// `owner/name` → `name`.
fn short(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// The repo's shared git dir, or `None` when the folder is not in a git checkout (git says so by failing). Holds while the
/// checkout's `HEAD` is unchanged (it is gone with the worktree); outside git, while the folder is (`git init` changes it).
fn common_dir(path: &Path) -> Result<Stamped<Option<PathBuf>>> {
    let out = exec::run(Command::new("git").arg("-C").arg(path).args(["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"]), None)?;
    let mut lines = out.stdout.lines();
    let (true, Some(git_dir), Some(common)) = (out.success(), lines.next(), lines.next()) else {
        return Ok(Stamped::new(vec![path.to_owned()], None));
    };
    let common = std::fs::canonicalize(common.trim()).with_context(|| format!("resolve the git dir of {}", path.display()))?;
    Ok(Stamped::new(vec![PathBuf::from(git_dir.trim()).join("HEAD")], Some(common)))
}

/// The repo's worktrees as git lists them, the main one first. Bare entries and ones whose folder is gone are left out.
/// The branch `origin/HEAD` points at (`main` for `origin/main`); `None` when the repo has no such ref.
fn default_branch(common_dir: &Path) -> Result<Option<String>> {
    let out = exec::run(Command::new("git").arg("--git-dir").arg(common_dir).args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]), None)?;
    if !out.success() {
        return Ok(None);
    }
    let head = out.stdout.trim();
    Ok(Some(head.strip_prefix("origin/").unwrap_or(head).to_owned()))
}

fn worktree_list(path: &Path) -> Result<Vec<Worktree>> {
    let out = exec::run_ok(Command::new("git").arg("-C").arg(path).args(["worktree", "list", "--porcelain"]))?;
    let mut worktrees = vec![];
    for block in out.split("\n\n") {
        let mut entry: Option<Worktree> = None;
        let mut usable = true;
        for line in block.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "worktree" => entry = Some(Worktree { path: PathBuf::from(value), branch: None }),
                "branch" => {
                    if let Some(e) = entry.as_mut() {
                        e.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).to_owned());
                    }
                }
                "bare" | "prunable" => usable = false,
                _ => {}
            }
        }
        if let (Some(mut worktree), true) = (entry, usable) {
            if worktree.path.is_dir() {
                worktree.path = std::fs::canonicalize(&worktree.path)?;
                worktrees.push(worktree);
            }
        }
    }
    Ok(worktrees)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::work_items::WorkItemService;
    use crate::workspaces::service::tests::temp_repo;
    use crate::workspaces::CreateWorktree;
    use cockpit_core::session_links::LinkSource;
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{Harness, SessionOrigin, SessionState};

    fn git(dir: &Path, args: &[&str]) {
        exec::run_ok(Command::new("git").arg("-C").arg(dir).args(args)).unwrap();
    }

    fn session(db: &Db, id: &str, cwd: &Path) {
        SessionService::new(db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: cwd.to_str(), transcript_path: None }).unwrap();
    }

    fn real(path: &Path) -> String {
        std::fs::canonicalize(path).unwrap().to_string_lossy().into_owned()
    }

    #[test]
    fn a_sessions_places_are_its_known_folders_and_their_main_checkouts_not_every_worktree_git_lists() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        let sessions = SessionService::new(&db);
        // One worktree the app made (it has a row), and two an agent made by hand, one detached.
        let projects = WorkItemService::new(&db);
        let project = projects.create("Login").unwrap();
        let made = WorkspaceService::new(&db, dir.path().join("worktrees")).create(&CreateWorktree { repo_path: repo.clone(), work_item_id: Some(project.id.clone()), branch: Some("feat/app".into()), ..Default::default() }).unwrap();
        let by_hand = dir.path().join("by-hand");
        git(&repo, &["worktree", "add", "-q", "-b", "agent/fix", by_hand.to_str().unwrap()]);
        let detached = dir.path().join("detached");
        git(&repo, &["worktree", "add", "-q", "--detach", detached.to_str().unwrap()]);
        // A worktree whose folder is gone is not a place.
        let gone = dir.path().join("gone");
        git(&repo, &["worktree", "add", "-q", "-b", "gone", gone.to_str().unwrap()]);
        std::fs::remove_dir_all(&gone).unwrap();
        // A plain folder a child session works in, and a scratch folder another child ran in.
        let notes = dir.path().join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        let scratch_root = dir.path().join("scratch");
        let scratch = scratch_root.join("x");
        std::fs::create_dir_all(&scratch).unwrap();

        // A session outside any project, in a subfolder of the main checkout.
        let sub = repo.join("docs");
        std::fs::create_dir_all(&sub).unwrap();
        session(&db, "s1", &sub);
        session(&db, "child", &notes);
        sessions.set_field("child", "parent_session_id", Some("s1")).unwrap();
        session(&db, "grandchild", &scratch);
        sessions.set_field("grandchild", "parent_session_id", Some("child")).unwrap();

        let svc = PlaceService::new(&db, scratch_root);
        let places = svc.for_session("s1").unwrap();
        let made_path = real(made.path.as_deref().map(Path::new).unwrap());
        // The session's own folder first, then its child's folder and the repo's main checkout. The worktrees git lists
        // beside them (the project's, an agent's by hand, a detached one) are not this session's.
        assert_eq!((places[0].path.clone(), places[0].label.as_str(), places[0].is_cwd), (real(&sub), "repo · trunk · docs", true));
        let mut rest: Vec<(String, Option<&str>, &str, Option<&str>, bool)> = places[1..].iter().map(|p| (p.path.clone(), p.branch.as_deref(), p.label.as_str(), p.workspace_id.as_deref(), p.is_cwd)).collect();
        rest.sort();
        let mut want = vec![(real(&repo), Some("trunk"), "repo · trunk", None, false), (real(&notes), None, "notes", None, false)];
        want.sort();
        assert_eq!(rest, want);
        assert!(![real(&by_hand), real(&detached), made_path.clone()].iter().any(|p| places.iter().any(|x| &x.path == p)));

        // In the project, the session also gets the project's places: its worktree, known by its row.
        sessions.set_work_item("s1", Some(&project.id)).unwrap();
        let in_project = svc.for_session("s1").unwrap();
        let made_place = in_project.iter().find(|p| p.path == made_path).expect("the project's worktree is the session's place");
        assert_eq!((made_place.branch.as_deref(), made_place.workspace_id.as_deref()), (Some("feat/app"), Some(made.id.as_str())));
        assert!(!in_project.iter().any(|p| p.path == real(&by_hand) || p.path == real(&detached)));
        // The project alone has no "own" folder; a new session of it may run in any worktree of its repo.
        let project_places = svc.for_project(&project.id).unwrap();
        assert!(project_places.iter().all(|p| !p.is_cwd));
        assert_eq!(project_places.len(), 5, "the session's subfolder and the repo's four worktrees: {project_places:?}");
        assert!(!project_places.iter().any(|p| p.path == real(&notes)), "a child's folder is the session's, not the project's");

        // A session started in scratch still gets its own folder.
        session(&db, "loose", &scratch);
        let loose = svc.for_session("loose").unwrap();
        assert_eq!(loose.iter().map(|p| (p.path.clone(), p.is_cwd)).collect::<Vec<_>>(), vec![(real(&scratch), true)]);
        assert!(svc.for_session("missing").is_err());
    }

    /// A tracked pull request of `repo` whose head is `head_repo`'s `head_ref`.
    fn pr(db: &Db, id: &str, repo: &str, head_repo: &str, head_ref: &str, updated_at: &str) {
        let number: i64 = id.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap();
        db.conn().unwrap().execute(
            "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, created_at, updated_at, head_ref, head_repo) VALUES (?1, 'github', 'pr', ?1, ?2, ?3, ?4, 'open', 'open', ?5, ?5, ?6, ?7)",
            rusqlite::params![id, format!("https://github.com/{repo}/pull/{number}"), repo, number, updated_at, head_ref, head_repo],
        ).unwrap();
    }

    #[test]
    fn the_worktree_of_a_pull_request_in_another_linked_repo_is_a_place() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        git(&repo, &["remote", "add", "origin", "https://github.com/o/other.git"]);
        let pr_tree = dir.path().join("pr-tree");
        git(&repo, &["worktree", "add", "-q", "-b", "fix/other", pr_tree.to_str().unwrap()]);
        crate::repos::service::RepoService::new(&db).add(&repo).unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        session(&db, "s", &home);
        let project = WorkItemService::new(&db).create("App").unwrap();
        SessionService::new(&db).set_work_item("s", Some(&project.id)).unwrap();
        let svc = PlaceService::new(&db, dir.path().join("scratch"));
        assert_eq!(svc.for_session("s").unwrap().iter().map(|p| p.path.clone()).collect::<Vec<_>>(), vec![real(&home)], "no pull request yet");

        db.conn().unwrap().execute("INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, created_at, updated_at, head_ref, head_repo) VALUES ('pr4', 'github', 'pr', 'Fix', 'https://github.com/o/other/pull/4', 'o/other', 4, 'open', 'open', ?1, ?1, 'fix/other', 'o/other')", [cockpit_core::now()]).unwrap();
        WorkItemStore { db: &db }.attach(&project.id, "pr4", "https://github.com/o/other/pull/4").unwrap();
        let places = svc.for_terminal("s").unwrap();
        let tree = places.iter().find(|p| p.path == real(&pr_tree)).expect("the pull request's worktree is a terminal place");
        assert_eq!((tree.repo.as_deref(), tree.branch.as_deref(), tree.is_cwd), (Some("o/other"), Some("fix/other"), false));
        assert!(places.iter().any(|p| p.path == real(&repo)), "and the clone itself");
    }

    #[test]
    fn a_terminal_of_a_chat_spanning_two_repos_opens_in_each_pull_requests_worktree() {
        let (dir, db) = test_db();
        // A server clone and a site clone, both linked.
        let server = temp_repo(&dir.path().join("server"));
        git(&server, &["remote", "add", "origin", "https://github.com/o/server.git"]);
        let site = temp_repo(&dir.path().join("site"));
        git(&site, &["remote", "add", "origin", "https://github.com/o/site.git"]);
        let repos = RepoService::new(&db);
        repos.add(&server).unwrap();
        repos.add(&site).unwrap();
        // The chat runs in a server worktree; the user made the site's worktrees by hand, one of them for the site PR.
        let server_tree = dir.path().join("server-fix");
        git(&server, &["worktree", "add", "-q", "-b", "fix/api", server_tree.to_str().unwrap()]);
        let site_tree = dir.path().join("site-fix");
        git(&site, &["worktree", "add", "-q", "-b", "fix/page", site_tree.to_str().unwrap()]);
        let site_other = dir.path().join("site-other");
        git(&site, &["worktree", "add", "-q", "-b", "other", site_other.to_str().unwrap()]);
        session(&db, "s", &server_tree);
        pr(&db, "pr1", "o/server", "o/server", "fix/api", "2026-01-01T00:00:00Z");
        pr(&db, "pr2", "o/site", "o/site", "fix/page", "2026-01-02T00:00:00Z");
        // Another site PR on a branch checked out here, but not this chat's.
        pr(&db, "pr3", "o/site", "o/site", "other", "2026-01-03T00:00:00Z");
        let svc = PlaceService::new(&db, dir.path().join("scratch"));
        assert!(!svc.for_session("s").unwrap().iter().any(|p| p.repo.as_deref() == Some("o/site")), "until the chat links the site PR, the site is not its place");

        // The chat linked the site pull request (its transcript's `pr-link`).
        SessionLinkService::new(&db).record("s", "https://github.com/o/site/pull/2", LinkSource::Transcript, None).unwrap();
        let places = PlaceService::new(&db, dir.path().join("scratch")).for_terminal("s").unwrap();
        let shown: Vec<_> = places.iter().map(|p| (p.path.clone(), p.label.as_str(), p.kind.to_string(), p.pull_request.as_ref().map(|pr| pr.number), p.is_cwd)).collect();
        assert_eq!(shown[..2], [
            // Its own folder first, then the other pull request's worktree the user made by hand.
            (real(&server_tree), "server · fix/api", PlaceKind::Folder.to_string(), Some(1), true),
            (real(&site_tree), "site · fix/page", PlaceKind::Worktree.to_string(), Some(2), false),
        ]);
        let mut rest = shown[2..].to_vec();
        rest.sort();
        // Then the two repos' main checkouts. The site worktree on another branch (another PR's) is not this chat's.
        let mut want = vec![
            (real(&server), "server · trunk", PlaceKind::Clone.to_string(), None, false),
            (real(&site), "site · trunk", PlaceKind::Clone.to_string(), None, false),
        ];
        want.sort();
        assert_eq!(rest, want);
        assert!(!places.iter().any(|p| p.path == real(&site_other)));
        assert_eq!(places[1].pull_request.as_ref().map(|pr| pr.id.as_str()), Some("pr2"));
    }

    #[test]
    fn a_sessions_pull_requests_are_the_ones_on_its_places_branches_and_its_projects() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        git(&repo, &["remote", "add", "origin", "https://github.com/o/app.git"]);
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        git(&repo, &["worktree", "add", "-q", "-b", "feat/a", a.to_str().unwrap()]);
        git(&repo, &["worktree", "add", "-q", "-b", "feat/b", b.to_str().unwrap()]);
        // The session works in `a`; another chat works in `b`.
        session(&db, "s", &a);
        pr(&db, "pr1", "o/app", "o/app", "feat/a", "2026-01-01T00:00:00Z");
        pr(&db, "pr2", "o/app", "O/App", "feat/b", "2026-01-03T00:00:00Z");
        // Not the session's: a fork's branch of the same name, one the user archived (a merged or closed one is not
        // archived by the sync, so it stays the session's), one on a branch nobody checked out.
        pr(&db, "pr3", "o/app", "ann/app", "feat/b", "2026-01-05T00:00:00Z");
        pr(&db, "pr5", "o/app", "o/app", "feat/b", "2026-01-06T00:00:00Z");
        db.conn().unwrap().execute("UPDATE work_items SET archived_at = '2026-01-07T00:00:00Z' WHERE id = 'pr5'", []).unwrap();
        pr(&db, "pr6", "o/app", "o/app", "elsewhere", "2026-01-08T00:00:00Z");
        // A pull request in another repo, linked to the project.
        pr(&db, "pr4", "o/other", "o/other", "fix", "2026-01-04T00:00:00Z");

        let svc = PlaceService::new(&db, dir.path().join("scratch"));
        let ids = |prs: Vec<WorkItem>| prs.into_iter().map(|p| p.id).collect::<Vec<_>>();
        // Its own folder's; not the one on `b`, another chat's worktree of the same repo.
        assert_eq!(ids(svc.pull_requests("s").unwrap()), vec!["pr1"]);

        let project = WorkItemService::new(&db).create("App").unwrap();
        SessionService::new(&db).set_work_item("s", Some(&project.id)).unwrap();
        WorkItemStore { db: &db }.attach(&project.id, "pr4", "https://github.com/o/other/pull/4").unwrap();
        // Its own folder's first even though it is older; then by last update.
        assert_eq!(ids(svc.pull_requests("s").unwrap()), vec!["pr1", "pr4"]);

        // A session outside any repo and project has none.
        let loose = dir.path().join("loose");
        std::fs::create_dir_all(&loose).unwrap();
        session(&db, "loose", &loose);
        let by_session = svc.pull_requests_by_session(&["s".into(), "loose".into()]).unwrap();
        // No `origin/HEAD` yet: nothing to compare the branch with, so no feature branch is claimed.
        assert_eq!(by_session, vec![
            SessionPullRequests { session_id: "s".into(), pull_request_ids: vec!["pr1".into(), "pr4".into()], feature_branch: None },
            SessionPullRequests { session_id: "loose".into(), pull_request_ids: vec![], feature_branch: None },
        ]);
        assert!(svc.pull_requests("missing").is_err());

        // A chat whose transcript links to pull requests (it `cd`'d into a clone from a scratch folder) has them as its own,
        // the tracked live ones: not one GitHub never told about, not an archived one; and its child sessions' too.
        let links = SessionLinkService::new(&db);
        for (session, number) in [("loose", 6), ("loose", 99), ("loose", 5)] {
            links.record(session, &format!("https://github.com/O/App/pull/{number}"), LinkSource::Transcript, None).unwrap();
        }
        assert_eq!(svc.pull_requests_by_session(&["loose".into()]).unwrap()[0].pull_request_ids, ["pr6"]);
        session(&db, "kid", &loose);
        SessionService::new(&db).set_field("kid", "parent_session_id", Some("s")).unwrap();
        links.record("kid", "https://github.com/o/app/pull/6", LinkSource::Transcript, None).unwrap();
        assert_eq!(ids(svc.pull_requests("s").unwrap()), vec!["pr6", "pr1", "pr4"], "a child's links count as its parent's own");
        // A pull request pushed from a worktree the app does not know (a subagent's) is the session's once its link reaches the transcript.
        links.record("s", "https://github.com/o/app/pull/2", LinkSource::Transcript, None).unwrap();
        assert!(ids(svc.pull_requests("s").unwrap()).contains(&"pr2".to_owned()));

        // Once git knows the default branch: `feat/a` is a feature branch, the main checkout on it is not.
        let main_branch = String::from_utf8(Command::new("git").arg("-C").arg(&repo).args(["branch", "--show-current"]).output().unwrap().stdout).unwrap().trim().to_owned();
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", &format!("refs/remotes/origin/{main_branch}")]);
        session(&db, "on-main", &repo);
        let fresh = PlaceService::new(&db, dir.path().join("scratch"));
        assert_eq!(fresh.feature_branch("s").unwrap().as_deref(), Some("feat/a"));
        assert_eq!(fresh.feature_branch("on-main").unwrap(), None, "the repo's default branch is not a feature branch");
    }

    #[test]
    fn a_folders_own_feature_branch_is_read_again_when_its_checkout_changes() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        git(&repo, &["remote", "add", "origin", "https://github.com/o/app.git"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
        let cwd = repo.to_str().unwrap();
        let own = || PlaceService::new(&db, dir.path().join("scratch")).own_feature_branch(cwd).unwrap();
        assert_eq!(own(), None, "the default branch is no one's");
        git(&repo, &["checkout", "-q", "-b", "feat/a"]);
        assert_eq!(own(), Some(("o/app".to_owned(), "feat/a".to_owned())), "a switch of branch is seen by the next read");
        assert_eq!(own(), Some(("o/app".to_owned(), "feat/a".to_owned())));
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/feat/a"]);
        assert_eq!(own(), None, "so is a new default branch");
        git(&repo, &["checkout", "-q", "--detach"]);
        assert_eq!(own(), None, "a detached checkout is on no branch");
        let scratch = dir.path().join("scratch").join("s1");
        std::fs::create_dir_all(&scratch).unwrap();
        assert_eq!(PlaceService::new(&db, dir.path().join("scratch")).own_feature_branch(scratch.to_str().unwrap()).unwrap(), None);
    }

    #[test]
    fn reading_sessions_pull_requests_again_runs_no_git_until_a_checkout_changes() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        git(&repo, &["remote", "add", "origin", "https://github.com/o/app.git"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
        // Twelve chats, each in a worktree of its own, plus one in a plain folder.
        let mut ids = vec![];
        for n in 0..12 {
            let tree = dir.path().join(format!("t{n}"));
            git(&repo, &["worktree", "add", "-q", "-b", &format!("feat/{n}"), tree.to_str().unwrap()]);
            session(&db, &format!("s{n}"), &tree);
            ids.push(format!("s{n}"));
        }
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        session(&db, "plain", &plain);
        ids.push("plain".into());
        pr(&db, "pr3", "o/app", "o/app", "feat/3", "2026-01-01T00:00:00Z");
        // Each read is a new service, as each call from the app is.
        let read = || {
            let before = exec::spawned();
            let lists = PlaceService::new(&db, dir.path().join("scratch")).pull_requests_by_session(&ids).unwrap();
            (lists, exec::spawned() - before)
        };
        let (first, _) = read();
        assert_eq!(first[3].pull_request_ids, ["pr3"]);
        assert_eq!(first[3].feature_branch.as_deref(), Some("feat/3"));
        let (again, runs) = read();
        assert_eq!(again, first);
        assert_eq!(runs, 0, "nothing on disk changed: the answers are git's from the last read");

        // A chat switches branch, and a new worktree appears: the next read sees both.
        git(&dir.path().join("t5"), &["checkout", "-q", "-b", "feat/five"]);
        pr(&db, "pr7", "o/app", "o/app", "feat/five", "2026-01-02T00:00:00Z");
        let extra = dir.path().join("extra");
        git(&repo, &["worktree", "add", "-q", "-b", "feat/extra", extra.to_str().unwrap()]);
        let (changed, runs) = read();
        assert!(runs > 0);
        // Its own folder's only: another chat's worktree of the same repo (t3, on pr3's branch) is not this chat's.
        assert_eq!((changed[5].pull_request_ids.clone(), changed[5].feature_branch.as_deref()), (vec!["pr7".to_owned()], Some("feat/five")));
        assert!(!PlaceService::new(&db, dir.path().join("scratch")).for_session("s0").unwrap().iter().any(|p| p.path == real(&extra)), "a new worktree beside it is not its place");
    }

    #[test]
    fn a_promoted_sessions_folder_is_its_new_projects_place() {
        let (dir, db) = test_db();
        let folder = dir.path().join("plain");
        std::fs::create_dir_all(&folder).unwrap();
        session(&db, "s", &folder);
        let project = WorkItemService::new(&db).promote("s", "Plain", None).unwrap();
        let places = PlaceService::new(&db, dir.path().join("scratch")).for_project(&project.id).unwrap();
        assert_eq!(places.iter().map(|p| (p.path.clone(), p.label.as_str())).collect::<Vec<_>>(), vec![(real(&folder), "plain")]);
    }
}
