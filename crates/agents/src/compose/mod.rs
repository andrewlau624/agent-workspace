//! What the composer needs that Claude Code's SDK has no call for: file suggestions for `@`,
//! the prompt history of a folder, and where a conversation was rewound to.
pub mod files;
pub mod store;

pub use files::{file_suggest, FileSuggestion};
pub use store::PromptEntry;
