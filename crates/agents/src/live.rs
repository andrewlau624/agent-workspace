//! Everything a running Claude Code session says that is not a finished chat message: streamed
//! text, what it is doing, retries, limits, subagents, slash command output, the message queue.
//!
//! The sidecar forwards every SDK message. `SDK_COVERAGE` is the one place that decides what each
//! SDK message type becomes; `sdk_coverage_is_decided_for_every_message_type` reads the installed
//! `sdk.d.ts` and fails when the SDK has a type with no decision. A type nobody decided on (one the
//! CLI sends and the SDK does not declare) still arrives, as `LiveEvent::Other`.
use crate::types::{Message, PermissionMode};
use cockpit_core::text_enum;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use strum::{Display, EnumString};

text_enum!(
    /// What a streamed content block holds.
    StreamBlockKind { Text, Thinking, ToolUse }
);

text_enum!(HookPhase { Started, Progress, Response });

/// Tokens, tool calls and time a subagent or background task has used so far.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskUsage {
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub tool_uses: u64,
    #[serde(default)]
    pub duration_ms: u64,
}

/// The fields of a task that changed (`task_updated`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskPatch {
    /// pending | running | completed | failed | killed | paused
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub is_backgrounded: Option<bool>,
    #[serde(default)]
    pub end_time: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BackgroundTask {
    pub task_id: String,
    #[serde(default)]
    pub task_type: String,
    #[serde(default)]
    pub subagent_type: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub parent_task_id: Option<String>,
}

/// A command or skill the session accepts (`supportedCommands()`, `commands_changed`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SlashCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, alias = "argumentHint")]
    pub argument_hint: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Built into Claude Code, as opposed to a skill, a plugin command or an MCP prompt.
    #[serde(default)]
    pub builtin: bool,
}

/// A tool call the permission mode refused without asking (`result.permission_denials`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PermissionDenial {
    pub tool_name: String,
    #[serde(default)]
    pub tool_use_id: String,
    #[serde(default)]
    pub tool_input: Value,
}

/// A message waiting for the running turn to end.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct QueuedMessage {
    pub id: String,
    pub text: String,
    /// How many images or PDFs go with it.
    #[serde(default)]
    pub attachments: u32,
    #[serde(default)]
    pub queued_at: String,
}

