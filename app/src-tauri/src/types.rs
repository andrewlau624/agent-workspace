//! Shapes that exist only at the app boundary. Everything else crosses as the
//! `cockpit_core` structs themselves; app/src/types.ts mirrors both by hand.
use cockpit_agents::types::PermissionMode;
use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    pub cockpit_home: String,
    pub db_path: String,
}

/// What the new-session dialog sends. `cwd: None` starts the session in a scratch folder.
#[derive(Debug, Clone, Deserialize)]
pub struct StartSessionRequest {
    pub harness: Harness,
    pub cwd: Option<String>,
    pub prompt: String,
    pub model: Option<String>,
    pub permission_mode: Option<PermissionMode>,
    /// The project the session belongs to. Without `cwd` the session starts where the project
    /// works: its primary worktree (created if missing) or primary folder, with the project's other
    /// worktrees and folders as additional directories.
    pub work_item_id: Option<String>,
    pub workspace_id: Option<String>,
    /// More folders the agent may work in.
    #[serde(default)]
    pub additional_dirs: Vec<String>,
    /// Images and PDFs sent with the first prompt (Claude Code).
    #[serde(default)]
    pub attachments: Vec<cockpit_agents::types::Attachment>,
    /// The agent profile to start from. What the request itself names (model, permission mode) wins over the profile.
    #[serde(default)]
    pub profile_id: Option<String>,
    /// Connectors left out of this session only (the composer's choice). Their processes are not started.
    #[serde(default)]
    pub connectors_off: Vec<String>,
}

/// A note the user writes: into a project, kept from a session, or on its own.
#[derive(Debug, Clone, Deserialize)]
pub struct NewNote {
    pub title: String,
    pub markdown: String,
    pub work_item_id: Option<String>,
    /// The session it was kept from (a selected assistant message, say).
    pub session_id: Option<String>,
}

/// Event name the watcher emits when another connection changed the database.
pub const DB_CHANGED: &str = "cockpit://db-changed";

/// The `DB_CHANGED` payload: the tables (`cockpit_core::changes` topics) whose rows changed since the last event.
#[derive(Debug, Clone, Serialize)]
pub struct DbChanged {
    pub topics: Vec<String>,
}
