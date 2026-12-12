//! Connectors: MCP servers through the Claude CLI, GitHub through `gh`. See `service.rs`.
pub mod attention;
pub mod catalog;
pub mod live;
pub mod memory;
pub mod policy;
pub mod preflight;
pub mod service;
pub mod signin;
pub mod types;
pub mod usage;

pub use attention::ConnectorHealthSource;
pub use service::{CliRunner, ConnectorService, SystemCli};
