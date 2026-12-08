//! Child sessions: a session starts others, each in its own worktree. See `service.rs` and `run.rs`.
pub mod run;
pub mod service;
pub mod types;

pub use service::ChildService;

#[cfg(test)]
mod mcp_tests;
