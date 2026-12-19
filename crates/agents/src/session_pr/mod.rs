//! Reads the `pr-link` records Claude Code writes into each transcript (the session opened, pushed to or commented on a
//! pull request) and records them as core's session links (`cockpit_core::session_links`). Most chats start in a
//! scratch folder and `cd` into a clone, so their folder never finds their PRs; these records do. The app's background
//! loop keeps them current (`SessionPrService::scan`).
pub mod service;
pub mod store;
pub mod types;

pub use service::{SessionPrService, UnlocatedTranscripts};
