//! How a hosted session's stops are read from its harness: a failed turn's typed fields and a closed
//! process become one `cockpit_core::lifecycle::Stop` (the transition itself lives in core, shared
//! with the workflows). The async parts (retries, the resume turn, telling parents about children)
//! are on `AgentService` (`service/lifecycle.rs`).
pub mod classify;
pub mod types;

pub use classify::{close_stop, turn_stop};
pub use types::{AssistantError, CloseReason, TurnFailure};
