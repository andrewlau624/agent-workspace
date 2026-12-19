//! Starting a child session: a worktree of the parent's repository, then a session in it, started
//! by the launcher like every other (the parent's project, its folders and brief, the parent's mode).
//! Worktrees belong to the ops crate; this crate reaches them through core's `Worktrees` (ops'
//! `ProjectHost`, handed in by the app and the CLI).
use super::service::ChildService;
use super::types::{ChildSession, ChildState, NewChild};
use crate::launch::{LaunchFolder, LaunchSpec, SessionLauncher};
use crate::routing::types::ModelSource;
use crate::service::AgentService;
use anyhow::{Context, Result};
use cockpit_core::project::Worktrees;
use cockpit_core::remedy::Problem;
use cockpit_core::sessions::SessionService;
use cockpit_core::types::{Harness, SessionState, StartedBy};
use cockpit_core::Db;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().context("run git")?;
    anyhow::ensure!(out.status.success(), "git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// A branch name for the child: `child/<task words>-<id>`.
pub fn branch_for(task: &str, id: &str) -> String {
    let slug: String = cockpit_core::artifacts::slugify(task).chars().take(32).collect();
    let short: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).take(6).collect();
    format!("child/{}-{}", slug.trim_matches('-'), short).replace("/-", "/")
}

/// What the child is told besides its task: where it is and that its last message is its result.
fn child_prompt(task: &str, branch: &str) -> String {
    format!("{task}\n\n(You are a child session started by another agent session. You work in your own git worktree on branch `{branch}`; the parent's uncommitted changes are not here. Stay in this folder. When you are done, end with a short summary of the result: your last message is what the parent reads.)")
}

/// A child works in its own git worktree, cut from the parent's folder, so that folder has to be in a git repository.
/// `spawn_session` checks this before it asks the user; the start checks it again, as the folder may have changed.
pub fn ensure_repo(cwd: &Path) -> Result<()> {
    anyhow::ensure!(cwd.is_dir(), "the parent session's folder {} is gone", cwd.display());
    git(cwd, &["rev-parse", "--show-toplevel"]).with_context(|| format!("{} is not in a git repository; a child session needs one to make its worktree from", cwd.display()))?;
    Ok(())
}

/// Makes the worktree and starts the session of a child that was claimed (`Starting`).
async fn start_claimed(agents: &AgentService, db: &Db, worktrees: Arc<dyn Worktrees>, child: &ChildSession) -> Result<ChildSession> {
    let sessions = SessionService::new(db);
    let parent = sessions.get(&child.parent_session_id)?.with_context(|| format!("no session {}", child.parent_session_id))?;
    let cwd = PathBuf::from(parent.cwd.clone().context("the parent session has no folder")?);
    ensure_repo(&cwd)?;
    // Cut from where the parent is now, not from the default branch. A detached head is named by its commit.
    let base = match git(&cwd, &["rev-parse", "--abbrev-ref", "HEAD"])?.as_str() {
        "HEAD" => git(&cwd, &["rev-parse", "HEAD"])?,
        branch => branch.to_owned(),
    };
    let harness = super::service::child_harness(db, child.harness, child.profile_id.as_deref(), parent.harness)?;
    // Images are read now, not when asked for, and before the worktree is made so a missing one costs nothing.
    anyhow::ensure!(child.images.is_empty() || agents.capabilities(harness)?.attachments, "images cannot be sent to a {harness} child");
    let attachments = child.images.iter().map(|p| crate::types::read_attachment(Path::new(p))).collect::<Result<Vec<_>>>()?;
    let branch = branch_for(&child.task, &child.id);
    let worktree = {
        let (worktrees, cwd, branch) = (worktrees.clone(), cwd.clone(), branch.clone());
        tokio::task::spawn_blocking(move || worktrees.create(&cwd, &branch, &base)).await.context("worktree task")??
    };
    let spec = LaunchSpec {
        attachments,
        project_id: parent.work_item_id.clone(),
        folder: LaunchFolder::Path(PathBuf::from(&worktree.path)),
        workspace_id: Some(worktree.workspace_id.clone()),
        profile_id: child.profile_id.clone(),
        parent_session_id: Some(parent.id.clone()),
        model: child.model.clone(),
        ..LaunchSpec::new(harness, StartedBy::Child, child_prompt(&child.task, &worktree.branch))
    };
    let session_id = match SessionLauncher::new(agents).launch(spec).await {
        Ok(launched) => launched.session.id,
        Err(e) => {
            // Nothing runs in the worktree, so nothing in it can be lost.
            let (worktrees, workspace) = (worktrees.clone(), worktree.workspace_id.clone());
            if let Err(cleanup) = tokio::task::spawn_blocking(move || worktrees.remove(&workspace, true)).await.context("worktree task").and_then(|r| r) {
                db.log_error("agents.children.start", &format!("removing the worktree of a child that did not start: {cleanup:#}"));
            }
            return Err(e);
        }
    };
    ChildService::new(db).started(&child.id, &session_id, &worktree)
}

