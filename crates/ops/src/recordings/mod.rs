//! Verify runs and their step recordings.
pub mod process;
pub mod service;
pub mod store;
pub mod types;

pub use service::{remove_for, AgentLauncher, ClaudePlaywright, RecordingService};
pub use types::*;
