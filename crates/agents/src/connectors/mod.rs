//! Connectors: MCP servers through the Claude CLI, GitHub through `gh`. See `service.rs`.
pub mod catalog;
pub mod live;
pub mod memory;
pub mod policy;
pub mod preflight;
pub mod service;
pub mod types;
pub mod usage;

pub use service::{CliRunner, ConnectorService, SystemCli};