/// Deletes the folders `spawn_session(parent_images)` saved this child's pasted images in
/// (`<home>/child-images/<folder>/pasted-N.<ext>`). Images given by path anywhere else are the
/// caller's and are left alone.
fn remove_saved_images(db: &Db, home: &Path, child: &ChildSession) {
    let root = home.join("child-images");
    let folders: std::collections::BTreeSet<&Path> = child
        .images
        .iter()
        .filter_map(|p| Path::new(p).parent())
        // A plain name right under the root: `child-images/..` or the root itself never match.
        .filter(|d| d.parent() == Some(root.as_path()) && matches!(d.components().next_back(), Some(std::path::Component::Normal(_))))
        .collect();
    for folder in folders {
        cockpit_core::paths::remove_scratch(db, folder);
    }
}

/// Starts a claimed child. One that cannot be started is marked failed with the reason, the reason is recorded as
/// a problem of its parent session and the parent is told (`AgentService::child_not_started`); the failed child is
/// returned. `Err` only when recording that failure did not work.
async fn start_or_fail(agents: &AgentService, db: &Db, worktrees: Arc<dyn Worktrees>, child: ChildSession) -> Result<ChildSession> {
    let result = start_claimed(agents, db, worktrees, &child).await;
    // Started or failed, the images are done with: they were read into the start options before
    // anything else, and a failed child is never started again.
    remove_saved_images(db, &cockpit_core::paths::home(), &child);
    match result {
        Ok(started) => Ok(started),
        Err(e) => {
            let failed = ChildService::new(db).failed(&child.id, &format!("{e:#}"))?;
            agents.child_not_started(&failed, &Problem::from_error(&e)).await?;
            Ok(failed)
        }
    }
}

/// Starts every queued child (those an agent asked for through `spawn_session` and the user
/// approved). A child that cannot be started is marked failed with the reason; the others go on.
pub async fn drain(agents: &AgentService, db: &Db, worktrees: Arc<dyn Worktrees>) -> Result<Vec<ChildSession>> {
    let mut done = Vec::new();
    while let Some(child) = ChildService::new(db).claim(None)? {
        done.push(start_or_fail(agents, db, worktrees.clone(), child).await?);
    }
    Ok(done)
}

/// Starts a child right away (the user asked from the UI: no decision card). The cap still holds.
pub async fn spawn_now(agents: &AgentService, db: &Db, worktrees: Arc<dyn Worktrees>, new: &NewChild) -> Result<ChildSession> {
    let children = ChildService::new(db);
    let requested = children.request(new, None, ModelSource::User)?;
    let claimed = children.claim(Some(&requested.id))?.with_context(|| format!("child session {} was started by someone else", requested.id))?;
    let child = start_or_fail(agents, db, worktrees, claimed).await?;
    match (&child.state, &child.error) {
        (ChildState::Failed, Some(error)) => anyhow::bail!("{error}"),
        _ => Ok(child),
    }
}

