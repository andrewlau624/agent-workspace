//! Sessions waiting on a pull request's CI checks. The MCP tool `watch_checks` records the watch; the app's GitHub
//! poll asks the ops crate whether the checks finished and, when they did, tells the session once
//! (`AgentService::settle_check_watch`), so no agent holds its turn polling CI.
pub mod service;
pub mod store;
pub mod types;

pub use service::CheckWatchService;
