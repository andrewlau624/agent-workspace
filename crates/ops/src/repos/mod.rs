//! Linked repositories: one list of the GitHub repos the app polls, each with the local clone
//! worktrees are cut from. The list lives in `github_repos`; `[github] repos` and
//! `[workspaces.repos]` in config.toml (the older, hand-edited way) are still read and imported.
pub mod service;
pub mod types;

pub use service::RepoService;
pub use types::{GithubStatus, LinkOutcome, LinkedRepo};
