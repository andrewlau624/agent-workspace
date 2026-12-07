use cockpit_core::text_enum;
use cockpit_core::types::SessionState;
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NewChild {
    pub parent_session_id: String,
    /// The child's first prompt.
    pub task: String,
    /// A profile id or name; `None` = the parent's harness with no preset.
    #[serde(default)]
    pub profile: Option<String>,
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
    pub result: Option<String>,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ChildSettings {
    /// How many children of one session may run at once.
    pub max_children: u32,
    /// `spawn_session` (the agent's tool) asks the user with a decision card first.
    pub require_approval: bool,
}

impl Default for ChildSettings {
    fn default() -> Self {
        ChildSettings { max_children: 3, require_approval: true }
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

/// The worktree a child session works in (a row of ops' `workspaces`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChildWorktree {
    pub workspace_id: String,
    pub path: String,
    pub branch: String,
}