/// One live event of a session. `kind` names the variant; every optional field may be absent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveEvent {
    // ---- streaming (sidecar/claude/stream.ts) ----
    /// A content block of the response being written opened. For `tool_use` the call's id and name.
    BlockStart {
        message_id: String,
        index: u32,
        block: StreamBlockKind,
        #[serde(default)]
        tool_use_id: Option<String>,
        #[serde(default)]
        tool_name: Option<String>,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },
    /// Text or thinking written since the last `Delta` of this block (append it).
    Delta {
        message_id: String,
        index: u32,
        block: StreamBlockKind,
        text: String,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },
    /// The block is complete. `uuid` is the id of the stored message that holds it
    /// (`Message::id` in the transcript): drop the streamed copy once that message is on screen.
    BlockFinal {
        message_id: String,
        index: u32,
        #[serde(default)]
        uuid: Option<String>,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },
    /// The response ended.
    StreamEnd {
        message_id: String,
        #[serde(default)]
        stop_reason: Option<String>,
        #[serde(default)]
        output_tokens: Option<u64>,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },

    // ---- turns ----
    /// How a turn ended and why, sent before its `Finished`.
    TurnResult {
        ok: bool,
        /// success | error_during_execution | error_max_turns | error_max_budget_usd | ...
        subtype: String,
        /// completed | aborted_streaming | prompt_too_long | blocking_limit | api_error | max_turns | ...
        #[serde(default)]
        terminal_reason: Option<String>,
        /// The HTTP status of the API error that ended the turn.
        #[serde(default)]
        api_error_status: Option<u64>,
        #[serde(default)]
        stop_reason: Option<String>,
        #[serde(default)]
        errors: Vec<String>,
        /// Tool calls the permission mode refused during the turn.
        #[serde(default)]
        permission_denials: Vec<PermissionDenial>,
        #[serde(default)]
        num_turns: Option<u64>,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        duration_api_ms: Option<u64>,
        #[serde(default)]
        total_cost_usd: Option<f64>,
        /// Per model: tokens, cost, context window, as the SDK reports them.
        #[serde(default)]
        model_usage: Value,
        #[serde(default)]
        fast_mode_state: Option<String>,
        /// Set when the turn was a slash command that ran without the model.
        #[serde(default)]
        local_command: Option<String>,
    },
    /// A response failed. `error`: authentication_failed | billing_error | rate_limit | overloaded |
    /// invalid_request | model_not_found | server_error | max_output_tokens | unknown | ...
    AssistantError {
        error: String,
        #[serde(default)]
        message_id: Option<String>,
        /// What Claude Code says about it.
        #[serde(default)]
        text: String,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },
    /// What a slash command printed (`/context`, `/cost`, `/compact`), as Markdown.
    LocalCommandOutput {
        content: String,
        #[serde(default)]
        uuid: Option<String>,
    },
    /// Claude Code took up, or finished, a message that was sent to it. `state`: queued | started | completed | ...
    CommandLifecycle {
        /// The uuid of the user message.
        command_uuid: String,
        state: String,
    },

    // ---- the message queue (held in the sidecar) ----
    /// The queue as it is now. `held`: the turn was interrupted, so its end starts nothing.
    QueueChanged {
        #[serde(default)]
        items: Vec<QueuedMessage>,
        #[serde(default)]
        held: bool,
    },
    /// A queued message was handed to Claude Code; `uuid` is its message id from here on.
    QueueDelivered { id: String, uuid: String, text: String },

    // ---- activity ----
    /// `status`: `compacting`, `requesting` or nothing. `permission_mode` is set when the mode
    /// changed, whoever changed it. `compact_result`: success | failed.
    Status {
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        permission_mode: Option<PermissionMode>,
        #[serde(default)]
        compact_result: Option<String>,
        #[serde(default)]
        compact_error: Option<String>,
    },
    /// The API call failed and is tried again in `retry_delay_ms`.
    ApiRetry {
        attempt: u32,
        max_retries: u32,
        retry_delay_ms: u64,
        #[serde(default)]
        error_status: Option<u64>,
        #[serde(default)]
        error: Option<String>,
    },
    /// Secrets pasted into a message were swapped for placeholders before the agent saw it; `names` are the placeholders' names.
    SecretsRedacted { names: Vec<String> },
    /// A tool call is still running.
    ToolProgress {
        tool_use_id: String,
        tool_name: String,
        elapsed_time_seconds: f64,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
        #[serde(default)]
        task_id: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        subagent_type: Option<String>,
        /// A subagent's API call is being retried: `{ agent_id, attempt, max_retries, retry_delay_ms, error_status, error_category }`.
        #[serde(default)]
        subagent_retry: Option<Value>,
    },
    ThinkingTokens {
        estimated_tokens: u64,
        #[serde(default)]
        estimated_tokens_delta: i64,
    },
    /// The plan's limit state. `status`: allowed | allowed_warning | rejected. `resets_at`: unix seconds.
    /// `rate_limit_type`: five_hour | seven_day | seven_day_opus | seven_day_sonnet | overage | ...
    RateLimit {
        status: String,
        #[serde(default)]
        rate_limit_type: Option<String>,
        #[serde(default)]
        resets_at: Option<u64>,
        /// 0..1 of the window used.
        #[serde(default)]
        utilization: Option<f64>,
        #[serde(default)]
        overage_status: Option<String>,
        #[serde(default)]
        is_using_overage: Option<bool>,
        /// The SDK's whole `rate_limit_info`.
        #[serde(default)]
        raw: Value,
    },
    /// Signing in or signed out. `error` set: the user has to sign in again from a terminal.
    AuthStatus {
        #[serde(default, alias = "isAuthenticating")]
        is_authenticating: bool,
        #[serde(default)]
        output: Vec<String>,
        #[serde(default)]
        error: Option<String>,
    },
    /// The permission mode (auto, don't ask) refused a tool call without asking.
    PermissionDenied {
        tool_name: String,
        #[serde(default)]
        tool_use_id: String,
        /// Set when a subagent made the call.
        #[serde(default)]
        agent_id: Option<String>,
        #[serde(default)]
        decision_reason_type: Option<String>,
        #[serde(default)]
        decision_reason: Option<String>,
        #[serde(default)]
        message: String,
    },
    /// The command and skill list changed (a skill was added, a plugin reloaded).
    CommandsChanged {
        #[serde(default)]
        commands: Vec<SlashCommand>,
    },

    // ---- subagents and background tasks ----
    /// A subagent, background shell or workflow started. `tool_use_id` is the Agent/Bash call it belongs to.
    TaskStarted {
        task_id: String,
        #[serde(default)]
        tool_use_id: Option<String>,
        #[serde(default)]
        description: String,
        #[serde(default)]
        subagent_type: Option<String>,
        /// local_agent | local_bash | local_workflow | ...
        #[serde(default)]
        task_type: Option<String>,
        #[serde(default)]
        workflow_name: Option<String>,
        #[serde(default)]
        is_backgrounded: bool,
        #[serde(default)]
        parent_task_id: Option<String>,
        #[serde(default)]
        prompt: Option<String>,
    },
    TaskProgress {
        task_id: String,
        #[serde(default)]
        tool_use_id: Option<String>,
        #[serde(default)]
        description: String,
        #[serde(default)]
        subagent_type: Option<String>,
        #[serde(default)]
        usage: TaskUsage,
        #[serde(default)]
        last_tool_name: Option<String>,
        /// A one-line progress summary, about every 30 seconds.
        #[serde(default)]
        summary: Option<String>,
    },
    TaskUpdated {
        task_id: String,
        #[serde(default)]
        patch: TaskPatch,
    },
    /// The task ended. `status`: completed | failed | stopped. `output_file` holds its output.
    TaskNotification {
        task_id: String,
        #[serde(default)]
        tool_use_id: Option<String>,
        status: String,
        #[serde(default)]
        task_type: Option<String>,
        #[serde(default)]
        output_file: String,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        usage: Option<TaskUsage>,
        #[serde(default)]
        duration_ms: Option<u64>,
    },
    /// The subagents and background tasks of the session that still run, nested ones included (the
    /// sidecar's own level list, sent whenever it changes). The session is `background` while any run
    /// after its turn ended.
    TasksRunning {
        #[serde(default)]
        tasks: Vec<cockpit_core::lifecycle::RunningTask>,
    },
    /// The main thread's oldest foreground tool call still running, once it has run a few seconds (the sidecar's
    /// `tool_running`); `None` when it returned or the turn ended. Kept on the session row (`Session.running_call`).
    ToolRunning {
        #[serde(default)]
        call: Option<crate::timing::types::ForegroundCall>,
    },
    /// The tasks running in the background now (the whole list each time).
    BackgroundTasksChanged {
        #[serde(default)]
        tasks: Vec<BackgroundTask>,
    },
    /// A message of a subagent's own conversation; `parent_tool_use_id` is the Agent call it runs under.
    SubagentMessage {
        parent_tool_use_id: String,
        #[serde(default)]
        agent_id: Option<String>,
        #[serde(default)]
        subagent_type: Option<String>,
        message: Message,
    },

    // ---- notices ----
    /// One of Claude Code's own notices. `priority`: low | medium | high | immediate.
    Notification {
        #[serde(default)]
        key: String,
        text: String,
        #[serde(default)]
        priority: String,
        #[serde(default)]
        color: Option<String>,
    },
    /// `level`: info | notice | suggestion | warning.
    Informational {
        content: String,
        #[serde(default)]
        level: String,
        #[serde(default)]
        tool_use_id: Option<String>,
        #[serde(default)]
        tag: Option<String>,
    },
    /// A hook ran. `outcome` (success | error | cancelled) and `exit_code` come with `response`.
    Hook {
        phase: HookPhase,
        #[serde(default)]
        hook_id: String,
        #[serde(default)]
        hook_name: String,
        #[serde(default)]
        hook_event: String,
        #[serde(default)]
        stdout: String,
        #[serde(default)]
        stderr: String,
        #[serde(default)]
        output: String,
        #[serde(default)]
        exit_code: Option<i64>,
        #[serde(default)]
        outcome: Option<String>,
    },
    /// The model refused; with `fallback_model` set, another model answered instead.
    ModelRefusal {
        original_model: String,
        #[serde(default)]
        fallback_model: Option<String>,
        #[serde(default)]
        content: String,
        #[serde(default)]
        api_refusal_category: Option<String>,
        /// retry | revert | sticky
        #[serde(default)]
        direction: Option<String>,
    },
    /// The conversation started over under a new id (`/clear`, a plan accepted with a fresh context).
    ConversationReset {
        new_conversation_id: String,
        #[serde(default)]
        trigger: Option<String>,
    },
    /// A predicted next prompt (only when prompt suggestions are on).
    PromptSuggestion { suggestion: String },
    /// One line for a group of tool calls.
    ToolUseSummary {
        summary: String,
        #[serde(default)]
        preceding_tool_use_ids: Vec<String>,
    },
    /// Memory files pulled into the turn: `{ path, scope, content? }` each.
    MemoryRecall {
        #[serde(default)]
        mode: String,
        #[serde(default)]
        memories: Vec<Value>,
    },
    /// The disk is full: the transcript is no longer being saved.
    SessionWritesLost {
        #[serde(default)]
        error_code: String,
        #[serde(default)]
        lost: Vec<String>,
    },
    /// `status`: started | installed | failed | completed.
    PluginInstall {
        status: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    /// An SDK message type this build has no shape for, or one whose shape changed: shown as it came.
    Other { sdk_type: String, raw: Value },
}

