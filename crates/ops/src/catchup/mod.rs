//! "What happened while I was away": one read over sessions, the inbox, artifacts, GitHub
//! events, workflow runs and applied learnings since a moment, grouped by project.
pub mod service;
pub mod types;

pub use service::CatchUpService;
pub use types::{CatchUp, CatchUpEntry, CatchUpGroup, CatchUpKind};
