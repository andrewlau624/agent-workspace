//! The attention feed as the app and the CLI read it: the core sources (`cockpit_core::attention`)
//! plus this crate's (GitHub checks and reviews, failed automation runs, repository sync).
pub mod service;
pub mod sources;

pub use service::FeedService;
pub use sources::{AutomationSource, GithubSource, SyncSource, OPS_SOURCES};