/// An agent the session can delegate to (`supportedAgents()`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AgentInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub model: Option<String>,
}

text_enum!(
    /// Where a `CommandList` came from: the session's own process, the last answer for the folder,
    /// or a short-lived process opened to ask.
    CommandsSource { Live, Cached, Probe }
);

/// What the slash menu lists.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CommandList {
    /// Every command and skill Claude Code accepts here, terminal-only ones left out for a live session.
    pub commands: Vec<SlashCommand>,
    pub agents: Vec<AgentInfo>,
    /// The names in `commands` that are skills. Known for a live session only.
    #[serde(default)]
    pub skills: Vec<String>,
    pub source: CommandsSource,
}

/// The signed-in account (`accountInfo()`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AccountInfo {
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub organization: Option<String>,
    /// max | pro | team | enterprise | ...
    #[serde(default, alias = "subscriptionType")]
    pub subscription_type: Option<String>,
    #[serde(default, alias = "tokenSource")]
    pub token_source: Option<String>,
    #[serde(default, alias = "apiKeySource")]
    pub api_key_source: Option<String>,
    #[serde(default, alias = "apiProvider")]
    pub api_provider: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct McpTool {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// One MCP server of a live session with its tools (`mcpServerStatus()`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct McpServerDetail {
    pub name: String,
    /// connected | failed | needs-auth | pending | disabled
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tools: Vec<McpTool>,
    /// `{ name, version }` as the server reports itself.
    #[serde(default, alias = "serverInfo")]
    pub server_info: Option<Value>,
}

