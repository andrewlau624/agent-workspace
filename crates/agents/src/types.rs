//! Types shared by every adapter and sent to the UI. Harness-specific shapes are normalized into these.
use anyhow::Context;
pub use cockpit_core::patch::DiffHunk;
use cockpit_core::text_enum;
use cockpit_core::types::{Harness, SessionOrigin, SessionState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use strum::{Display, EnumString};

/// The harness's own session id (Claude Code: UUID; OpenCode: `ses_...`).
pub type SessionId = String;
/// Identifies one pending permission or question inside an adapter.
pub type RequestId = String;

text_enum!(Role { User, Assistant, System });

text_enum!(
    /// Who a message to a session comes from. Only `User` counts as the user writing to the chat (`sessions.user_sent_at`,
    /// which keeps chat tidy from archiving it and brings it back from a rule's archive); an agent's or the app's message does not.
    MessageSender { User, Agent }
);

text_enum!(
    /// Claude Code permission modes (Agent SDK `PermissionMode`). OpenCode ignores it.
    PermissionMode { Default, AcceptEdits, Plan, BypassPermissions, DontAsk, Auto }
);

impl PermissionMode {
    /// The spelling the Agent SDK expects.
    pub fn sdk_name(self) -> &'static str {
        match self {
            PermissionMode::Default => "default",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::Plan => "plan",
            PermissionMode::BypassPermissions => "bypassPermissions",
            PermissionMode::DontAsk => "dontAsk",
            PermissionMode::Auto => "auto",
        }
    }

    /// From the Agent SDK's spelling (`acceptEdits`); `None` for a mode this build does not know.
    pub fn from_sdk_name(name: &str) -> Option<Self> {
        [PermissionMode::Default, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::BypassPermissions, PermissionMode::DontAsk, PermissionMode::Auto].into_iter().find(|m| m.sdk_name() == name)
    }
}

text_enum!(
    /// What a `Usage` event covers: `Message` is one model response (one API call); `Turn` is a
    /// whole turn, sent when it ends, with the session's cost so far.
    UsageKind { Message, Turn }
);

/// Token usage as the SDK reports it while a session runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageEvent {
    pub session_id: SessionId,
    pub kind: Option<UsageKind>,
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// `Turn` only: the session's total cost so far, as Claude Code reports it.
    pub cost_usd: Option<f64>,
    /// `Turn` only: the whole turn.
    pub duration_ms: Option<u64>,
    /// `Turn` only: waiting on model responses, as Claude Code reports it (`duration_api_ms`).
    #[serde(default)]
    pub duration_api_ms: Option<u64>,
    /// `Turn` only: model responses in the turn.
    #[serde(default)]
    pub num_turns: Option<u64>,
    /// `Turn` only: the user stopped the turn.
    #[serde(default)]
    pub interrupted: bool,
    /// `Turn` only: each tool call, timed, for `timing::TurnTimingService`.
    #[serde(default)]
    pub tools: Vec<crate::timing::types::ToolTiming>,
    /// Parts of the harness's payload the adapter could not decode (`models`, `tools`): logged to `errors` when applied.
    #[serde(default)]
    pub decode_errors: Vec<String>,
    /// `Turn` only: tokens in the context window now, as Claude Code's `/context` counts them.
    pub context_tokens: Option<u64>,
    /// `Turn` only: the size of the session's context window.
    pub context_window: Option<u64>,
    /// `Message` only: the response belongs to a subagent (a Task/Agent tool call).
    pub subagent: bool,
    /// `Turn` only: each model's share of this turn (tokens, cost, timed generation), for `routing::ModelFactsService`.
    #[serde(default)]
    pub models: Vec<crate::routing::types::ModelTurn>,
}

