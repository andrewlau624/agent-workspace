//! PTY-backed terminals for the app. No Tauri types here: output arrives on a channel.
pub mod service;
pub mod types;

pub use service::TerminalService;
pub use types::{Attached, OpenTerminal, TerminalEvent, TerminalInfo};
