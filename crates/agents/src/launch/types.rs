//! What a caller asks the launcher for (`LaunchSpec`), what is saved per session (`LaunchRecord`)
//! and what comes back (`Launched`).
use crate::inspect::types::Effort;
use crate::types::{Attachment, PermissionMode};
use cockpit_core::remedy::Problem;
use cockpit_core::sessions::Session;
use cockpit_core::types::{Harness, SessionOrigin, StartedBy};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Where the session runs, as the caller chose it.
#[derive(Debug, Clone, PartialEq)]
pub enum LaunchFolder {
    /// The worktree `LaunchSpec::workspace_id` when one is named, else where the project works
    /// (missing worktrees are made), else a fresh scratch folder.
    Auto,
    /// A fresh scratch folder on purpose, also for a project's session. Takes no `workspace_id`.
    Scratch,
    /// This folder (`~` is the home folder).
    Path(PathBuf),
}

/// One session start: the intent only. Everything else (where it runs, what it is told about its
/// project, its environment and folders, profile, connectors, model and mode) is resolved by the
/// launcher, the same way for every caller.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub harness: Harness,
    pub prompt: String,
    /// Images and PDFs sent with the first prompt.
    pub attachments: Vec<Attachment>,
    pub project_id: Option<String>,
    pub folder: LaunchFolder,
    /// A worktree the session runs in (its repo and branch go on the row).
    pub workspace_id: Option<String>,
    pub profile_id: Option<String>,
    /// The session that started this one (a child).
    pub parent_session_id: Option<String>,
    pub origin: SessionOrigin,
    /// What asked for it (the composer, a project's Start, the CLI, a parent session), kept on the row.
    pub started_by: StartedBy,
    /// The row's title; `None` leaves it to the harness's own name for the session.
    pub title: Option<String>,
    /// Chosen explicitly for this session; `None`: the profile's, else the user's default.
    pub model: Option<String>,
    pub permission_mode: Option<PermissionMode>,
    pub effort: Option<Effort>,
    /// Connectors left out of this session only (the composer's "not this time").
    pub connectors_off: Vec<String>,
    /// Environment besides the project's (`COCKPIT_WORK_ITEM_*`); wins over it.
    pub env: BTreeMap<String, String>,
    /// Folders the user picked besides the project's.
    pub extra_dirs: Vec<String>,
    /// MCP servers instead of the cockpit's own (`cockpit sessions start --mcp-config`).
    pub mcp_servers: Option<Value>,
    /// Built-in tool allowlist (`cockpit sessions start --no-tools` gives `Some(vec![])`).
    pub tools: Option<Vec<String>>,
}

impl LaunchSpec {
    /// Every caller names what started the session: there is no default to fall back on.
    pub fn new(harness: Harness, started_by: StartedBy, prompt: impl Into<String>) -> Self {
        LaunchSpec {
            harness,
            prompt: prompt.into(),
            attachments: vec![],
            project_id: None,
            folder: LaunchFolder::Auto,
            workspace_id: None,
            profile_id: None,
            parent_session_id: None,
            origin: SessionOrigin::App,
            started_by,
            title: None,
            model: None,
            permission_mode: None,
            effort: None,
            connectors_off: vec![],
            env: BTreeMap::new(),
            extra_dirs: vec![],
            mcp_servers: None,
            tools: None,
        }
    }
}

/// The profile a session was started from, as it was then.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LaunchProfile {
    pub id: String,
    pub name: String,
}

/// Everything a session was started with, saved once per session (`session_launches`). A reopen
/// starts the session from it again and a fork copies it; settings changed since (model, mode,
/// effort, connectors, paused connectors, the project's folders) are read live over it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LaunchRecord {
    pub harness: Harness,
    pub origin: SessionOrigin,
    /// `None` in records saved before it was kept.
    #[serde(default)]
    pub started_by: Option<StartedBy>,
    pub cwd: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub profile: Option<LaunchProfile>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<PermissionMode>,
    #[serde(default)]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub thinking_off: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub append_system_prompt: Option<String>,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// The profile's removed tools and read-only edit tools. Tools a connector policy removed are in `tools_off`.
    #[serde(default)]
    pub disallowed_tools: Vec<String>,
    /// Connectors off for this session's own reasons (session, profile, project); a global pause is read at each start.
    #[serde(default)]
    pub connectors_off: Vec<String>,
    /// Full MCP tool names a connector policy removed.
    #[serde(default)]
    pub tools_off: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Option<Value>,
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Folders the user picked besides the project's.
    #[serde(default)]
    pub extra_dirs: Vec<String>,
    /// The project's other folders when it started (a reopen reads them again).
    #[serde(default)]
    pub project_dirs: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// What the session was told about its project with its first message (kept in its transcript too).
    #[serde(default)]
    pub context: Option<String>,
}

/// A started (or forked) session, as its row is now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Launched {
    pub session: Session,
    /// The project's repos that could not be set up for it (`SessionPlace::warnings`); it started without them.
    #[serde(default)]
    pub warnings: Vec<Problem>,
}

/// The one stdout line of `cockpit sessions start --handshake`, read by ops' CLI starter.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Handshake {
    pub session_id: String,
    #[serde(default)]
    pub warnings: Vec<Problem>,
}

/// What a new session of a harness starts with when neither the caller nor its profile chose
/// (Settings → "New sessions"). Stored per harness in `agent_settings`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LaunchDefaults {
    pub model: Option<String>,
    pub permission_mode: Option<PermissionMode>,
}
