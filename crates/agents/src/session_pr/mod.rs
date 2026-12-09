//! The pull requests each session opened or pushed to, read from the `pr-link` records Claude Code writes into its
//! transcript. Most chats start in a scratch folder and `cd` into a clone, so their folder never finds their PRs;
//! these records do. The app's background loop keeps them current (`SessionPrService::scan`) and hands them to the ops
//! crate (a session's PRs, following the PR's repo).
pub mod service;
pub mod store;
pub mod types;

pub use service::SessionPrService;
pub use types::SessionPrLink;
