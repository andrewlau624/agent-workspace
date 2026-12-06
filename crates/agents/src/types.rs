//! Types shared by every adapter and sent to the UI. Harness-specific shapes are normalized into these.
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
    ToolResult { tool_call_id: String, text: String, is_error: bool },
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
    /// A turn ended. The session may stay open for another `send`.
    Finished { session_id: SessionId, harness: Harness, ok: bool, result: Option<String>, error: Option<String> },
}

impl AgentEvent {
    pub fn session_id(&self) -> &str {
        match self {
            AgentEvent::Message { session_id, .. }
            | AgentEvent::StateChanged { session_id, .. }
            | AgentEvent::RequestCancelled { session_id, .. }
            | AgentEvent::Finished { session_id, .. } => session_id,
            AgentEvent::PermissionRequested(p) => &p.session_id,
            AgentEvent::QuestionAsked(q) => &q.session_id,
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
    use serde_json::json;

    #[test]
    fn reply_parses_inbox_answers() {
        assert_eq!(Reply::from_answer(&json!({"type": "allow"})).unwrap(), Reply::Allow { always: false, updated_input: None });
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