/// What a view that opens in the middle of a turn has missed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LiveState {
    /// The session is open in the app's sidecar. `false`: everything else is empty.
    pub live: bool,
    /// A turn is running.
    pub busy: bool,
    /// The blocks being written now with all their text so far, as `Delta` events to start from.
    pub streaming: Vec<LiveEvent>,
    pub queue: Vec<QueuedMessage>,
    pub queue_held: bool,
    /// Subagents and background tasks that are running, as their `TaskStarted` events.
    pub tasks: Vec<LiveEvent>,
    pub permission_mode: Option<PermissionMode>,
}

/// The end of what a background shell or Monitor wrote (`AgentService::task_output`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskOutput {
    pub text: String,
    /// `text` is only the end of a longer output.
    pub truncated: bool,
    /// Nothing more will be written: the task ended (or the session is no longer open here).
    pub done: bool,
}

/// What rewinding the files to a prompt changes (`rewindFiles`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RewindPreview {
    /// `false` with `error`: there is no checkpoint for that prompt.
    #[serde(alias = "canRewind")]
    pub can_rewind: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, alias = "filesChanged")]
    pub files_changed: Vec<String>,
    #[serde(default)]
    pub insertions: u64,
    #[serde(default)]
    pub deletions: u64,
}

/// What to rewind: the files, the conversation, or both.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct RewindOptions {
    /// Restore every file the session changed since the prompt to what it was when the prompt was sent.
    #[serde(default)]
    pub files: bool,
    /// Continue the conversation from just before the prompt.
    #[serde(default)]
    pub conversation: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RewindOutcome {
    /// What the file rewind did; `None` when files were not asked for.
    pub files: Option<RewindPreview>,
    pub conversation: bool,
    /// The prompt that was rewound to, to put back in the composer.
    pub prompt: String,
}