/// A session is still at work in the worktree, so it cannot be removed yet (not `force`).
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct WorktreeBusy(String);

/// Removes the worktrees of archived children. One with uncommitted work is kept and the reason
/// recorded on the child (`error`); `remove_worktree(.., force)` is the user's way past that.
pub async fn cleanup(db: &Db, worktrees: Arc<dyn Worktrees>) -> Result<Vec<ChildSession>> {
    let children = ChildService::new(db);
    let mut touched = Vec::new();
    for child in children.to_clean()? {
        // The list was read before the removals began: one the user restored since is theirs again.
        if !children.get(&child.id)?.archived {
            continue;
        }
        match remove_worktree(db, worktrees.clone(), &child.id, false).await {
            Ok(cleaned) => touched.push(cleaned),
            // A session still at work in it is for the next sweep to find resting: nothing is wrong, so nothing is recorded.
            Err(e) if e.downcast_ref::<WorktreeBusy>().is_some() => touched.push(children.get(&child.id)?),
            // Kept, and said on the child: a worktree with uncommitted work is recorded by `remove_worktree`, any other reason here.
            Err(e) => {
                db.log_error("agents.children.cleanup", &format!("{}: {e:#}", child.id));
                children.clean_failed(&child.id, &format!("{e:#}"))?;
                touched.push(children.get(&child.id)?);
            }
        }
    }
    Ok(touched)
}

/// Removes one child's worktree now. Fails (and records why) when it has uncommitted work and `force` is off.
pub async fn remove_worktree(db: &Db, worktrees: Arc<dyn Worktrees>, child_id: &str, force: bool) -> Result<ChildSession> {
    let children = ChildService::new(db);
    let child = children.get(child_id)?;
    let workspace = child.workspace_id.clone().with_context(|| format!("child session {child_id} has no worktree"))?;
    anyhow::ensure!(!child.worktree_removed, "the worktree of child session {child_id} is already removed");
    if !force && matches!(child.session_state, Some(SessionState::Working | SessionState::Waiting | SessionState::Background)) {
        return Err(WorktreeBusy(format!("child session {child_id} is still working in its worktree; stop it first")).into());
    }
    if !force {
        // A fork or another chat at work in the same folder keeps working there after the child is archived: found by the
        // worktree or its folder. One that is idle or done is not in the way.
        let at_work = SessionService::new(db).active_in(&workspace, child.worktree_path.as_deref())?.into_iter().find(|s| Some(&s.id) != child.session_id.as_ref());
        if let Some(other) = at_work {
            return Err(WorktreeBusy(format!("session {} is at work in the worktree of child session {child_id}; wait for it or stop it first", other.id)).into());
        }
    }
    match tokio::task::spawn_blocking(move || worktrees.remove(&workspace, force)).await.context("worktree task")? {
        Ok(()) => children.cleaned(child_id)?,
        Err(e) => {
            let message = format!("{e:#}");
            children.clean_failed(child_id, &message)?;
            anyhow::bail!("{message}");
        }
    }
    // OpenCode keeps a cockpit MCP process for the folder; with the folder gone nothing can use it.
    // The folder as the session was started in it, which is where the server was registered.
    let session_cwd = child.session_id.as_deref().map(|id| SessionService::new(db).get(id)).transpose()?.flatten().and_then(|s| s.cwd);
    if let (Some(Harness::Opencode), Some(path)) = (child.harness, session_cwd.or(child.worktree_path.clone())) {
        if let Err(e) = crate::service::release_opencode_mcp(db, Path::new(&path), child.session_id.as_deref()).await {
            db.log_error("children.release_mcp", &format!("{child_id}: {e:#}"));
        }
    }
    children.get(child_id)
}

