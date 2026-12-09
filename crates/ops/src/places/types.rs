use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// What a place is to the session or project it was listed for: `folder`, a folder the app knows for it (a
    /// session's folder, a project's worktree or folder) that is not a main checkout; `clone`, a repo's main checkout
    /// (the first worktree git lists); `worktree`, another worktree git lists for one of its repos.
    PlaceKind { Folder, Clone, Worktree }
);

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
    pub kind: PlaceKind,
    /// The session's pull request whose head branch is checked out here. Only `PlaceService::for_terminal` fills it.
    pub pull_request: Option<PlacePullRequest>,
}

/// A pull request checked out in a place.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlacePullRequest {
    /// The tracked work item.
    pub id: String,
    pub number: i64,
}

/// Every worktree of one linked repo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RepoPlaces {
    /// `owner/name`.
    pub repo: String,
    /// Its main checkout first, then the other worktrees in the order git lists them.
    pub places: Vec<Place>,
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
