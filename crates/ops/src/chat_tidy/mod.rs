//! Archiving finished chats on its own: side chats whose pull requests are done and that the user never wrote to,
//! and chats that finished and went quiet. Runs after each GitHub sync (`app/src-tauri/src/background.rs`).
pub mod service;
pub mod types;

pub use service::ChatTidyService;
pub use types::TidiedChat;