/// What a session loaded when it started or was reopened (the SDK's `system:init` message).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct InitInfo {
    pub session_id: SessionId,
    pub model: Option<String>,
    pub permission_mode: Option<PermissionMode>,
    pub effort: Option<String>,
    pub claude_code_version: Option<String>,
    pub tools: Vec<String>,
    pub mcp_servers: Vec<InitMcpServer>,
    pub skills: Vec<String>,
    pub slash_commands: Vec<String>,
    pub agents: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct InitMcpServer {
    pub name: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionSummary {
    pub id: SessionId,
    pub harness: Harness,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// RFC3339 UTC.
    pub updated_at: String,
    pub created_at: Option<String>,
    /// Claude Code only: the JSONL file this summary was read from.
    pub transcript_path: Option<String>,
}

/// One piece of a message, in display order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text { text: String },
    Thinking { text: String },
    ToolCall { id: String, name: String, input_summary: String, input: Value },
    ToolResult {
        tool_call_id: String,
        text: String,
        is_error: bool,
        /// The tool's structured output when Claude Code recorded one: an edit's patch, the todo list.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<ToolDetail>,
    },
    /// A `Stop` hook refused to let the agent end its turn (`hook_blocking_error`): `reason` is the feedback it gave
    /// the agent, which then continued. A system message; what the agent said before it is still the turn's answer.
    StopHookBlock { command: String, reason: String },
}

text_enum!(TodoStatus { Pending, InProgress, Completed });

/// One line of the session's checklist (a `TodoWrite` entry or a task of the task list).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TodoItem {
    /// The task's id in the task list; `None` for `TodoWrite` entries, which have none.
    #[serde(default)]
    pub id: Option<String>,
    pub content: String,
    pub status: TodoStatus,
    /// The wording to show while it is in progress ("Running tests").
    #[serde(default)]
    pub active_form: Option<String>,
}

/// What a tool call did, in the shape the UI draws: `tool_use_result` of the SDK's user message,
/// `toolUseResult` of the transcript record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolDetail {
    /// Edit, Write, MultiEdit, NotebookEdit. `hunks` is empty for a file that was created: its
    /// whole text is `content`.
    FileChange {
        file_path: String,
        created: bool,
        hunks: Vec<DiffHunk>,
        #[serde(default)]
        old_string: Option<String>,
        #[serde(default)]
        new_string: Option<String>,
        #[serde(default)]
        content: Option<String>,
    },
    /// TodoWrite, TaskList: the whole list after the call.
    Todos { todos: Vec<TodoItem> },
    /// TaskCreate, TaskUpdate: one task that was added or changed (`status`/`content` only when known).
    TaskChange {
        id: String,
        #[serde(default)]
        content: Option<String>,
        #[serde(default)]
        status: Option<TodoStatus>,
    },
    /// Bash and other shells.
    Command {
        stdout: String,
        stderr: String,
        interrupted: bool,
        /// Set when the command went on in the background.
        #[serde(default)]
        background_task_id: Option<String>,
    },
    /// Any other structured result, as the tool gave it (left out when it is large).
    Other { raw: Value },
}

/// An image or PDF sent with a message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Attachment {
    /// `image/png`, `image/jpeg`, `image/gif`, `image/webp` or `application/pdf`.
    #[serde(alias = "mediaType")]
    pub media_type: String,
    /// Base64 without a `data:` prefix.
    pub data: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// Reads an image or PDF file into an attachment, by its extension (png, jpg, gif, webp, pdf).
pub fn read_attachment(path: &std::path::Path) -> anyhow::Result<Attachment> {
    let media_type = match path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        _ => anyhow::bail!("{}: attach a png, jpg, gif, webp or pdf", path.display()),
    };
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Ok(Attachment { media_type: media_type.into(), data: base64(&bytes), name: path.file_name().map(|n| n.to_string_lossy().into_owned()) })
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Standard base64 (padding optional, whitespace ignored) back to bytes.
pub fn decode_base64(text: &str) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => anyhow::bail!("not base64: {:?}", c as char),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// The file extension `read_attachment` reads back as `media_type`.
pub fn attachment_extension(media_type: &str) -> Option<&'static str> {
    Some(match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        _ => return None,
    })
}

