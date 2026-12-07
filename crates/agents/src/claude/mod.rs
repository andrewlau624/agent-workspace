//! Claude Code: transcripts (observe), the Agent SDK sidecar (drive), hook events (terminal sessions).
pub mod adapter;
pub mod hooks;
pub mod owner;
pub mod sidecar;
pub mod transcript;

pub use adapter::ClaudeAdapter;
