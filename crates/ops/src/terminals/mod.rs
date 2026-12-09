//! PTY-backed terminals for the app, and the commands "Run…" offers in each repo. No Tauri types here: output arrives
//! on a channel.
pub mod service;
pub mod store;
pub mod types;

pub use service::{TerminalCommandService, TerminalService};
pub use types::{Attached, CommandSource, CommandSuggestion, OpenTerminal, RepoCommands, TerminalEvent, TerminalInfo};
