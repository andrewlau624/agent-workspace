//! Where the UI should go for a thing a backend list names (a search hit, a catch-up entry).
use serde::{Deserialize, Serialize};

/// A place in the app. `work_item_id` is the project the thing belongs to, when it has one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NavTarget {
    Project { work_item_id: String },
    Session { session_id: String, work_item_id: Option<String> },
    Artifact { artifact_id: String, work_item_id: Option<String>, session_id: Option<String> },
    /// A note or link box on a project's canvas.
    Canvas { work_item_id: String, node_id: String },
    /// An open inbox item, answerable in place with `inbox_answer`.
    Inbox { inbox_item_id: String, session_id: Option<String>, work_item_id: Option<String> },
    WorkflowRun { workflow: String, run_id: String },
    Learnings,
    /// Something that only lives outside the app (a GitHub comment, a check run).
    Url { url: String, work_item_id: Option<String> },
}