/// What became of a message that was sent.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SendOutcome {
    /// A turn is running: the message waits in the queue (`queue_id`) until it ends.
    pub queued: bool,
    pub queue_id: Option<String>,
    /// The message's id in the transcript, known as soon as it is handed to Claude Code. This is the
    /// id a rewind takes.
    pub uuid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    pub id: Option<String>,
    pub session_id: SessionId,
    pub role: Role,
    pub blocks: Vec<Block>,
    /// RFC3339 when the harness recorded one.
    pub timestamp: Option<String>,
}

impl Message {
    /// All text blocks joined, for one-line previews.
    pub fn text(&self) -> String {
        let parts: Vec<&str> = self.blocks.iter().filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None }).collect();
        parts.join("\n")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StartOpts {
    pub model: Option<String>,
    pub permission_mode: Option<PermissionMode>,
    /// MCP servers in the harness's own config shape (Claude: the `mcpServers` object).
    pub mcp_servers: Option<Value>,
    /// Claude Code: built-in tool allowlist; `Some(vec![])` disables every built-in tool.
    pub tools: Option<Vec<String>>,
    /// Recorded on the session row; defaults to `App`.
    pub origin: Option<SessionOrigin>,
    /// Claude Code: more folders the agent may read and write besides its cwd (`--add-dir`):
    /// a project's other folders and the worktrees of its other repos.
    #[serde(default)]
    pub additional_dirs: Vec<String>,
    /// Extra environment for the agent process, e.g. `COCKPIT_WORK_ITEM_URL`.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    /// Claude Code: images and PDFs sent with the first prompt.
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// Claude Code: text appended to its own system prompt (`systemPrompt: { preset, append }`). Set from an agent profile.
    #[serde(default)]
    pub append_system_prompt: Option<String>,
    /// What the session is about (its project's issues, pull requests, sources, artifacts, worktrees),
    /// given to the agent with the first message. Claude Code: a `<system-reminder>` block after the
    /// typed text, kept in the transcript so a resumed session still has it. OpenCode: leads the prompt.
    #[serde(default)]
    pub context: Option<String>,
    /// Claude Code: the SDK's `effort` for the session.
    #[serde(default)]
    pub effort: Option<crate::inspect::types::Effort>,
    /// Claude Code: no extended thinking (`thinking: { type: "disabled" }`) instead of the app's adaptive default.
    #[serde(default)]
    pub thinking_off: bool,
    /// Claude Code: tools that run without asking (the SDK's `allowedTools`).
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Claude Code: tools removed from the session (the SDK's `disallowedTools`; `mcp__<server>` removes a whole server).
    #[serde(default)]
    pub disallowed_tools: Vec<String>,
    /// Claude Code: connectors (MCP server names) this session is started without. Their processes
    /// are never spawned (`settings.deniedMcpServers`). `profiles::start` adds what the levels of
    /// `connectors::policy` switch off; the caller gives only the "not this time" names.
    #[serde(default)]
    pub connectors_off: Vec<String>,
    /// The work item whose connector policy applies to this session.
    #[serde(default)]
    pub policy_project: Option<String>,
    /// Claude Code: nothing in the session's folders can be written, Bash included (OS sandbox).
    #[serde(default)]
    pub read_only: bool,
    /// Claude Code: subagents its Agent tool can pick, by name (the SDK's `agents`). The launcher
    /// fills it from the user's agent profiles as they are at each start and reopen
    /// (`ProfileService::subagents`); it is not part of the launch record.
    #[serde(default)]
    pub agents: Option<std::collections::BTreeMap<String, crate::profiles::types::AgentDefinition>>,
}

text_enum!(
    /// `Plan`: Claude finished planning (`ExitPlanMode`) and asks to start; the request carries the plan.
    PermissionKind { Tool, Plan }
);

/// One rule (or mode change) Claude Code offers to save with an "always allow" answer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PermissionSuggestion {
    /// addRules | replaceRules | removeRules | setMode | addDirectories | removeDirectories
    pub kind: String,
    /// allow | deny | ask (rule suggestions).
    pub behavior: Option<String>,
    /// Where it would be saved: session | localSettings | projectSettings | userSettings | cliArg.
    pub destination: String,
    /// The rules as Claude Code writes them, e.g. `Bash(npm test:*)`.
    pub rules: Vec<String>,
    pub mode: Option<PermissionMode>,
    pub directories: Vec<String>,
    /// A sentence for the menu: "Always allow Bash(npm test:*) in this project (just you)".
    pub label: String,
}

