//! What starting a session needs from the project side, as traits. The ops crate owns projects and
//! worktrees and implements them; the agents crate (which cannot depend on ops) starts sessions
//! through them. The app and the CLI hand ops' implementation to the agents crate.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Where a session of a project runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionPlace {
    /// The primary repo's worktree, else the primary folder. `None`: a scratch folder.
    pub cwd: Option<String>,
    pub workspace_id: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    /// The project's other worktrees and folders, given to the agent as additional directories.
    pub additional_dirs: Vec<String>,
    /// The repos of the project that could not be used (no clone linked, branch unknown), why, and what to do.
    pub warnings: Vec<crate::remedy::Problem>,
}

/// What a session of a project is told about it when it starts, whichever way it was started.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionBrief {
    /// The project's issues and pull requests, its other sources and artifacts, and where the session runs.
    pub text: String,
    /// `COCKPIT_WORK_ITEM_ID`, and `COCKPIT_WORK_ITEM_URL` when the project has one.
    pub env: BTreeMap<String, String>,
}

/// A git worktree made for a session.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Worktree {
    pub workspace_id: String,
    pub path: String,
    pub branch: String,
}

/// The project facts a session start needs. Implemented by ops (`work_items::ProjectHost`).
pub trait ProjectContext: Send + Sync {
    /// Where a new session of the project runs. With `create`, missing worktrees are made first;
    /// a repo that cannot be used is reported in `warnings` and left out.
    fn place(&self, project_id: &str, create: bool) -> Result<SessionPlace>;
    /// The worktree `workspace_id` as a place (its folder, repo and branch).
    fn workspace(&self, workspace_id: &str) -> Result<SessionPlace>;
    /// What a session of the project running at `place` is told about it, and its environment.
    fn brief(&self, project_id: &str, place: &SessionPlace) -> Result<SessionBrief>;
    /// What a session outside any project, working in `cwd` (at `place`), is told about its repo: the repo's setup
    /// notes. `None` when `cwd` is in no repo, or the repo has no recipe.
    fn repo_notes(&self, cwd: &Path, place: &SessionPlace) -> Result<Option<String>>;
}

/// Worktrees for child sessions. Implemented by ops (`work_items::ProjectHost`).
pub trait Worktrees: Send + Sync {
    /// A new worktree of the repository `repo_path` is in, on a new branch `branch` cut from `base`.
    /// It belongs to no project: a child's worktree must not become its project's own worktree.
    fn create(&self, repo_path: &Path, branch: &str, base: &str) -> Result<Worktree>;
    /// Removes it. Without `force` a worktree with uncommitted work is refused.
    fn remove(&self, workspace_id: &str, force: bool) -> Result<()>;
}

/// What `WorkItemService::start` asks its host to start: the intent only. Where the session runs,
/// what it is told about the project and its environment are resolved by the host's launcher.
#[derive(Debug, Clone, PartialEq)]
pub struct StartRequest {
    pub work_item_id: String,
    pub prompt: String,
    /// The session row's title.
    pub title: String,
}

/// Starts an agent session and returns its id. Implemented by whoever hosts agents.
pub trait SessionStarter {
    fn start(&self, request: &StartRequest) -> Result<String>;
}
