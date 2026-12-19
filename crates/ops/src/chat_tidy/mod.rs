//! Archiving finished chats on its own: side chats whose pull requests are done and that the user never wrote to,
//! and chats that finished and went quiet. Runs after a GitHub sync that saw a pull request change state, and hourly (`SweepSchedule`, `app/src-tauri/src/background.rs`).
pub mod schedule;
mod scratch;
pub mod service;
pub mod types;

pub use schedule::SweepSchedule;
pub use service::ChatTidyService;
pub use types::TidiedChat;
