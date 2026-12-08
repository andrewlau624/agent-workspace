use crate::routing::types::ModelChoice;
use cockpit_core::text_enum;
use cockpit_core::types::{Harness, SessionState};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(
    /// `AwaitingApproval`: its decision card is open. `Queued`: approved, waiting for the app to start it.
    /// `Starting`: its worktree is being made. `Started`: it has a session (see `session_state` for how that is doing).
    ChildState { AwaitingApproval, Queued, Starting, Started, Denied, Failed }
);

text_enum!(
    /// How a session came from its parent: started by it (`Child`) or copied from it (`Fork`).
    LinkKind { Child, Fork }
);

/// What a spawn request names.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NewChild {
    pub parent_session_id: String,
    /// The child's first prompt.
    pub task: String,
    /// A profile id or name; `None` = the parent's harness with no preset.
    #[serde(default)]
    pub profile: Option<String>,
    /// The agent runtime; `None` = the profile's, else the parent's.
    #[serde(default)]
    pub harness: Option<Harness>,
    /// Claude Code: a model id; OpenCode: `providerID/modelID`. `None` = the profile's, else the harness default.
    #[serde(default)]
    pub model: Option<String>,
    /// Absolute paths of images or PDFs (png, jpg, gif, webp, pdf) sent with the first prompt; read when it starts.
    #[serde(default)]
    pub images: Vec<String>,
}

/// A child session and how it is doing, as its parent (or the list pane) sees it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChildSession {
    pub id: String,
    pub parent_session_id: String,
    /// `None` until it started.
    pub session_id: Option<String>,
    pub task: String,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    /// The runtime it runs on: the one asked for, else its session's once started, else its
    /// profile's; `None` = the parent's.
    #[serde(default)]
    pub harness: Option<Harness>,
    /// The model it runs: the one asked for, else its session's once started, else its profile's;
    /// `None` = the harness default.
    #[serde(default)]
    pub model: Option<String>,
    /// Image and PDF paths sent with its first prompt.
    #[serde(default)]
    pub images: Vec<String>,
    /// Who chose its model, and for a routed one the usage that triggered it. `None` for children
    /// recorded before this was kept.
    #[serde(default)]
    pub model_choice: Option<ModelChoice>,
    pub state: ChildState,
    pub workspace_id: Option<String>,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    /// Why it was not started, or why its worktree could not be removed.
    pub error: Option<String>,
    /// Its worktree was removed after it was archived.
    pub worktree_removed: bool,
    /// The child session's own state, once it has one.
    pub session_state: Option<SessionState>,
    pub title: Option<String>,
    /// The child's last message (`sessions.summary`): its result once `session_state` is idle or done.
    /// `None` while its session is failed: a failed child's result is its `stop`.
    pub result: Option<String>,
    /// How the child's session last stopped on its own (cause, detail, retry), if it did.
    #[serde(default)]
    pub stop: Option<cockpit_core::lifecycle::StopRecord>,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChildSettings {
    /// How many children of one session may run at once.
    pub max_children: u32,
    /// `spawn_session` (the agent's tool) asks the user with a decision card first.
    pub require_approval: bool,
    /// The profile (by id) a child runs as when the request names no profile, harness or model;
    /// `None` = like its parent.
    #[serde(default)]
    pub default_profile: Option<String>,
}

impl Default for ChildSettings {
    fn default() -> Self {
        ChildSettings { max_children: 3, require_approval: true, default_profile: None }
    }
}

/// One session's place in the nesting, and the profile it was started from. Only sessions that
/// have a parent, children or a profile are listed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionLink {
    pub session_id: String,
    pub parent_session_id: Option<String>,
    pub kind: Option<LinkKind>,
    /// Oldest first.
    pub child_ids: Vec<String>,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
}