/// Interrupts the parent's children that are at work (the parent was stopped). Returns the ones interrupted.
pub async fn stop_children(agents: &AgentService, db: &Db, parent: &str) -> Result<Vec<String>> {
    let mut stopped = Vec::new();
    for child in ChildService::new(db).list(parent)? {
        if let (Some(id), Some(SessionState::Working | SessionState::Waiting)) = (&child.session_id, child.session_state) {
            match agents.interrupt(id).await {
                Ok(()) => stopped.push(id.clone()),
                // One child that cannot be reached does not keep the others running.
                Err(e) => db.log_error("agents.children.stop", &format!("{id}: {e:#}")),
            }
        }
    }
    Ok(stopped)
}

#[cfg(test)]
mod tests {
    use super::super::service::tests::session;
    use super::*;
    use crate::claude::sidecar::testing::fake_sidecar;
    use crate::claude::ClaudeAdapter;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    /// Makes plain folders under `root` and remembers what was removed; `dirty` ones refuse without force.
    struct FakeWorktrees {
        db: Db,
        root: PathBuf,
        removed: Mutex<Vec<(String, bool)>>,
        dirty: bool,
    }

    impl Worktrees for FakeWorktrees {
        fn create(&self, _repo: &Path, branch: &str, base: &str) -> Result<cockpit_core::project::Worktree> {
            let path = self.root.join(branch.replace('/', "-"));
            std::fs::create_dir_all(&path)?;
            // The row ops' WorkspaceService would insert: sessions.workspace_id refers to it.
            self.db.conn()?.execute("INSERT INTO workspaces (id, kind, path, branch, created_at) VALUES (?1, 'worktree', ?2, ?3, 'now')", rusqlite::params![format!("ws:{branch}:{base}"), path.to_string_lossy(), branch])?;
            Ok(cockpit_core::project::Worktree { workspace_id: format!("ws:{branch}:{base}"), path: path.to_string_lossy().into_owned(), branch: branch.to_owned() })
        }
        fn remove(&self, workspace_id: &str, force: bool) -> Result<()> {
            anyhow::ensure!(force || !self.dirty, "worktree has uncommitted changes: notes.txt");
            self.removed.lock().unwrap().push((workspace_id.to_owned(), force));
            Ok(())
        }
    }

    /// The workspaces it made, as ops' `ProjectHost` reads them; no projects.
    impl cockpit_core::project::ProjectContext for FakeWorktrees {
        fn place(&self, project_id: &str, _create: bool) -> Result<cockpit_core::project::SessionPlace> {
            anyhow::bail!("no project {project_id} in this test")
        }
        fn workspace(&self, workspace_id: &str) -> Result<cockpit_core::project::SessionPlace> {
            let (path, branch): (String, String) = self.db.conn()?.query_row("SELECT path, branch FROM workspaces WHERE id = ?1", [workspace_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(cockpit_core::project::SessionPlace { cwd: Some(path), workspace_id: Some(workspace_id.to_owned()), branch: Some(branch), ..Default::default() })
        }
        fn brief(&self, project_id: &str, _place: &cockpit_core::project::SessionPlace) -> Result<cockpit_core::project::SessionBrief> {
            anyhow::bail!("no project {project_id} in this test")
        }

        fn repo_notes(&self, _cwd: &std::path::Path, _place: &cockpit_core::project::SessionPlace) -> Result<Option<String>> {
            Ok(None)
        }
    }

    fn repo(dir: &Path) -> PathBuf {
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        for args in [&["init", "-q", "-b", "trunk"][..], &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "first"]] {
            git(&repo, args).unwrap();
        }
        repo
    }