/// What happens to one SDK message type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Becomes the `LiveEvent` with this `kind`.
    Forward(&'static str),
    /// The sidecar shapes it into other events; the text says which.
    Handled(&'static str),
    /// Dropped on purpose; the text says why.
    Ignore(&'static str),
}

/// Every member of the SDK's `SDKMessage` union, by `type` (`system` messages by `system/subtype`).
pub const SDK_COVERAGE: &[(&str, Decision)] = &[
    ("assistant", Decision::Handled("Message (main thread) or SubagentMessage, Usage, block_final, assistant_error, local_command_output")),
    ("user", Decision::Handled("Message with the tool's structured result, or SubagentMessage")),
    ("result", Decision::Handled("turn_result, then Usage and Finished")),
    ("stream_event", Decision::Handled("block_start, delta, block_final, stream_end (coalesced in the sidecar)")),
    ("system/init", Decision::Handled("Init")),
    ("system/compact_boundary", Decision::Handled("Compacted")),
    ("system/session_state_changed", Decision::Handled("StateChanged")),
    ("system/status", Decision::Forward("status")),
    ("system/api_retry", Decision::Forward("api_retry")),
    ("tool_progress", Decision::Forward("tool_progress")),
    ("system/thinking_tokens", Decision::Forward("thinking_tokens")),
    ("rate_limit_event", Decision::Forward("rate_limit")),
    ("auth_status", Decision::Forward("auth_status")),
    ("system/permission_denied", Decision::Forward("permission_denied")),
    ("system/local_command_output", Decision::Forward("local_command_output")),
    ("system/commands_changed", Decision::Forward("commands_changed")),
    ("system/task_started", Decision::Forward("task_started")),
    ("system/task_progress", Decision::Forward("task_progress")),
    ("system/task_updated", Decision::Forward("task_updated")),
    ("system/task_notification", Decision::Forward("task_notification")),
    ("system/background_tasks_changed", Decision::Forward("background_tasks_changed")),
    ("system/notification", Decision::Forward("notification")),
    ("system/informational", Decision::Forward("informational")),
    ("system/hook_started", Decision::Forward("hook")),
    ("system/hook_progress", Decision::Forward("hook")),
    ("system/hook_response", Decision::Forward("hook")),
    ("system/model_refusal_fallback", Decision::Forward("model_refusal")),
    ("system/model_refusal_no_fallback", Decision::Forward("model_refusal")),
    ("conversation_reset", Decision::Forward("conversation_reset")),
    ("prompt_suggestion", Decision::Forward("prompt_suggestion")),
    ("tool_use_summary", Decision::Forward("tool_use_summary")),
    ("system/memory_recall", Decision::Forward("memory_recall")),
    ("system/session_writes_lost", Decision::Forward("session_writes_lost")),
    ("system/plugin_install", Decision::Forward("plugin_install")),
    ("system/control_request_progress", Decision::Ignore("progress of the sidecar's own control requests, which it already times out")),
    ("system/worker_shutting_down", Decision::Ignore("lifecycle of a remote worker; sessions here run in a local process whose exit the sidecar reports")),
    ("system/files_persisted", Decision::Ignore("bookkeeping of Files API uploads, which the app does not use")),
    ("system/elicitation_complete", Decision::Ignore("closes an MCP elicitation; the app answers none yet (no onElicitation callback), so there is nothing to close")),
    ("system/mirror_error", Decision::Ignore("errors of the session-mirror transport, which the app does not use")),
];

/// Message types Claude Code sends that the SDK's types do not declare (seen on the wire, 2.1.337).
pub const UNDECLARED: &[(&str, Decision)] = &[("command_lifecycle", Decision::Forward("command_lifecycle"))];

fn decision(sdk_type: &str) -> Option<Decision> {
    SDK_COVERAGE.iter().chain(UNDECLARED).find(|(key, _)| *key == sdk_type).map(|(_, d)| *d)
}

/// One of the sidecar's `sdk` events → the live event, `None` for a type that is ignored on
/// purpose or shaped elsewhere. A type with no decision, or a payload that does not fit its
/// variant, becomes `Other` with the payload as it came.
pub fn from_sdk(sdk_type: &str, payload: &Value) -> Option<LiveEvent> {
    let other = || LiveEvent::Other { sdk_type: sdk_type.to_owned(), raw: payload.clone() };
    let kind = match decision(sdk_type) {
        Some(Decision::Forward(kind)) => kind,
        Some(Decision::Handled(_) | Decision::Ignore(_)) => return None,
        None => return Some(other()),
    };
    let mut fields = payload.as_object().cloned().unwrap_or_default();
    fields.insert("kind".into(), json!(kind));
    match sdk_type {
        "system/status" => {
            // The SDK spells modes its own way (`acceptEdits`); a mode this build does not know reads as none.
            let mode = fields.remove("permissionMode").and_then(|m| m.as_str().and_then(PermissionMode::from_sdk_name));
            fields.insert("permission_mode".into(), json!(mode));
        }
        "rate_limit_event" => {
            let info = fields.remove("rate_limit_info").unwrap_or(Value::Null);
            for (to, from) in [("status", "status"), ("rate_limit_type", "rateLimitType"), ("resets_at", "resetsAt"), ("utilization", "utilization"), ("overage_status", "overageStatus"), ("is_using_overage", "isUsingOverage")] {
                fields.insert(to.into(), info.get(from).cloned().unwrap_or(Value::Null));
            }
            fields.insert("raw".into(), info);
        }
        "system/hook_started" | "system/hook_progress" | "system/hook_response" => {
            fields.insert("phase".into(), json!(sdk_type.trim_start_matches("system/hook_")));
        }
        _ => {}
    }
    Some(serde_json::from_value(Value::Object(fields)).unwrap_or_else(|_| other()))
}

/// One of the sidecar's `live` events (already in `LiveEvent` shape). A shape this build does not
/// know is kept as `Other`.
pub fn from_sidecar(event: &Value) -> LiveEvent {
    serde_json::from_value(event.clone()).unwrap_or_else(|_| LiveEvent::Other { sdk_type: format!("sidecar/{}", event.get("kind").and_then(Value::as_str).unwrap_or("unknown")), raw: event.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    /// The body of `export declare type <name> = ...;` (up to the `;` that ends it at nesting depth 0).
    fn declaration<'a>(source: &'a str, name: &str) -> Option<&'a str> {
        let start = [format!("export declare type {name} = "), format!("declare type {name} = ")].iter().find_map(|head| source.find(head.as_str()).map(|at| at + head.len()))?;
        let mut depth = 0i32;
        for (i, c) in source[start..].char_indices() {
            match c {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => depth -= 1,
                ';' if depth == 0 => return Some(&source[start..start + i]),
                _ => {}
            }
        }
        None
    }

    /// The single-quoted literals of the top-level `field: '...'` of an object type.
    fn literals(body: &str, field: &str) -> Vec<String> {
        let needle = format!("\n    {field}: ");
        let Some(at) = body.find(&needle) else { return Vec::new() };
        let line = body[at + needle.len()..].lines().next().unwrap_or_default();
        line.split('\'').skip(1).step_by(2).map(str::to_owned).collect()
    }

    /// `type` or `system/subtype` of every member of a union, following aliases to other unions.
    fn keys(source: &str, name: &str, out: &mut BTreeMap<String, BTreeSet<String>>) {
        let body = declaration(source, name).unwrap_or_else(|| panic!("sdk.d.ts declares no type {name}"));
        if !body.trim_start().starts_with('{') {
            for member in body.split('|').map(str::trim) {
                assert!(member.chars().all(|c| c.is_alphanumeric() || c == '_'), "{name} is neither an object type nor a union of names: {member}");
                keys(source, member, out);
            }
            return;
        }
        let types = literals(body, "type");
        assert_eq!(types.len(), 1, "{name} has no single `type` literal");
        let found = if types[0] == "system" { literals(body, "subtype").into_iter().map(|s| format!("system/{s}")).collect() } else { vec![types[0].clone()] };
        assert!(!found.is_empty(), "{name} is a system message with no `subtype` literal");
        for key in found {
            out.entry(key).or_default().insert(name.to_owned());
        }
    }

    #[test]
    fn sdk_coverage_is_decided_for_every_message_type() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/claude/node_modules/@anthropic-ai/claude-agent-sdk/sdk.d.ts");
        let Ok(source) = std::fs::read_to_string(&path) else {
            eprintln!("skipped: {} is not installed (run `bun install` in sidecar/claude)", path.display());
            return;
        };
        let mut declared = BTreeMap::new();
        keys(&source, "SDKMessage", &mut declared);
        let members: usize = declared.values().map(BTreeSet::len).sum();
        assert!(members >= 40, "the SDKMessage union was not read: {members} members");

        let decided: BTreeSet<&str> = SDK_COVERAGE.iter().map(|(key, _)| *key).collect();
        assert_eq!(decided.len(), SDK_COVERAGE.len(), "a type is listed twice in SDK_COVERAGE");
        let undecided: Vec<_> = declared.iter().filter(|(key, _)| !decided.contains(key.as_str())).collect();
        assert!(undecided.is_empty(), "the SDK sends message types with no decision in SDK_COVERAGE (forward, handled or ignore with a reason): {undecided:?}");
        let stale: Vec<_> = decided.iter().filter(|key| !declared.contains_key(**key)).collect();
        assert!(stale.is_empty(), "SDK_COVERAGE lists types the SDK no longer declares: {stale:?}");
        for (key, _) in UNDECLARED {
            assert!(!declared.contains_key(*key), "{key} is declared by the SDK now: move it from UNDECLARED to SDK_COVERAGE");
        }

        let count = |pick: fn(&Decision) -> bool| declared.iter().filter(|(key, _)| pick(&decision(key).unwrap())).map(|(_, names)| names.len()).sum::<usize>();
        let (forwarded, handled, ignored) = (count(|d| matches!(d, Decision::Forward(_))), count(|d| matches!(d, Decision::Handled(_))), count(|d| matches!(d, Decision::Ignore(_))));
        println!("SDK message coverage: {members} types, {forwarded} forwarded as live events, {handled} shaped by the sidecar, {ignored} ignored on purpose");
        assert_eq!(forwarded + handled + ignored, members);
    }

    #[test]
    fn every_forwarded_kind_is_a_live_event_variant() {
        // A variant exists for a kind when the tag is accepted: the error then names a missing field, not the variant.
        for (key, decision) in SDK_COVERAGE.iter().chain(UNDECLARED) {
            let Decision::Forward(kind) = decision else { continue };
            if let Err(e) = serde_json::from_value::<LiveEvent>(json!({ "kind": kind })) {
                assert!(!e.to_string().contains("unknown variant"), "{key} forwards to `{kind}`, which is not a LiveEvent variant: {e}");
            }
        }
    }

    #[test]
    fn sdk_messages_become_typed_events_and_unknown_ones_pass_through() {
        assert_eq!(
            from_sdk("system/status", &json!({"type": "system", "subtype": "status", "status": null, "permissionMode": "acceptEdits", "uuid": "u"})),
            Some(LiveEvent::Status { status: None, permission_mode: Some(PermissionMode::AcceptEdits), compact_result: None, compact_error: None })
        );
        let limit = from_sdk("rate_limit_event", &json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed_warning", "resetsAt": 1796695200u64, "rateLimitType": "seven_day", "utilization": 0.64, "isUsingOverage": false}}));
        assert!(matches!(limit, Some(LiveEvent::RateLimit { ref status, resets_at: Some(1796695200), utilization: Some(u), is_using_overage: Some(false), .. }) if status == "allowed_warning" && u == 0.64), "{limit:?}");
        assert!(matches!(from_sdk("tool_progress", &json!({"tool_use_id": "t1", "tool_name": "Bash", "parent_tool_use_id": null, "elapsed_time_seconds": 42})), Some(LiveEvent::ToolProgress { elapsed_time_seconds, .. }) if elapsed_time_seconds == 42.0));
        assert!(matches!(from_sdk("system/hook_response", &json!({"hook_id": "h", "hook_name": "Stop:verify", "hook_event": "Stop", "exit_code": 2, "outcome": "error", "stdout": "", "stderr": "no", "output": ""})), Some(LiveEvent::Hook { phase: HookPhase::Response, exit_code: Some(2), .. })));
        assert!(matches!(from_sdk("system/task_started", &json!({"task_id": "k1", "tool_use_id": "t9", "description": "Explore", "task_type": "local_agent"})), Some(LiveEvent::TaskStarted { is_backgrounded: false, .. })));
        assert!(matches!(from_sdk("command_lifecycle", &json!({"command_uuid": "c", "state": "started"})), Some(LiveEvent::CommandLifecycle { .. })));
        // Ignored on purpose and shaped elsewhere: nothing. Unknown, or not the declared shape: kept whole.
        assert_eq!(from_sdk("system/files_persisted", &json!({})), None);
        assert_eq!(from_sdk("assistant", &json!({})), None);
        assert_eq!(from_sdk("brand_new", &json!({"x": 1})), Some(LiveEvent::Other { sdk_type: "brand_new".into(), raw: json!({"x": 1}) }));
        assert!(matches!(from_sdk("system/api_retry", &json!({"attempt": "three"})), Some(LiveEvent::Other { .. })));
        assert!(matches!(from_sidecar(&json!({"kind": "delta", "message_id": "m", "index": 0, "block": "thinking", "text": "hm", "parent_tool_use_id": null})), LiveEvent::Delta { block: StreamBlockKind::Thinking, .. }));
        assert!(matches!(from_sidecar(&json!({"kind": "secrets_redacted", "names": ["API_KEY"]})), LiveEvent::SecretsRedacted { ref names } if names == &["API_KEY".to_string()]));
        assert!(matches!(from_sidecar(&json!({"kind": "new_thing"})), LiveEvent::Other { ref sdk_type, .. } if sdk_type == "sidecar/new_thing"));
    }
}
