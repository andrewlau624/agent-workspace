//! GitHub polling through `gh api` with ETag conditional requests; work items and events.
pub mod api;
pub mod service;
pub mod store;
pub mod types;

pub use api::{FakeGithub, GhCli};
pub use service::GithubService;
pub use types::{ApiResponse, GithubApi, GithubEvent, GithubEventKind, SyncReport};
