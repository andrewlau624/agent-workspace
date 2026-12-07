//! What the session inspector shows. Every section says where its numbers came from and lists the
//! fields it could not fill (`unavailable`) with the reason, instead of guessing.
use crate::types::{AgentEvent, PermissionMode, SessionId};
use cockpit_core::text_enum;
use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(
    /// Whether a model / permission-mode / effort change reached a running session, or was stored
    /// and takes effect when the session is next reopened (its next message).
    Applied { Live, NextResume }
);

text_enum!(
    /// Claude Code effort levels (Agent SDK `EffortLevel`).
    Effort { Low, Medium, High, Xhigh, Max }
);

text_enum!(
    /// Where a section's numbers came from: `Sdk` is the running Claude Code process, asked
    /// through the Agent SDK; `Transcript` is the session's transcript file and the cockpit database.
    InspectSource { Sdk, Transcript }
);

text_enum!(
    /// Where the model list came from: a running session, the sidecar's cache of the last answer,
    /// or a short-lived Claude Code process opened only to ask (no model call).
    ModelsSource { Live, Cached, Probe }
);

/// One model Claude Code offers this account (Agent SDK `ModelInfo`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    /// What to pass to `set_model`, e.g. `sonnet` or a full model id.
    pub value: String,
    pub display_name: String,
    pub description: String,
    /// The model id `value` resolves to, when the SDK says.
    pub resolved_model: Option<String>,
    pub supports_effort: bool,
    pub effort_levels: Vec<Effort>,
    pub source: ModelsSource,
}

/// A field the inspector could not fill, and why.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Unavailable {
    pub field: String,
    pub reason: String,
}

impl Unavailable {
    pub fn new(field: &str, reason: impl Into<String>) -> Self {
        Unavailable { field: field.to_owned(), reason: reason.into() }
    }
}