    #[tokio::test]
    async fn children_start_in_their_own_worktrees_up_to_the_cap_and_are_cleaned_up_when_archived() {
        let counter = Arc::new(AtomicUsize::new(0));
        let ids = counter.clone();
        let (sidecar, mut peer) = fake_sidecar(move |method, _| match method {
            "start" => Ok(json!({ "sessionId": format!("child-{}", ids.fetch_add(1, Ordering::SeqCst) + 1) })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let fake = Arc::new(FakeWorktrees { db: db.clone(), root: dir.path().join("wt"), removed: Mutex::default(), dirty: false });
        let agents = AgentService::new(db.clone(), fake.clone(), Some(Arc::new(ClaudeAdapter::new(dir.path().join("projects"), sidecar))), vec![]);
        let repo = repo(dir.path());
        session(&db, "parent", SessionState::Working, Some(&repo.to_string_lossy()));
        let worktrees: Arc<dyn Worktrees> = fake.clone();
        let reviewer = crate::profiles::ProfileService::new(&db).find("Reviewer").unwrap();

        // From the UI: started at once, with the profile applied and the nesting recorded.
        let first = spawn_now(&agents, &db, worktrees.clone(), &NewChild { parent_session_id: "parent".into(), task: "Review the login change".into(), profile: Some(reviewer.id.clone()), ..Default::default() }).await.unwrap();
        assert_eq!((first.state, first.session_id.as_deref(), first.profile_name.as_deref()), (ChildState::Started, Some("child-1"), Some("Reviewer")));
        let branch = first.branch.clone().unwrap();
        assert!(branch.starts_with("child/review-the-login-change-"), "{branch}");
        assert_eq!(first.workspace_id.as_deref(), Some(format!("ws:{branch}:trunk").as_str()), "cut from the parent's branch");
        let start = peer.requests.recv().await.unwrap();
        // The folder as the system names it (the launcher canonicalizes: /var is /private/var here).
        assert_eq!(start["params"]["cwd"].as_str().map(PathBuf::from), Some(Path::new(first.worktree_path.as_deref().unwrap()).canonicalize().unwrap()));
        assert!(start["params"]["prompt"].as_str().unwrap().starts_with("Review the login change\n\n(You are a child session"));
        assert_eq!(start["params"]["disallowedTools"], json!(["Edit", "MultiEdit", "Write", "NotebookEdit"]));
        assert!(start["params"]["appendSystemPrompt"].as_str().unwrap().contains("reviewing"));
        let row: (Option<String>, Option<String>, Option<String>) = db.conn().unwrap().query_row("SELECT parent_session_id, workspace_id, branch FROM sessions WHERE id = 'child-1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(row, (Some("parent".into()), first.workspace_id.clone(), Some(branch)));

        // From the agent: queued requests are started by the drain; the cap stops the fourth.
        let children = ChildService::new(&db);
        children.request(&NewChild { parent_session_id: "parent".into(), task: "two".into(), profile: None, ..Default::default() }, None, ModelSource::User).unwrap();
        children.request(&NewChild { parent_session_id: "parent".into(), task: "three".into(), profile: None, ..Default::default() }, None, ModelSource::User).unwrap();
        let fourth = spawn_now(&agents, &db, worktrees.clone(), &NewChild { parent_session_id: "parent".into(), task: "four".into(), profile: None, ..Default::default() }).await.unwrap_err().to_string();
        assert!(fourth.contains("limit is 3"), "{fourth}");
        let drained = drain(&agents, &db, worktrees.clone()).await.unwrap();
        assert_eq!(drained.iter().map(|c| (c.state, c.session_id.clone().unwrap())).collect::<Vec<_>>(), [(ChildState::Started, "child-2".to_owned()), (ChildState::Started, "child-3".to_owned())]);
        assert_eq!(children.links().unwrap().iter().find(|l| l.session_id == "parent").unwrap().child_ids, ["child-1", "child-2", "child-3"]);

        // Stopping the parent interrupts the children still at work.
        assert_eq!(stop_children(&agents, &db, "parent").await.unwrap().len(), 3);

        // Archiving a child removes its worktree on the next sweep, and only its own. A chat tidy archive (a rule's) is one too.
        assert!(cleanup(&db, worktrees.clone()).await.unwrap().is_empty());
        cockpit_core::archive::ArchiveService::new(&db).archive(cockpit_core::archive::Archivable::Session, "child-1", cockpit_core::types::ArchivedBy::Rule, Some(cockpit_core::types::ArchiveReason::MergedUntouched)).unwrap();
        // Still at work in it: kept, whatever archived it. Once it rests, the next sweep removes it.
        let kept = cleanup(&db, worktrees.clone()).await.unwrap();
        assert_eq!((kept.len(), kept[0].worktree_removed, fake.removed.lock().unwrap().len()), (1, false, 0));
        session(&db, "child-1", SessionState::Idle, None);
        let cleaned = cleanup(&db, worktrees.clone()).await.unwrap();
        assert_eq!((cleaned.len(), cleaned[0].worktree_removed), (1, true));
        assert_eq!(fake.removed.lock().unwrap().as_slice(), [(first.workspace_id.clone().unwrap(), false)]);
        assert!(cleanup(&db, worktrees).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_child_starts_with_the_model_and_images_it_was_asked_for() {
        let (sidecar, mut peer) = fake_sidecar(|method, _| match method {
            "start" => Ok(json!({ "sessionId": "child-1" })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let fake = Arc::new(FakeWorktrees { db: db.clone(), root: dir.path().join("wt"), removed: Mutex::default(), dirty: false });
        let agents = AgentService::new(db.clone(), fake.clone(), Some(Arc::new(ClaudeAdapter::new(dir.path().join("projects"), sidecar))), vec![]);
        let worktrees: Arc<dyn Worktrees> = fake;
        session(&db, "parent", SessionState::Working, Some(&repo(dir.path()).to_string_lossy()));
        let image = dir.path().join("shot.png");
        std::fs::write(&image, b"png").unwrap();
        let new = NewChild { parent_session_id: "parent".into(), task: "look".into(), model: Some(" claude-sonnet-4-5 ".into()), images: vec![image.to_string_lossy().into_owned()], ..Default::default() };
        let child = spawn_now(&agents, &db, worktrees, &new).await.unwrap();
        assert_eq!((child.state, child.model.as_deref(), child.images.len()), (ChildState::Started, Some("claude-sonnet-4-5"), 1));
        let start = peer.requests.recv().await.unwrap();
        assert_eq!(start["params"]["model"].as_str(), Some("claude-sonnet-4-5"));
        assert_eq!(start["params"]["attachments"].as_array().map(Vec::len), Some(1), "{start}");
    }

    #[tokio::test]
    async fn a_child_that_cannot_start_says_why_and_a_dirty_worktree_is_kept() {
        let (sidecar, _peer) = fake_sidecar(|method, _| match method {
            "start" => Ok(json!({ "sessionId": "child-1" })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let fake = Arc::new(FakeWorktrees { db: db.clone(), root: dir.path().join("wt"), removed: Mutex::default(), dirty: true });
        let agents = AgentService::new(db.clone(), fake.clone(), Some(Arc::new(ClaudeAdapter::new(dir.path().join("projects"), sidecar))), vec![]);
        let worktrees: Arc<dyn Worktrees> = fake.clone();
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        session(&db, "loose", SessionState::Working, Some(&plain.to_string_lossy()));
        let refused = spawn_now(&agents, &db, worktrees.clone(), &NewChild { parent_session_id: "loose".into(), task: "x".into(), profile: None, ..Default::default() }).await.unwrap_err().to_string();
        assert!(refused.contains("is not in a git repository"), "{refused}");
        let listed = ChildService::new(&db).list("loose").unwrap();
        assert_eq!((listed[0].state, listed[0].error.is_some()), (ChildState::Failed, true));
        assert_eq!(ChildService::new(&db).running("loose").unwrap(), 0, "a failed start frees its slot");
        // The parent's problem (attention feed, its banner) and its news, not only the child's row.
        let problem: (String, String) = db.conn().unwrap().query_row("SELECT origin, message FROM errors WHERE session_id = 'loose'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(problem.0, super::super::service::CHILD_START_PROBLEM);
        assert!(problem.1.starts_with("Child session for \"x\" could not be started: ") && problem.1.contains("is not in a git repository"), "{}", problem.1);
        let notes = cockpit_core::next_turn::NextTurnService::new(&db).pending("loose").unwrap();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].1 == cockpit_core::next_turn::NoteKind::Child && notes[0].2.contains("is not in a git repository"), "{notes:?}");

        session(&db, "parent", SessionState::Working, Some(&repo(dir.path()).to_string_lossy()));
        let child = spawn_now(&agents, &db, worktrees.clone(), &NewChild { parent_session_id: "parent".into(), task: "edit".into(), profile: None, ..Default::default() }).await.unwrap();
        assert!(remove_worktree(&db, worktrees.clone(), &child.id, false).await.unwrap_err().to_string().contains("still working"));
        session(&db, "child-1", SessionState::Background, None);
        assert!(remove_worktree(&db, worktrees.clone(), &child.id, false).await.unwrap_err().to_string().contains("still working"), "background tasks run in the worktree");
        cockpit_core::archive::ArchiveService::new(&db).archive(cockpit_core::archive::Archivable::Session, "child-1", cockpit_core::types::ArchivedBy::User, None).unwrap();
        session(&db, "child-1", SessionState::Idle, None);
        // A fork opened in the same folder is still there after the child is archived.
        session(&db, "fork", SessionState::Idle, child.worktree_path.as_deref());
        SessionService::new(&db).set_field("fork", "workspace_id", child.workspace_id.as_deref()).unwrap();
        let kept = cleanup(&db, worktrees.clone()).await.unwrap();
        assert_eq!((kept[0].worktree_removed, kept[0].error.as_deref()), (false, Some("worktree has uncommitted changes: notes.txt")));
        assert!(cleanup(&db, worktrees.clone()).await.unwrap().is_empty(), "not retried until the user decides");
        // A fork at work in the folder (it has no workspace row, only the folder) keeps the worktree, and the child says why.
        session(&db, "busy-fork", SessionState::Working, child.worktree_path.as_deref());
        assert!(remove_worktree(&db, worktrees.clone(), &child.id, false).await.unwrap_err().to_string().contains("session busy-fork is at work"));
        assert!(remove_worktree(&db, worktrees, &child.id, true).await.unwrap().worktree_removed);
        assert_eq!(fake.removed.lock().unwrap().last().unwrap().1, true);
    }

    #[test]
    fn a_childs_saved_images_are_deleted_and_nothing_outside_child_images() {
        let (dir, db) = super::super::service::tests::db();
        session(&db, "parent", SessionState::Working, Some("/repo"));
        let home = dir.path().join("home");
        let saved = home.join("child-images").join("abc");
        let other = home.join("child-images").join("other");
        let outside = dir.path().join("mine");
        for d in [&saved, &other, &outside] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("pasted-1.png"), b"png!").unwrap();
        }
        for f in [saved.join("pasted-2.png"), home.join("child-images").join("loose.png"), home.join("child-images").join("pasted-1.png"), home.join("pasted-1.png")] {
            std::fs::write(f, b"png!").unwrap();
        }
        let path = |p: PathBuf| p.to_string_lossy().into_owned();
        let images = vec![
            path(saved.join("pasted-1.png")),
            path(saved.join("pasted-2.png")),
            path(outside.join("pasted-1.png")),
            path(home.join("child-images").join("loose.png")),
            path(home.join("child-images").join("..").join("pasted-1.png")),
            path(other.join("..").join("pasted-1.png")),
        ];
        let child = ChildService::new(&db).request(&NewChild { parent_session_id: "parent".into(), task: "look".into(), images, ..Default::default() }, None, ModelSource::User).unwrap();
        remove_saved_images(&db, &home, &child);
        assert!(!saved.exists());
        assert!(other.join("pasted-1.png").exists() && outside.join("pasted-1.png").exists() && home.join("child-images").join("loose.png").exists());
        assert!(home.join("pasted-1.png").exists() && home.join("child-images").join("pasted-1.png").exists());
    }
}
