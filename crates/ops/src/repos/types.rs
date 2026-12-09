use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LinkedRepo {
    /// `owner/name`.
    pub repo: String,
    /// The local clone. `None` for a repo that config.toml lists without one: it is polled, but
    /// nothing can be started in it until its folder is added.
    pub path: Option<String>,
    pub added_at: Option<String>,
    /// The last sync attempt, and the last one that worked.
    pub last_synced_at: Option<String>,
    pub last_ok_at: Option<String>,
    /// Why the last sync of this repo failed; `None` when it worked.
    pub last_error: Option<String>,
    /// Open issues and pull requests tracked in it.
    pub open_items: i64,
}

/// What a "Repositories" screen shows.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GithubStatus {
    pub repos: Vec<LinkedRepo>,
    /// The GitHub login the last sync ran as.
    pub login: Option<String>,
    pub last_synced_at: Option<String>,
    /// A failure that stopped the whole sync (`gh` missing or not logged in, a bad config.toml);
    /// per-repo failures are on the repos.
    pub last_error: Option<String>,
}

/// What linking a git checkout came to.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkOutcome {
    Linked(LinkedRepo),
    /// A git checkout with no `origin` remote.
    NoOrigin { root: PathBuf },
    /// A git checkout whose `origin` is not on GitHub.
    NotGithub { root: PathBuf, remote: String },
}
