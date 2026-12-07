//! Connectors: MCP servers through the Claude CLI, GitHub through `gh`. See `service.rs`.
pub mod catalog;
pub mod service;
pub mod types;

pub use service::{CliRunner, ConnectorService, SystemCli};
