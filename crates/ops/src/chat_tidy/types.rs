use cockpit_core::types::ArchiveReason;
use serde::Serialize;

/// A chat one sweep archived, and why.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TidiedChat {
    pub session_id: String,
    pub reason: ArchiveReason,
}
