use super::store::{PlaceStore, SessionFolder};
use super::types::Place;
use crate::exec;
use crate::work_items::store::WorkItemStore;
use crate::work_items::ResourceKind;
use crate::workspaces::store::WorkspaceStore;
use crate::workspaces::WorkspaceService;
use anyhow::{Context, Result};
use cockpit_core::sessions::SessionService;
use cockpit_core::Db;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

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

    /// Where the session can open a terminal: its own folder first, then the rest.
    pub fn for_session(&self, session_id: &str) -> Result<Vec<Place>> {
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
        self.resolve(seeds, cwd.as_deref())
    }

    /// Where a new session of the project can run: its worktrees, folders and repos, the folders its sessions use, and their repos' worktrees.
    pub fn for_project(&self, work_item_id: &str) -> Result<Vec<Place>> {
        let mut seeds = vec![];
        self.add_project(&mut seeds, work_item_id)?;
        seeds.retain(|s| !self.is_scratch(&s.path));
        self.resolve(seeds, None)
    }

    /// A folder the app made for a session started with no folder.
    fn is_scratch(&self, path: &str) -> bool {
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
        let mut add = |path: &Path, repo: Option<&Repo>, workspace_id: Option<String>| -> Result<()> {
            let path_str = path.to_string_lossy().into_owned();
            if let Some(known) = places.iter_mut().find(|p| p.path == path_str) {
                known.workspace_id = known.workspace_id.take().or(workspace_id);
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
            places.push(Place { is_cwd: cwd == Some(path_str.as_str()), path: path_str, repo: repo.map(|r| r.label.clone()), branch, label, workspace_id });
            Ok(())
        };
        for seed in seeds {
            let path = PathBuf::from(&seed.path);
            let Some(common_dir) = common_dir(&path)? else {
                add(&path, None, seed.workspace_id)?;
                continue;
            };
            let at = match repos.iter().position(|r| r.common_dir == common_dir) {
                Some(at) => at,
                None => {
                    let worktrees = worktree_list(&path)?;
                    let main = worktrees.first().map(|w| w.path.clone()).unwrap_or_else(|| path.clone());
                    repos.push(Repo { common_dir, label: WorkspaceService::repo_label(&main), worktrees });
                    let repo = repos.last().expect("just pushed");
                    for worktree in &repo.worktrees {
                        add(&worktree.path, Some(repo), None)?;
                    }
                    repos.len() - 1
                }
            };
            add(&path, Some(&repos[at]), seed.workspace_id)?;
        }
        places.sort_by_key(|p| !p.is_cwd);
        Ok(places)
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

/// The repo's shared git dir, or `None` when the folder is not in a git checkout (git says so by failing).
fn common_dir(path: &Path) -> Result<Option<PathBuf>> {
    let out = exec::run(Command::new("git").arg("-C").arg(path).args(["rev-parse", "--path-format=absolute", "--git-common-dir"]), None)?;
    if !out.success() {
        return Ok(None);
    }
    Ok(Some(std::fs::canonicalize(out.stdout.trim()).with_context(|| format!("resolve the git dir of {}", path.display()))?))
}

/// The repo's worktrees as git lists them, the main one first. Bare entries and ones whose folder is gone are left out.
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
    fn a_sessions_places_are_the_known_folders_and_every_worktree_git_lists() {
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
        // The session's own folder first; the rest in the order git lists them.
        assert_eq!((places[0].path.clone(), places[0].label.as_str(), places[0].is_cwd), (real(&sub), "repo · trunk · docs", true));
        let mut rest: Vec<(String, Option<&str>, &str, Option<&str>, bool)> = places[1..].iter().map(|p| (p.path.clone(), p.branch.as_deref(), p.label.as_str(), p.workspace_id.as_deref(), p.is_cwd)).collect();
        rest.sort();
        let mut want = vec![
            (real(&repo), Some("trunk"), "repo · trunk", None, false),
            // The app's worktree is known by its row.
            (made_path, Some("feat/app"), "repo · feat/app", Some(made.id.as_str()), false),
            (real(&by_hand), Some("agent/fix"), "repo · agent/fix", None, false),
            (real(&detached), None, "repo · detached", None, false),
            (real(&notes), None, "notes", None, false),
        ];
        want.sort();
        assert_eq!(rest, want);
        assert!(places.iter().all(|p| p.repo.as_deref() == if p.path == real(&notes) { None } else { Some("repo") }));

        // In the project, the session also gets the project's places; the project alone has no "own" folder.
        sessions.set_work_item("s1", Some(&project.id)).unwrap();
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
