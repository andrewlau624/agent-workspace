//! Shapes that exist only at the app boundary. Everything else crosses as the
//! `cockpit_core` structs themselves; app/src/types.ts mirrors both by hand.
use cockpit_agents::types::PermissionMode;
use cockpit_core::text_enum;
use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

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
    pub work_item_id: Option<String>,
    pub workspace_id: Option<String>,
}

text_enum!(ArtifactKind { Markdown, Mermaid });

/// A row of core's `artifacts` table.
#[derive(Debug, Clone, Serialize)]
pub struct Artifact {
    pub id: String,
    pub work_item_id: Option<String>,
    pub session_id: Option<String>,
    pub title: String,
    pub kind: ArtifactKind,
    pub path: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArtifactContent {
    pub artifact: Artifact,
    pub content: String,
}

/// Event name the watcher emits when another connection changed the database.
pub const DB_CHANGED: &str = "cockpit://db-changed";
