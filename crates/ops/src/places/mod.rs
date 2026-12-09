//! Where a session can run or open a terminal: the folders the app knows for it, and every worktree
//! git lists for the repos those folders belong to.
pub mod service;
pub mod store;
pub mod types;

pub use service::PlaceService;
pub use types::{Place, PlaceKind, PlacePullRequest, RepoPlaces, SessionPullRequests};
