//! The session inspector: what a session loaded, what is in its context window, what it spent and
//! which tools it ran. Built from the Claude Code transcript and the cockpit database, plus the
//! running Claude Code process for sessions the app is hosting. Nothing here calls a model.
pub mod service;
pub mod store;
pub mod transcript;
pub mod types;

pub use service::{InspectService, LiveData};
pub use types::{Applied, Effort, InspectUpdate, ModelInfo, SessionInspection, SettingChange};
