//! Each repo's setup recipe: the commands the app runs in every worktree it makes for the repo (install
//! dependencies), and what a session working in the repo is told (how to test and lint, notes). Stored in the
//! app's database, keyed by repo; edited under Settings → Repositories.
pub mod service;
pub mod store;
pub mod types;

pub use service::RepoSetupService;
pub use types::{RepoSetup, SetupState, SetupStep, SetupStepKind, WorktreeSetup};
