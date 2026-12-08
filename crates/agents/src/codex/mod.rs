//! Codex (OpenAI's Codex CLI, signed in with ChatGPT or an API key): JSON-RPC over stdio against
//! one `codex app-server` process the app starts.
pub mod adapter;
pub mod client;

pub use adapter::CodexAdapter;