/// The permission mode from `at` on (RFC3339 UTC; unknown for a record without a time).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModeChange {
    pub at: Option<String>,
    pub mode: PermissionMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionInspection {
    pub session_id: SessionId,
    pub harness: Harness,
    /// Whether this process's sidecar is hosting the session right now (SDK data is included).
    pub live: bool,
    /// RFC3339 UTC.
    pub generated_at: String,
    pub transcript_path: Option<String>,
    /// The model of the latest response; before the first response, the one chosen for the session.
    pub model: Option<String>,
    /// The model stored for the session's next reopen, when one was chosen.
    pub chosen_model: Option<String>,
    /// The mode in effect (live), else the last one the transcript records.
    pub permission_mode: Option<PermissionMode>,
    /// The mode stored for the session's next reopen, when one was chosen.
    pub chosen_permission_mode: Option<PermissionMode>,
    /// The mode the session started in, then every change of it, oldest first (from the transcript).
    pub mode_changes: Vec<ModeChange>,
    /// The effort of the latest response, as Claude Code names it.
    pub effort: Option<String>,
    /// The effort stored for the session's next reopen, when one was chosen.
    pub chosen_effort: Option<Effort>,
    pub claude_code_version: Option<String>,
    pub context: ContextSection,
    pub usage: UsageSection,
    pub loaded: LoadedSection,
    pub tools: ToolsSection,
    /// Top-level fields that could not be filled.
    pub unavailable: Vec<Unavailable>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ContextSection {
    pub source: Option<InspectSource>,
    /// Tokens in the context window now. From the transcript: the latest response's
    /// input + cache read + cache write tokens.
    pub used_tokens: Option<u64>,
    pub window_tokens: Option<u64>,
    /// `used_tokens / window_tokens`, 0-100.
    pub percent: Option<f64>,
    pub auto_compact_threshold: Option<u64>,
    pub categories: Vec<ContextCategory>,
    pub compactions: Vec<Compaction>,
    pub unavailable: Vec<Unavailable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContextCategory {
    /// `system_prompt | system_tools | mcp_tools | memory_files | skills | messages | tool_results | ...`
    pub id: String,
    pub name: String,
    pub tokens: u64,
    /// `true`: derived from text sizes in the transcript (bytes / 4), not counted by Claude Code.
    pub estimated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Compaction {
    pub at: Option<String>,
    /// `auto | manual`
    pub trigger: Option<String>,
    pub pre_tokens: Option<u64>,
    pub post_tokens: Option<u64>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TokenCounts {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl TokenCounts {
    pub fn add(&mut self, other: &TokenCounts) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
    }

    /// Everything the model read for a response: what fills the context window.
    pub fn prompt_tokens(&self) -> u64 {
        self.input_tokens + self.cache_read_tokens + self.cache_write_tokens
    }

    /// The share of prompt tokens served from the cache, 0-1. `None` when there were none.
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        let total = self.prompt_tokens();
        (total > 0).then(|| self.cache_read_tokens as f64 / total as f64)
    }
}

/// One user prompt and everything the agent did until the next one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TurnUsage {
    pub index: usize,
    pub started_at: Option<String>,
    /// The start of the prompt, on one line.
    pub prompt: String,
    /// The model of the turn's last response.
    pub model: Option<String>,
    #[serde(flatten)]
    pub tokens: TokenCounts,
    pub cache_hit_ratio: Option<f64>,
    /// Model responses in the turn (one per API call).
    pub responses: usize,
    /// From the transcript's `turn_duration` record, when Claude Code wrote one.
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelUsage {
    pub model: String,
    #[serde(flatten)]
    pub tokens: TokenCounts,
    pub responses: usize,
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageSection {
    pub turns: Vec<TurnUsage>,
    /// Main-thread responses only; subagent usage is in `LoadedSection::subagents`.
    #[serde(flatten)]
    pub totals: TokenCounts,
    pub cache_hit_ratio: Option<f64>,
    pub responses: usize,
    pub duration_ms: Option<u64>,
    /// As reported by Claude Code (subagents included); never computed from a price list here.
    pub cost_usd: Option<f64>,
    pub by_model: Vec<ModelUsage>,
    pub unavailable: Vec<Unavailable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LoadedFile {
    pub path: String,
    /// Claude Code's memory type: `User | Project | Local | Managed | ...`
    pub kind: Option<String>,
    pub bytes: u64,
    /// Counted by Claude Code (live sessions only).
    pub tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillInvocation {
    pub name: String,
    pub at: Option<String>,
    /// `tool` (the Skill tool), `mention` (named in a prompt) or `loaded` (listed as invoked after a compaction).
    pub via: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpServerInfo {
    pub name: String,
    /// `connected | failed | needs-auth | pending | disabled`; `None` when only the transcript is known.
    pub status: Option<String>,
    pub tool_count: Option<u32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubagentRun {
    pub tool_use_id: String,
    pub agent_type: Option<String>,
    pub description: Option<String>,
    pub at: Option<String>,
    /// From the subagent's own transcript, when it has one.
    pub tokens: Option<TokenCounts>,
    pub responses: Option<usize>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HookRun {
    /// `SessionStart | UserPromptSubmit | PreToolUse | Stop | ...`
    pub event: String,
    pub name: Option<String>,
    pub command: Option<String>,
    pub at: Option<String>,
    /// `success | additional_context | blocking_error | system_message | cancelled | ...` (the transcript record kind).
    pub outcome: String,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<u64>,
    /// The start of the text the hook put into the agent's context.
    pub injected: Option<String>,
    pub injected_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NameCount {
    pub name: String,
    pub count: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LoadedSection {
    /// CLAUDE.md, rules and memory files Claude Code put into the context.
    pub memory_files: Vec<LoadedFile>,
    pub system_prompt_bytes: Option<u64>,
    pub system_prompt_append: Option<String>,
    pub skills_available: Vec<String>,
    pub skills_invoked: Vec<SkillInvocation>,
    pub mcp_servers: Vec<McpServerInfo>,
    pub subagents: Vec<SubagentRun>,
    /// Subagent types the session can spawn.
    pub agents_available: Vec<String>,
    /// Hooks that ran and left a record in the transcript, oldest first (capped; see `hooks_total`).
    pub hooks: Vec<HookRun>,
    pub hooks_total: usize,
    /// Hook events `cockpit hook` stored for the session, by event name.
    pub hook_events: Vec<NameCount>,
    /// Built-in tools of the session (live sessions; else the tools it used).
    pub tools_available: Vec<String>,
    pub slash_commands: Vec<String>,
    pub unavailable: Vec<Unavailable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCount {
    pub name: String,
    pub calls: u64,
    pub failures: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolFailure {
    pub tool: String,
    pub at: Option<String>,
    pub error: String,
}

/// A permission you (or a rule you answered with) decided, from the inbox.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionDecision {
    pub tool: String,
    /// `allow | allow_session | allow_always | deny | dismissed | open`
    pub decision: String,
    pub asked_at: String,
    pub answered_at: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ToolsSection {
    pub by_tool: Vec<ToolCount>,
    pub total_calls: u64,
    pub total_failures: u64,
    /// The most recent failures (capped).
    pub failures: Vec<ToolFailure>,
    pub permission_decisions: Vec<PermissionDecision>,
    /// How Claude Code itself settled tool permissions, e.g. `accept/config`, `accept/classifier`, `reject/user`.
    pub automatic_decisions: Vec<NameCount>,
    pub unavailable: Vec<Unavailable>,
}

/// What `inspect_follow` sends: the whole inspection first and whenever the transcript changed,
/// and the usage / init / compaction events of a session the app is driving in between.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InspectUpdate {
    Snapshot { inspection: Box<SessionInspection> },
    Event { event: AgentEvent },
}

/// The outcome of a model / permission-mode / effort change.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SettingChange {
    pub applied: Applied,
    /// The value now in effect or stored, in this crate's spelling (`accept_edits`, `sonnet`, `high`).
    pub value: String,
}
