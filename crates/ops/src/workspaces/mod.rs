//! Git worktrees for work items: create, list, remove, and provision untracked files.
pub mod service;
pub mod store;
pub mod types;

pub use service::WorkspaceService;
pub use types::{CreateWorktree, Workspace};
