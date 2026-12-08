use serde::{Deserialize, Serialize};

/// A folder a session can run in, or open a terminal in.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Place {
    /// Absolute and canonical.
    pub path: String,
    /// The repo it is a checkout of, as `Workspace::repo` names it (`owner/name` of a GitHub
    /// origin, else the main checkout's directory name). `None`: not in a git repo.
    pub repo: Option<String>,
    /// The branch checked out there. `None` outside git or on a detached HEAD.
    pub branch: Option<String>,
    /// `name · branch` for a checkout, the folder's name otherwise.
    pub label: String,
    /// The app's workspace row for this folder, when it has one.
    pub workspace_id: Option<String>,
    /// The session's own folder (always false for a project's places).
    pub is_cwd: bool,
}

/// The pull requests of one session, by id, in `PlaceService::pull_requests` order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionPullRequests {
    pub session_id: String,
    pub pull_request_ids: Vec<String>,
    /// The branch checked out in the session's own folder when it is not its repo's default branch
    /// (git's `origin/HEAD`). `None` on the default branch, outside git, on a detached HEAD, or when
    /// the repo has no `origin/HEAD` to compare with.
    pub feature_branch: Option<String>,
}
