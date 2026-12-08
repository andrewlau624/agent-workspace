use crate::inspect::types::Effort;
use crate::types::PermissionMode;
use cockpit_core::text_enum;
use cockpit_core::types::{Harness, SessionState};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(
    /// `Adaptive`: the model decides how much to think (the app default). `Off`: no extended thinking.
    ThinkingMode { Adaptive, Off }
);

text_enum!(
    /// Where a session of this profile starts when the user names no folder. A hint for the
    /// new-session UI, which resolves it into `cwd` / `workspace_id`; child sessions always get a worktree.
    FolderBehaviour { Project, Worktree, Scratch, Ask }
);

/// An emoji and a colour seed; no image files.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Avatar {
    #[serde(default)]
    pub emoji: String,
    /// Any short string (a colour name or hex); the UI derives the tint from it.
    #[serde(default)]
    pub color: String,
}

/// The editable part of a profile: what `create` and `update` take (update replaces all of it).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProfileInput {
    pub name: String,
    #[serde(default)]
    pub avatar: Avatar,
    #[serde(default)]
    pub description: String,
    /// Appended to Claude Code's own system prompt (`systemPrompt: { preset, append }`). OpenCode
    /// has no such option: there it is put in front of the first prompt.
    #[serde(default)]
    pub prompt_append: String,
    pub harness: Harness,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub thinking: Option<ThinkingMode>,
    #[serde(default)]
    pub permission_mode: Option<PermissionMode>,
    /// Tools that run without asking (the SDK's `allowedTools`), e.g. `Read`, `Bash(git status:*)`.
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Tools taken away entirely (the SDK's `disallowedTools`), e.g. `Edit`, `mcp__linear`.
    #[serde(default)]
    pub disallowed_tools: Vec<String>,
    /// MCP servers left on, by name. `None` = every server the user has configured. The cockpit's
    /// own server is always on.
    #[serde(default)]
    pub mcp_servers: Option<Vec<String>>,
    /// Skills the agent is told to prefer (a line in the appended prompt; nothing is installed).
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default = "default_folder")]
    pub folder: FolderBehaviour,
    /// Nothing in the session's folders can be written: the edit tools are removed and Bash runs
    /// in the OS sandbox with writes to those folders denied.
    #[serde(default)]
    pub read_only: bool,
    /// Claude Code profiles: offered to every Claude Code session as a subagent its Agent tool can
    /// pick (`subagent_type` = `subagent_name`). Profiles on other harnesses ignore it; an agent
    /// reaches them through `spawn_session`.
    #[serde(default = "default_subagent")]
    pub subagent: bool,
}

fn default_folder() -> FolderBehaviour {
    FolderBehaviour::Project
}

fn default_subagent() -> bool {
    true
}

text_enum!(
    /// What a profile costs to run, from its pinned model, for an agent choosing between them.
    /// `Inherit`: no model pinned, so it costs what the caller's model costs.
    CostTier { Low, Medium, High, Inherit }
);

/// A profile as a Claude Code subagent: the Agent SDK's `AgentDefinition` (sidecar `agents` option).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentDefinition {
    /// When to use it; the Agent tool shows this to the model choosing a subagent.
    pub description: String,
    /// The subagent's whole system prompt.
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disallowed_tools: Vec<String>,
    /// A model alias (`haiku`, `sonnet`, `opus`) or id; omitted = the caller's model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub id: String,
    /// The starter this profile came from (a key of `service::builtins`); `None` for the user's own.
    pub builtin_key: Option<String>,
    #[serde(flatten)]
    pub input: ProfileInput,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// The newest session started from a profile: the second line of its row in the list pane.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProfileLastSession {
    pub session_id: String,
    pub state: SessionState,
    pub title: Option<String>,
    /// The session's last agent message, when its transcript has been read (`sessions.summary`).
    pub line: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProfileEntry {
    #[serde(flatten)]
    pub profile: Profile,
    pub last_session: Option<ProfileLastSession>,
    /// Sessions started from it that are not archived.
    pub session_count: i64,
}

/// What a session was given from its profile. Stored with the session, so editing the profile
/// later changes nothing for it, and reused when the session is reopened.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AppliedProfile {
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub thinking: Option<ThinkingMode>,
    pub permission_mode: Option<PermissionMode>,
    pub append_system_prompt: Option<String>,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionProfile {
    pub session_id: String,
    pub profile_id: String,
    pub profile_name: String,
    pub applied: AppliedProfile,
    pub created_at: String,
}