impl PermissionSuggestion {
    /// From one entry of the SDK's `suggestions` (`PermissionUpdate`).
    pub fn from_sdk(update: &Value) -> Self {
        let text = |k: &str| update.get(k).and_then(Value::as_str).map(str::to_owned);
        let rules: Vec<String> = update
            .get("rules")
            .and_then(Value::as_array)
            .map(|rules| {
                rules
                    .iter()
                    .filter_map(|r| {
                        let tool = r.get("toolName")?.as_str()?;
                        Some(match r.get("ruleContent").and_then(Value::as_str) {
                            Some(content) => format!("{tool}({content})"),
                            None => tool.to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let directories: Vec<String> = update.get("directories").and_then(Value::as_array).map(|d| d.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        let (kind, destination) = (text("type").unwrap_or_default(), text("destination").unwrap_or_default());
        let mode = text("mode").and_then(|m| PermissionMode::from_sdk_name(&m));
        let place = match destination.as_str() {
            "session" => "for this session",
            "localSettings" => "in this project (just you)",
            "projectSettings" => "in this project (shared)",
            "userSettings" => "everywhere",
            _ => "",
        };
        let what = match kind.as_str() {
            "setMode" => format!("Switch to {}", mode.map(|m| m.to_string().replace('_', " ")).unwrap_or_else(|| text("mode").unwrap_or_default())),
            "addDirectories" => format!("Allow working in {}", directories.join(", ")),
            "removeDirectories" => format!("Stop working in {}", directories.join(", ")),
            "removeRules" => format!("Remove the rule {}", rules.join(", ")),
            _ => format!("Always {} {}", text("behavior").unwrap_or_else(|| "allow".into()), rules.join(", ")),
        };
        PermissionSuggestion { label: format!("{what} {place}").trim().to_owned(), kind, behavior: text("behavior"), destination, rules, mode, directories }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionRequest {
    pub request_id: RequestId,
    pub session_id: SessionId,
    pub harness: Harness,
    /// Claude: tool name. OpenCode: the permission `action`.
    pub tool_name: String,
    pub input: Value,
    /// A ready-made prompt sentence when the harness provides one.
    pub title: Option<String>,
    pub description: Option<String>,
    /// Whether an "always allow" reply is meaningful for this request.
    pub can_always_allow: bool,
    #[serde(default = "PermissionRequest::tool_kind")]
    pub kind: PermissionKind,
    /// `Plan` only: the plan, as Markdown, and the file Claude Code saved it to.
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub plan_file_path: Option<String>,
    /// The tool call waiting for the answer.
    #[serde(default)]
    pub tool_use_id: Option<String>,
    /// A readable name for the tool when it differs from `tool_name` (MCP tools).
    #[serde(default)]
    pub display_name: Option<String>,
    /// Why Claude Code asks (a rule matched, the path is outside the folder, ...).
    #[serde(default)]
    pub decision_reason: Option<String>,
    /// The path that needs permission, when the request is about one.
    #[serde(default)]
    pub blocked_path: Option<String>,
    /// What "always allow" would save. `Reply::Allow::suggestions` picks from these by index.
    #[serde(default)]
    pub suggestions: Vec<PermissionSuggestion>,
    /// Set when a subagent asks, not the main thread.
    #[serde(default)]
    pub agent_id: Option<String>,
    /// The MCP server the tool belongs to: `{ name, source }`.
    #[serde(default)]
    pub mcp_server: Option<Value>,
    /// Claude Code suggests "no" as the default answer.
    #[serde(default)]
    pub default_to_no: bool,
}

impl PermissionRequest {
    fn tool_kind() -> PermissionKind {
        PermissionKind::Tool
    }

    /// A plain tool permission with nothing but the required fields.
    pub fn tool(request_id: RequestId, session_id: SessionId, harness: Harness, tool_name: String, input: Value) -> Self {
        PermissionRequest {
            request_id,
            session_id,
            harness,
            tool_name,
            input,
            title: None,
            description: None,
            can_always_allow: false,
            kind: PermissionKind::Tool,
            plan: None,
            plan_file_path: None,
            tool_use_id: None,
            display_name: None,
            decision_reason: None,
            blocked_path: None,
            suggestions: Vec::new(),
            agent_id: None,
            mcp_server: None,
            default_to_no: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The value to send back when it differs from the label (OpenCode forms).
    #[serde(default)]
    pub value: Option<Value>,
}

/// One question. A superset of Claude's `AskUserQuestion` entry and one OpenCode form field.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Question {
    /// The key answers are reported under (Claude: the question text; OpenCode: the field key).
    pub key: String,
    pub question: String,
    pub header: Option<String>,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    /// Free text is accepted besides (or instead of) the options.
    pub allow_custom: bool,
    /// `string | number | integer | boolean | multiselect`; Claude questions are `string`/`multiselect`.
    pub value_type: String,
    pub required: bool,
}

/// Schema superset for questions (spec Risks): Claude's 1-4 multiple-choice questions and
/// OpenCode's forms both fit `questions`; `raw` keeps the harness's original shape.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuestionRequest {
    pub request_id: RequestId,
    pub session_id: SessionId,
    pub harness: Harness,
    pub title: Option<String>,
    pub questions: Vec<Question>,
    pub raw: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    Message { session_id: SessionId, message: Message },
    StateChanged { session_id: SessionId, harness: Harness, state: SessionState },
    PermissionRequested(PermissionRequest),
    QuestionAsked(QuestionRequest),
    /// The harness withdrew a pending permission/question (aborted, answered elsewhere).
    RequestCancelled { session_id: SessionId, request_id: RequestId },
    /// A turn ended. The session may stay open for another `send`. `failure`: how a turn that did not
    /// succeed ended, from the harness's typed fields (Claude Code); `None` when it succeeded or the harness has no detail.
    Finished {
        session_id: SessionId,
        harness: Harness,
        ok: bool,
        result: Option<String>,
        error: Option<String>,
        #[serde(default)]
        failure: Option<crate::lifecycle::TurnFailure>,
        /// Parts of the harness's payload that had an unexpected shape and were not kept (the bridge logs them).
        #[serde(default)]
        decode_errors: Vec<String>,
    },
    /// The harness closed the session's process (hibernated, reopened, the app quit, the process
    /// died). `state`: what it was doing then. `queue`/`tasks`: what it held, which outlive it here.
    Closed {
        session_id: SessionId,
        harness: Harness,
        reason: crate::lifecycle::CloseReason,
        #[serde(default)]
        state: Option<SessionState>,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        queue: Vec<crate::live::QueuedMessage>,
        #[serde(default)]
        tasks: Vec<cockpit_core::lifecycle::RunningTask>,
        /// Parts of the harness's payload that had an unexpected shape and were not kept (the bridge logs them).
        /// While there are any, `queue` and `tasks` are not what the session held, and the saved ones stay.
        #[serde(default)]
        decode_errors: Vec<String>,
    },
    /// Token usage of one response, or of the turn that just ended (sent before its `Finished`).
    Usage(UsageEvent),
    /// What the session loaded: model, permission mode, tools, MCP servers, skills.
    Init(InitInfo),
    /// Claude Code compacted the conversation.
    Compacted { session_id: SessionId, trigger: Option<String>, pre_tokens: Option<u64>, post_tokens: Option<u64> },
    /// Everything else a running session says: streamed text, activity, limits, subagents, the queue.
    Live { session_id: SessionId, event: crate::live::LiveEvent },
}

impl AgentEvent {
    pub fn session_id(&self) -> &str {
        match self {
            AgentEvent::Message { session_id, .. }
            | AgentEvent::StateChanged { session_id, .. }
            | AgentEvent::RequestCancelled { session_id, .. }
            | AgentEvent::Compacted { session_id, .. }
            | AgentEvent::Live { session_id, .. }
            | AgentEvent::Finished { session_id, .. }
            | AgentEvent::Closed { session_id, .. } => session_id,
            AgentEvent::PermissionRequested(p) => &p.session_id,
            AgentEvent::QuestionAsked(q) => &q.session_id,
            AgentEvent::Usage(u) => &u.session_id,
            AgentEvent::Init(i) => &i.session_id,
        }
    }
}

/// The answer to a pending permission or question. This is also the JSON an inbox
/// `Permission`/`Question` item is answered with, e.g. `{"type":"allow"}`,
/// `{"type":"deny","message":"use rg instead"}`, `{"type":"answers","answers":{"Which db?":"SQLite"}}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Allow {
        /// Also save the harness's suggested rule so it does not ask again.
        #[serde(default)]
        always: bool,
        #[serde(default)]
        updated_input: Option<Value>,
        /// Allow everything similar for the rest of this session only (a session-scoped rule;
        /// nothing is written to settings files).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        session: bool,
        /// Claude: the permission mode to continue in. Approving a plan with `accept_edits`, `auto`
        /// or `default` is how the plan card picks what happens next.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<PermissionMode>,
        /// Claude: which of the request's `suggestions` to save, by index. Without it `always` saves them all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suggestions: Option<Vec<usize>>,
    },
    Deny {
        #[serde(default)]
        message: Option<String>,
        /// Claude: also stop the turn.
        #[serde(default)]
        interrupt: bool,
    },
    /// Keyed by `Question::key`; a multi-select value is an array of labels.
    Answers { answers: Map<String, Value> },
    /// The inbox item was dismissed without an answer.
    Cancel,
}

impl Reply {
    /// Parses the JSON an inbox item was answered with. Fails loudly on anything else.
    pub fn from_answer(answer: &Value) -> anyhow::Result<Self> {
        serde_json::from_value(answer.clone()).map_err(|e| {
            anyhow::anyhow!(r#"answer must be {{"type":"allow"|"deny"|"answers"|"cancel", ...}}: {e} (got {answer})"#)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for bytes in [&b""[..], b"a", b"ab", b"abc", b"png!", &[0u8, 255, 128, 7, 9][..]] {
            assert_eq!(decode_base64(&base64(bytes)).unwrap(), bytes);
        }
        assert!(decode_base64("a$b").is_err());
    }
    use serde_json::json;

    #[test]
    fn reply_parses_inbox_answers() {
        assert_eq!(Reply::from_answer(&json!({"type": "allow"})).unwrap(), Reply::Allow { always: false, updated_input: None, session: false, mode: None, suggestions: None });
        assert_eq!(Reply::from_answer(&json!({"type": "allow", "session": true})).unwrap(), Reply::Allow { always: false, updated_input: None, session: true, mode: None, suggestions: None });
        assert_eq!(
            Reply::from_answer(&json!({"type": "deny", "message": "no"})).unwrap(),
            Reply::Deny { message: Some("no".into()), interrupt: false }
        );
        let Reply::Answers { answers } = Reply::from_answer(&json!({"type": "answers", "answers": {"Q?": ["a", "b"]}})).unwrap() else { panic!() };
        assert_eq!(answers["Q?"], json!(["a", "b"]));
        assert!(Reply::from_answer(&json!({"choice": "yes"})).is_err());
    }

    #[test]
    fn permission_mode_round_trips() {
        assert_eq!("accept_edits".parse::<PermissionMode>().unwrap().sdk_name(), "acceptEdits");
        assert_eq!(serde_json::to_value(AgentEvent::RequestCancelled { session_id: "s".into(), request_id: "r".into() }).unwrap()["type"], "request_cancelled");
    }
}
