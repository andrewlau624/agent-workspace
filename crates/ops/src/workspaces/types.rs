use cockpit_core::types::WorkspaceKind;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Workspace {
    pub id: String,
    pub kind: WorkspaceKind,
    pub path: Option<String>,
    /// `owner/name` when the clone has a GitHub origin, else the clone's directory name.
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub work_item_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct CreateWorktree {
    /// Any path inside the local clone.
    pub repo_path: PathBuf,
    pub work_item_id: Option<String>,
    /// Branch to check out. Created from `base` when it exists neither locally nor on origin.
    /// Defaults to a name derived from the work item.
    pub branch: Option<String>,
    /// Defaults to origin's default branch, then `main`/`master`, then the current branch.
    pub base: Option<String>,
    /// `git fetch origin` first, so a PR's head branch is known.
    pub fetch: bool,
    /// A pull request number whose head is fetched into `branch` first (`pull/<n>/head`): the way
    /// to get the branch of a pull request that comes from a fork, which `origin` does not have.
    pub fetch_pull: Option<i64>,
}

/// The work item fields a branch name is derived from.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkItemRef {
    pub id: String,
    pub title: String,
    pub number: Option<i64>,
}
