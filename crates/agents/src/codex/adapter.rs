//! Codex adapter: one `codex app-server` process for every Codex session the app drives.
//!
//! A thread is driven only while the server has it loaded: `thread/start` and `thread/resume` load
//! it, and a restarted server has none, so `send` resumes a thread first when needed. Live events
//! are the server's notifications; approvals and questions are requests it sends and waits on,
//! answered in `reply`. Shapes follow the app-server schema of codex-cli 0.142.5
//! (`codex app-server generate-ts`).
use super::client::{find_binary, CodexClient, Handler, Incoming};
use crate::adapter::{AgentAdapter, Capabilities};
use crate::inspect::types::{Effort, ModelInfo, ModelsSource};
use crate::live::{LiveEvent, StreamBlockKind};
use crate::types::{
    AgentEvent, Attachment, Block, DiffHunk, Message, PermissionMode, PermissionRequest, Question, QuestionOption, QuestionRequest, Reply, RequestId, Role, SessionId, SessionSummary,
    StartOpts, TodoItem, TodoStatus, ToolDetail, UsageEvent, UsageKind,
};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use cockpit_core::types::{Harness, SessionState};
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

const HARNESS: Harness = Harness::Codex;
const LIST_PAGE: u32 = 100;
const LIST_MAX_PAGES: usize = 10;
/// Thread sources shown as sessions: the CLI, the desktop/IDE app, `codex exec` and app-server
/// clients (this app). Subagent threads belong to their parent.
const SOURCE_KINDS: [&str; 4] = ["cli", "vscode", "exec", "appServer"];

/// The options a thread that is loaded again gets besides its id (its MCP servers and the
/// connectors off for it): the session's launch record as it stands now (`launch::reopen_opts`).
pub type ReopenOpts = Arc<dyn Fn(&str) -> Result<StartOpts> + Send + Sync>;

pub struct CodexAdapter {
    inner: Arc<Inner>,
    reopen: Option<ReopenOpts>,
}

struct Inner {
    client: CodexClient,
    events: broadcast::Sender<AgentEvent>,
    tracker: Mutex<Tracker>,
}

/// A request the server sent and is waiting on.
#[derive(Debug, Clone)]
struct ServerRequest {
    rpc_id: Value,
    method: String,
    params: Value,
}

#[derive(Default)]
struct Tracker {
    /// Threads the running server has loaded (`thread/start` / `thread/resume` / `thread/fork`).
    loaded: HashSet<String>,
    /// thread → the turn in progress (for `turn/interrupt` and `turn/steer`).
    active_turns: HashMap<String, String>,
    /// thread → last agent message text of the turn, reported as its result.
    last_text: HashMap<String, String>,
    /// thread → the last `ThreadTokenUsage`, reported when the turn ends.
    last_usage: HashMap<String, Value>,
    pending: HashMap<RequestId, ServerRequest>,
    /// thread → (model, effort) chosen while it was not running, sent with its next `turn/start`.
    next_turn: HashMap<String, (Option<String>, Option<Effort>)>,
}

fn text_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn secs_to_rfc3339(secs: Option<i64>) -> Option<String> {
    chrono::DateTime::from_timestamp(secs?, 0).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// The request id the app sees for a server request: `<kind>:<thread>:<json-rpc id>`.
fn request_id(method: &str, thread: &str, rpc_id: &Value) -> RequestId {
    let kind = match method {
        "item/commandExecution/requestApproval" => "cmd",
        "item/fileChange/requestApproval" => "file",
        "item/permissions/requestApproval" => "perm",
        "item/tool/requestUserInput" => "input",
        "mcpServer/elicitation/request" => "mcp",
        _ => "req",
    };
    let rpc = rpc_id.as_str().map(str::to_owned).unwrap_or_else(|| rpc_id.to_string());
    format!("{kind}:{thread}:{rpc}")
}

/// `Effort` in Codex's spelling. Codex has no `max`; its highest is `xhigh`.
pub fn codex_effort(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::Xhigh | Effort::Max => "xhigh",
    }
}

/// (approvalPolicy, sandbox) for a permission mode. `None` leaves both to the user's Codex config.
fn policy(mode: Option<PermissionMode>, read_only: bool) -> (Option<&'static str>, Option<&'static str>) {
    let (approval, sandbox) = match mode {
        None => (None, None),
        Some(PermissionMode::Default | PermissionMode::AcceptEdits | PermissionMode::Auto) => (Some("on-request"), Some("workspace-write")),
        Some(PermissionMode::Plan) => (Some("on-request"), Some("read-only")),
        Some(PermissionMode::DontAsk) => (Some("never"), Some("workspace-write")),
        Some(PermissionMode::BypassPermissions) => (Some("never"), Some("danger-full-access")),
    };
    (approval, if read_only { Some("read-only") } else { sandbox })
}

/// The `mcpServers` object (Claude shape: name → `{command, args, env}` or `{url}`) as thread
/// `config` overrides (`mcp_servers.<name>`), which add to the servers in the user's Codex config.
/// Codex starts a thread's MCP servers before the thread id is known, so the cockpit server finds
/// its session by folder (as for a shared OpenCode folder): every id variable is blanked and
/// `CLAUDE_PROJECT_DIR` is the session's cwd. Connectors switched off for the session are left out.
fn mcp_config(servers: Option<&Value>, dir: &Path, off: &[String]) -> Map<String, Value> {
    let mut config = Map::new();
    let Some(servers) = servers.and_then(Value::as_object) else { return config };
    for (name, server) in servers.iter().filter(|(name, _)| !off.contains(name)) {
        let entry = if let Some(command) = server.get("command").and_then(Value::as_str) {
            let mut env = server.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
            if name == "cockpit" {
                for key in crate::mcp::server::SESSION_ENV {
                    env.insert((*key).into(), json!(""));
                }
                env.insert("CLAUDE_PROJECT_DIR".into(), json!(dir.to_string_lossy()));
            }
            json!({ "command": command, "args": server.get("args").cloned().unwrap_or(json!([])), "env": env })
        } else if let Some(url) = server.get("url").and_then(Value::as_str) {
            json!({ "url": url })
        } else {
            continue;
        };
        config.insert(format!("mcp_servers.{name}"), entry);
    }
    config
}

/// The user's message as turn input: the text, then images as data URLs. Codex takes no PDFs.
fn user_input(text: &str, attachments: &[Attachment]) -> Result<Vec<Value>> {
    let mut input = vec![json!({ "type": "text", "text": text, "text_elements": [] })];
    for a in attachments {
        anyhow::ensure!(a.media_type.starts_with("image/"), "Codex takes images, not {} ({})", a.media_type, a.name.as_deref().unwrap_or("attachment"));
        input.push(json!({ "type": "image", "url": format!("data:{};base64,{}", a.media_type, a.data) }));
    }
    Ok(input)
}

pub(crate) fn session_summary(t: &Value) -> Option<SessionSummary> {
    let title = text_of(t, "name").filter(|n| !n.is_empty()).or_else(|| text_of(t, "preview").filter(|p| !p.is_empty()).map(|p| crate::claude::transcript::truncate(p.lines().next().unwrap_or_default(), 80)));
    Some(SessionSummary {
        id: text_of(t, "id")?,
        harness: HARNESS,
        title,
        cwd: text_of(t, "cwd"),
        branch: t.pointer("/gitInfo/branch").and_then(Value::as_str).map(str::to_owned),
        updated_at: secs_to_rfc3339(t.get("updatedAt").and_then(Value::as_i64)).unwrap_or_default(),
        created_at: secs_to_rfc3339(t.get("createdAt").and_then(Value::as_i64)),
        transcript_path: None,
    })
}

/// Lines of a unified diff as hunks. Text before the first `@@` header is skipped.
fn parse_hunks(diff: &str) -> Vec<DiffHunk> {
    let mut hunks: Vec<DiffHunk> = Vec::new();
    for line in diff.lines() {
        if let Some(header) = line.strip_prefix("@@ ") {
            let mut nums = header.split_whitespace().take(2).map(|r| {
                let mut parts = r[1..].splitn(2, ',');
                let start = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                (start, parts.next().and_then(|n| n.parse().ok()).unwrap_or(1))
            });
            let ((old_start, old_lines), (new_start, new_lines)) = (nums.next().unwrap_or_default(), nums.next().unwrap_or_default());
            hunks.push(DiffHunk { old_start, old_lines, new_start, new_lines, lines: Vec::new() });
        } else if let Some(hunk) = hunks.last_mut().filter(|_| line.starts_with([' ', '-', '+'])) {
            hunk.lines.push(line.to_owned());
        }
    }
    hunks
}

/// The id of one file of a `fileChange` item: each file is its own call, like an Edit.
fn change_id(item_id: &str, index: usize) -> String {
    format!("{item_id}#{index}")
}

fn changes(item: &Value) -> impl Iterator<Item = (usize, &Value)> {
    item.get("changes").and_then(Value::as_array).into_iter().flatten().enumerate()
}

fn call(id: String, name: &str, input: Value) -> Block {
    Block::ToolCall { input_summary: crate::claude::transcript::summarize_input(name, &input), id, name: name.to_owned(), input }
}

/// The tool calls an item stands for, as they are known when it starts.
fn item_calls(item: &Value) -> Vec<Block> {
    let id = text_of(item, "id").unwrap_or_default();
    match item.get("type").and_then(Value::as_str).unwrap_or_default() {
        "commandExecution" => vec![call(id, "Bash", json!({ "command": item.get("command"), "cwd": item.get("cwd") }))],
        "fileChange" => changes(item)
            .map(|(i, c)| {
                let created = c.pointer("/kind/type").and_then(Value::as_str) == Some("add");
                call(change_id(&id, i), if created { "Write" } else { "Edit" }, json!({ "file_path": c.get("path") }))
            })
            .collect(),
        "mcpToolCall" => {
            let name = crate::profiles::service::mcp_tool_prefix(item.get("server").and_then(Value::as_str).unwrap_or("mcp"));
            vec![call(id, &format!("{name}__{}", item.get("tool").and_then(Value::as_str).unwrap_or("tool")), item.get("arguments").cloned().unwrap_or(Value::Null))]
        }
        "dynamicToolCall" => vec![call(id, item.get("tool").and_then(Value::as_str).unwrap_or("tool"), item.get("arguments").cloned().unwrap_or(Value::Null))],
        "webSearch" => vec![call(id, "WebSearch", json!({ "query": item.get("query") }))],
        "imageView" => vec![call(id, "ViewImage", json!({ "path": item.get("path") }))],
        "collabAgentToolCall" => vec![call(id, "Agent", json!({ "description": item.get("tool"), "prompt": item.get("prompt"), "model": item.get("model") }))],
        _ => Vec::new(),
    }
}

fn failed(item: &Value) -> bool {
    matches!(item.get("status").and_then(Value::as_str), Some("failed" | "declined"))
}

/// The results of a finished item's tool calls (same ids as `item_calls`).
fn item_results(item: &Value) -> Vec<Block> {
    let id = text_of(item, "id").unwrap_or_default();
    let result = |text: String, is_error: bool, detail: Option<ToolDetail>| Block::ToolResult { tool_call_id: id.clone(), text, is_error, detail };
    match item.get("type").and_then(Value::as_str).unwrap_or_default() {
        "commandExecution" => {
            let output = text_of(item, "aggregatedOutput").unwrap_or_default();
            let exit_failed = item.get("exitCode").and_then(Value::as_i64).is_some_and(|c| c != 0);
            let declined = item.get("status").and_then(Value::as_str) == Some("declined");
            let text = if declined && output.is_empty() { "The command was declined.".to_owned() } else { output.clone() };
            vec![result(text, failed(item) || exit_failed, Some(ToolDetail::Command { stdout: output, stderr: String::new(), interrupted: false, background_task_id: None }))]
        }
        "fileChange" => changes(item)
            .map(|(i, c)| {
                let diff = text_of(c, "diff").unwrap_or_default();
                let file_path = text_of(c, "path").unwrap_or_default();
                let created = c.pointer("/kind/type").and_then(Value::as_str) == Some("add");
                let hunks = if created { Vec::new() } else { parse_hunks(&diff) };
                let detail = ToolDetail::FileChange { file_path, created, hunks, old_string: None, new_string: None, content: created.then(|| diff.clone()) };
                Block::ToolResult { tool_call_id: change_id(&id, i), text: diff, is_error: failed(item), detail: Some(detail) }
            })
            .collect(),
        "mcpToolCall" => {
            let error = item.pointer("/error/message").and_then(Value::as_str).map(str::to_owned);
            let text = error.clone().unwrap_or_else(|| {
                let content = item.pointer("/result/content").and_then(Value::as_array).into_iter().flatten();
                content.map(|p| text_of(p, "text").unwrap_or_else(|| p.to_string())).collect::<Vec<_>>().join("\n")
            });
            vec![result(text, error.is_some() || failed(item), None)]
        }
        "dynamicToolCall" => {
            let content = item.get("contentItems").and_then(Value::as_array).into_iter().flatten();
            let text = content.map(|p| text_of(p, "text").unwrap_or_else(|| p.to_string())).collect::<Vec<_>>().join("\n");
            vec![result(text, item.get("success").and_then(Value::as_bool) == Some(false), None)]
        }
        "webSearch" | "imageView" => vec![result(String::new(), false, None)],
        "collabAgentToolCall" => vec![result(String::new(), failed(item), None)],
        _ => Vec::new(),
    }
}

/// The text blocks a finished item carries, with the role of its message.
fn item_text(item: &Value) -> Option<(Role, Block)> {
    match item.get("type").and_then(Value::as_str)? {
        "userMessage" => {
            let parts: Vec<String> = item
                .get("content")?
                .as_array()?
                .iter()
                .filter_map(|c| match c.get("type").and_then(Value::as_str) {
                    Some("text") => text_of(c, "text"),
                    Some("image" | "localImage") => Some("[image]".into()),
                    Some("skill" | "mention") => text_of(c, "name").map(|n| format!("${n}")),
                    _ => None,
                })
                .collect();
            Some((Role::User, Block::Text { text: parts.join("\n") }))
        }
        "agentMessage" | "plan" => text_of(item, "text").filter(|t| !t.is_empty()).map(|text| (Role::Assistant, Block::Text { text })),
        "reasoning" => {
            let summary: Vec<String> = item.get("summary").and_then(Value::as_array).into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect();
            let text = if summary.is_empty() { item.get("content").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n") } else { summary.join("\n") };
            (!text.is_empty()).then_some((Role::Assistant, Block::Thinking { text }))
        }
        _ => None,
    }
}

/// One finished item of a stored turn → a message (text, or the tool calls with their results).
fn history_message(thread: &str, item: &Value, timestamp: Option<String>) -> Option<Message> {
    let id = text_of(item, "id");
    let (role, blocks) = match item_text(item) {
        Some((role, block)) => (role, vec![block]),
        None => {
            let blocks: Vec<Block> = item_calls(item).into_iter().chain(item_results(item)).collect();
            (Role::Assistant, blocks)
        }
    };
    (!blocks.is_empty()).then(|| Message { id, session_id: thread.to_owned(), role, blocks, timestamp })
}

/// A stored thread (`thread/read` with turns) → its messages, oldest first.
pub(crate) fn thread_messages(thread: &Value) -> Vec<Message> {
    let id = text_of(thread, "id").unwrap_or_default();
    let turns = thread.get("turns").and_then(Value::as_array).into_iter().flatten();
    turns
        .flat_map(|turn| {
            let at = secs_to_rfc3339(turn.get("startedAt").and_then(Value::as_i64));
            let id = id.clone();
            turn.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(move |item| history_message(&id, item, at.clone()))
        })
        .collect()
}

/// A request the server sent → what the app shows for it. `None`: the app does not handle it.
fn request_event(request_id: RequestId, method: &str, p: &Value) -> Option<AgentEvent> {
    let thread = text_of(p, "threadId").unwrap_or_default();
    let reason = text_of(p, "reason").filter(|r| !r.is_empty());
    let permission = |tool: &str, input: Value, title: String| PermissionRequest {
        title: Some(title),
        description: reason.clone(),
        can_always_allow: true,
        tool_use_id: text_of(p, "itemId"),
        ..PermissionRequest::tool(request_id.clone(), thread.clone(), HARNESS, tool.to_owned(), input)
    };
    Some(match method {
        "item/commandExecution/requestApproval" => {
            let command = text_of(p, "command").unwrap_or_default();
            let title = if command.is_empty() { "Run a command?".to_owned() } else { format!("Run {}?", crate::claude::transcript::truncate(&command, 80)) };
            AgentEvent::PermissionRequested(permission("Bash", json!({ "command": command, "cwd": p.get("cwd"), "network": p.get("networkApprovalContext") }), title))
        }
        "item/fileChange/requestApproval" => AgentEvent::PermissionRequested(permission("Edit", json!({ "grant_root": p.get("grantRoot") }), "Apply file changes?".into())),
        "item/permissions/requestApproval" => AgentEvent::PermissionRequested(permission("Permissions", json!({ "cwd": p.get("cwd"), "permissions": p.get("permissions") }), "Allow more access?".into())),
        "item/tool/requestUserInput" => {
            let questions = p
                .get("questions")?
                .as_array()?
                .iter()
                .filter_map(|q| {
                    let options: Vec<QuestionOption> = q.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(|o| Some(QuestionOption { label: text_of(o, "label")?, description: text_of(o, "description"), value: None })).collect();
                    Some(Question {
                        key: text_of(q, "id")?,
                        question: text_of(q, "question").unwrap_or_default(),
                        header: text_of(q, "header").filter(|h| !h.is_empty()),
                        allow_custom: options.is_empty() || q.get("isOther").and_then(Value::as_bool).unwrap_or(false),
                        options,
                        multi_select: false,
                        value_type: "string".into(),
                        required: true,
                    })
                })
                .collect();
            AgentEvent::QuestionAsked(QuestionRequest { request_id, session_id: thread, harness: HARNESS, title: None, questions, raw: p.clone() })
        }
        "mcpServer/elicitation/request" => {
            let server = text_of(p, "serverName").unwrap_or_default();
            let message = text_of(p, "message").unwrap_or_default();
            if p.get("mode").and_then(Value::as_str) == Some("url") {
                let input = json!({ "url": p.get("url"), "server": server });
                AgentEvent::PermissionRequested(PermissionRequest { title: Some(format!("{server}: {message}")), description: text_of(p, "url"), ..PermissionRequest::tool(request_id, thread, HARNESS, "Elicitation".into(), input) })
            } else {
                let schema = p.get("requestedSchema").cloned().unwrap_or(Value::Null);
                let required: Vec<&str> = schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
                let questions = schema
                    .get("properties")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                    .map(|(key, field)| {
                        let options: Vec<QuestionOption> = field.get("enum").and_then(Value::as_array).into_iter().flatten().map(|v| QuestionOption { label: v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()), description: None, value: Some(v.clone()) }).collect();
                        Question {
                            key: key.clone(),
                            question: text_of(field, "title").or_else(|| text_of(field, "description")).unwrap_or_else(|| key.clone()),
                            header: text_of(field, "description"),
                            allow_custom: options.is_empty(),
                            options,
                            multi_select: false,
                            value_type: text_of(field, "type").unwrap_or_else(|| "string".into()),
                            required: required.contains(&key.as_str()),
                        }
                    })
                    .collect();
                AgentEvent::QuestionAsked(QuestionRequest { request_id, session_id: thread, harness: HARNESS, title: Some(format!("{server}: {message}")), questions, raw: p.clone() })
            }
        }
        _ => return None,
    })
}

/// An answer's values as Codex's list of strings.
fn answer_strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().flat_map(answer_strings).collect(),
        Value::String(s) => vec![s.clone()],
        Value::Null => Vec::new(),
        other => vec![other.to_string()],
    }
}

/// The `result` that answers a server request with the user's reply.
fn reply_result(method: &str, params: &Value, reply: Reply) -> Result<Value> {
    Ok(match (method, reply) {
        ("item/commandExecution/requestApproval" | "item/fileChange/requestApproval", Reply::Allow { always, session, .. }) => json!({ "decision": if always || session { "acceptForSession" } else { "accept" } }),
        ("item/commandExecution/requestApproval" | "item/fileChange/requestApproval", Reply::Deny { interrupt, .. }) => json!({ "decision": if interrupt { "cancel" } else { "decline" } }),
        ("item/commandExecution/requestApproval" | "item/fileChange/requestApproval", Reply::Cancel) => json!({ "decision": "cancel" }),
        ("item/permissions/requestApproval", Reply::Allow { always, session, .. }) => {
            // Grants what was asked: the requested profile without its empty parts.
            let asked = params.get("permissions").and_then(Value::as_object).cloned().unwrap_or_default();
            let granted: Map<String, Value> = asked.into_iter().filter(|(_, v)| !v.is_null()).collect();
            json!({ "permissions": granted, "scope": if always || session { "session" } else { "turn" } })
        }
        ("item/permissions/requestApproval", Reply::Deny { .. } | Reply::Cancel) => json!({ "permissions": {}, "scope": "turn" }),
        ("item/tool/requestUserInput", Reply::Answers { answers }) => {
            let answers: Map<String, Value> = answers.into_iter().map(|(k, v)| (k, json!({ "answers": answer_strings(&v) }))).collect();
            json!({ "answers": answers })
        }
        ("item/tool/requestUserInput", Reply::Deny { .. } | Reply::Cancel) => json!({ "answers": {} }),
        ("mcpServer/elicitation/request", Reply::Answers { answers }) => json!({ "action": "accept", "content": answers, "_meta": null }),
        ("mcpServer/elicitation/request", Reply::Allow { .. }) => json!({ "action": "accept", "content": null, "_meta": null }),
        ("mcpServer/elicitation/request", Reply::Deny { .. }) => json!({ "action": "decline", "content": null, "_meta": null }),
        ("mcpServer/elicitation/request", Reply::Cancel) => json!({ "action": "cancel", "content": null, "_meta": null }),
        (method, reply) => bail!("reply {reply:?} does not fit a Codex {method} request"),
    })
}

impl Inner {
    fn emit(&self, event: AgentEvent) {
        let _ = self.events.send(event);
    }

    fn state(&self, session_id: &str, state: SessionState) {
        self.emit(AgentEvent::StateChanged { session_id: session_id.to_owned(), harness: HARNESS, state });
    }

    fn message(&self, thread: &str, id: String, role: Role, blocks: Vec<Block>) {
        if blocks.is_empty() {
            return;
        }
        self.emit(AgentEvent::Message { session_id: thread.to_owned(), message: Message { id: Some(id), session_id: thread.to_owned(), role, blocks, timestamp: Some(cockpit_core::now()) } });
    }

    fn live(&self, thread: &str, event: LiveEvent) {
        self.emit(AgentEvent::Live { session_id: thread.to_owned(), event });
    }

    fn on_incoming(&self, incoming: Incoming) {
        match incoming {
            Incoming::Notification { method, params } => self.on_notification(&method, &params),
            Incoming::Request { id, method, params } => self.on_request(id, &method, params),
            Incoming::Exited => self.on_exit(),
        }
    }

    /// The server is gone: what it had loaded, was running and was asking is gone with it.
    fn on_exit(&self) {
        let (turns, pending) = {
            let mut t = self.tracker.lock().unwrap();
            t.loaded.clear();
            t.last_text.clear();
            (t.active_turns.drain().collect::<Vec<_>>(), t.pending.drain().collect::<Vec<_>>())
        };
        for (request_id, request) in pending {
            self.emit(AgentEvent::RequestCancelled { session_id: text_of(&request.params, "threadId").unwrap_or_default(), request_id });
        }
        for (thread, _) in turns {
            self.emit(AgentEvent::Finished { session_id: thread.clone(), harness: HARNESS, ok: false, result: None, error: Some("the Codex app-server exited".into()), failure: None, decode_errors: Vec::new() });
            self.state(&thread, SessionState::Idle);
        }
    }

    fn on_request(&self, rpc_id: Value, method: &str, params: Value) {
        let thread = text_of(&params, "threadId").unwrap_or_default();
        let request_id = request_id(method, &thread, &rpc_id);
        let Some(event) = request_event(request_id.clone(), method, &params) else {
            if let Err(e) = self.client.respond_error(&rpc_id, -32601, &format!("Agent Cockpit does not handle {method}")) {
                eprintln!("cockpit: codex: could not refuse {method}: {e:#}");
            }
            return;
        };
        self.tracker.lock().unwrap().pending.insert(request_id, ServerRequest { rpc_id, method: method.to_owned(), params });
        self.state(&thread, SessionState::Waiting);
        self.emit(event);
    }

    fn on_notification(&self, method: &str, p: &Value) {
        let thread = text_of(p, "threadId").unwrap_or_default();
        match method {
            "turn/started" => {
                if let Some(turn) = p.pointer("/turn/id").and_then(Value::as_str) {
                    self.tracker.lock().unwrap().active_turns.insert(thread.clone(), turn.to_owned());
                }
                self.state(&thread, SessionState::Working);
            }
            "turn/completed" => {
                let turn = p.get("turn").cloned().unwrap_or(Value::Null);
                let (result, usage) = {
                    let mut t = self.tracker.lock().unwrap();
                    t.active_turns.remove(&thread);
                    (t.last_text.remove(&thread), t.last_usage.remove(&thread))
                };
                if let Some(usage) = usage {
                    self.emit(AgentEvent::Usage(UsageEvent { kind: Some(UsageKind::Turn), duration_ms: turn.get("durationMs").and_then(Value::as_u64), ..usage_event(&thread, &usage) }));
                }
                let status = turn.get("status").and_then(Value::as_str).unwrap_or("completed");
                let ok = status == "completed";
                let error = (!ok).then(|| turn.pointer("/error/message").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| status.to_owned()));
                self.emit(AgentEvent::Finished { session_id: thread.clone(), harness: HARNESS, ok, result: if ok { result } else { None }, error, failure: None, decode_errors: Vec::new() });
                self.state(&thread, SessionState::Idle);
            }
            "item/started" => {
                let item = p.get("item").unwrap_or(&Value::Null);
                let id = text_of(item, "id").unwrap_or_default();
                if item.get("type").and_then(Value::as_str) == Some("agentMessage") {
                    self.live(&thread, LiveEvent::BlockStart { message_id: id, index: 0, block: StreamBlockKind::Text, tool_use_id: None, tool_name: None, parent_tool_use_id: None });
                } else {
                    self.message(&thread, id, Role::Assistant, item_calls(item));
                }
            }
            "item/agentMessage/delta" => {
                if let (Some(id), Some(delta)) = (text_of(p, "itemId"), text_of(p, "delta")) {
                    self.live(&thread, LiveEvent::Delta { message_id: id, index: 0, block: StreamBlockKind::Text, text: delta, parent_tool_use_id: None });
                }
            }
            "item/completed" => {
                let item = p.get("item").unwrap_or(&Value::Null);
                let id = text_of(item, "id").unwrap_or_default();
                if let Some((role, block)) = item_text(item) {
                    if item.get("type").and_then(Value::as_str) == Some("agentMessage") {
                        if let Block::Text { text } = &block {
                            self.tracker.lock().unwrap().last_text.insert(thread.clone(), text.clone());
                        }
                        self.live(&thread, LiveEvent::BlockFinal { message_id: id.clone(), index: 0, uuid: Some(id.clone()), parent_tool_use_id: None });
                    }
                    self.message(&thread, id, role, vec![block]);
                } else {
                    self.message(&thread, format!("{id}:result"), Role::Assistant, item_results(item));
                }
            }
            "turn/plan/updated" => {
                let todos: Vec<TodoItem> = p
                    .get("plan")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| {
                        let status = match s.get("status").and_then(Value::as_str)? {
                            "pending" => TodoStatus::Pending,
                            "inProgress" => TodoStatus::InProgress,
                            _ => TodoStatus::Completed,
                        };
                        Some(TodoItem { id: None, content: text_of(s, "step")?, status, active_form: None })
                    })
                    .collect();
                let id = format!("plan:{}", text_of(p, "turnId").unwrap_or_default());
                let call = Block::ToolCall { id: id.clone(), name: "TodoWrite".into(), input_summary: format!("{} steps", todos.len()), input: json!({ "explanation": p.get("explanation") }) };
                let result = Block::ToolResult { tool_call_id: id.clone(), text: String::new(), is_error: false, detail: Some(ToolDetail::Todos { todos }) };
                self.message(&thread, id, Role::Assistant, vec![call, result]);
            }
            "thread/tokenUsage/updated" => {
                let usage = p.get("tokenUsage").cloned().unwrap_or(Value::Null);
                self.emit(AgentEvent::Usage(UsageEvent { kind: Some(UsageKind::Message), context_tokens: None, context_window: None, ..usage_event(&thread, &usage) }));
                self.tracker.lock().unwrap().last_usage.insert(thread, usage);
            }
            "serverRequest/resolved" => {
                let rpc = p.get("requestId").cloned().unwrap_or(Value::Null);
                let found = {
                    let mut t = self.tracker.lock().unwrap();
                    let key = t.pending.iter().find(|(_, r)| r.rpc_id == rpc && text_of(&r.params, "threadId").as_deref() == Some(thread.as_str())).map(|(k, _)| k.clone());
                    key.inspect(|k| drop(t.pending.remove(k)))
                };
                if let Some(request_id) = found {
                    self.emit(AgentEvent::RequestCancelled { session_id: thread.clone(), request_id });
                    self.state(&thread, SessionState::Working);
                }
            }
            "thread/closed" => {
                self.tracker.lock().unwrap().loaded.remove(&thread);
            }
            _ => {} // reasoning and output deltas, MCP startup, rate limits, names...: not needed
        }
    }
}

/// `ThreadTokenUsage.last` (the latest response) as a usage event; the context is its input.
fn usage_event(thread: &str, usage: &Value) -> UsageEvent {
    let n = |k: &str| usage.pointer(&format!("/last/{k}")).and_then(Value::as_u64).unwrap_or(0);
    let input = n("inputTokens");
    UsageEvent {
        session_id: thread.to_owned(),
        kind: None,
        model: None,
        input_tokens: input.saturating_sub(n("cachedInputTokens")),
        output_tokens: n("outputTokens"),
        cache_read_tokens: n("cachedInputTokens"),
        cache_write_tokens: 0,
        cost_usd: None,
        duration_ms: None,
        context_tokens: Some(input + n("outputTokens")),
        context_window: usage.get("modelContextWindow").and_then(Value::as_u64),
        subagent: false,
        // Codex's events name no model per turn and report no cost: its models are not measured.
        models: Vec::new(),
        // Codex reports a turn's duration only: its time is not split into model and tools.
        ..Default::default()
    }
}

impl CodexAdapter {
    pub fn new(bin: Option<PathBuf>) -> Self {
        let inner = Arc::new_cyclic(|weak: &Weak<Inner>| {
            let weak = weak.clone();
            let handler: Handler = Arc::new(move |incoming| {
                if let Some(inner) = weak.upgrade() {
                    inner.on_incoming(incoming);
                }
            });
            Inner { client: CodexClient::new(bin, handler), events: broadcast::channel(1024).0, tracker: Mutex::default() }
        });
        CodexAdapter { inner, reopen: None }
    }

    /// Never fails: without a Codex CLI every call says it is not installed.
    pub fn discover() -> Self {
        Self::new(find_binary())
    }

    /// Asked for every thread loaded again (`send` to a thread the server does not have, `resume`).
    pub fn with_reopen_opts(mut self, reopen: ReopenOpts) -> Self {
        self.reopen = Some(reopen);
        self
    }

    pub fn installed(&self) -> bool {
        self.inner.client.installed()
    }

    /// The threads the app-server this app runs has loaded now; they end with it.
    pub fn loaded_threads(&self) -> Vec<String> {
        self.inner.tracker.lock().unwrap().loaded.iter().cloned().collect()
    }

    /// The models Codex offers this account (`model/list`), in the shape of Claude Code's list.
    pub async fn models(&self) -> Result<Vec<ModelInfo>> {
        let answer = self.inner.client.request("model/list", json!({})).await?;
        Ok(models_from(&answer))
    }

    async fn read(&self, id: &str, turns: bool) -> Result<Value> {
        let answer = self.inner.client.request("thread/read", json!({ "threadId": id, "includeTurns": turns })).await?;
        answer.get("thread").cloned().context("thread/read answered without a thread")
    }

    /// Loads a stored thread into the running server, with the MCP servers its launch record gives it.
    async fn load(&self, id: &str) -> Result<()> {
        if self.inner.tracker.lock().unwrap().loaded.contains(id) {
            return Ok(());
        }
        let cwd = self.read(id, false).await?.get("cwd").and_then(Value::as_str).map(PathBuf::from);
        let opts = match &self.reopen {
            Some(reopen) => reopen(id)?,
            None => StartOpts::default(),
        };
        let mut params = json!({ "threadId": id });
        if let Some(cwd) = cwd {
            let config = mcp_config(opts.mcp_servers.as_ref(), &cwd, &opts.connectors_off);
            if !config.is_empty() {
                params["config"] = Value::Object(config);
            }
        }
        self.inner.client.request("thread/resume", params).await?;
        self.inner.tracker.lock().unwrap().loaded.insert(id.to_owned());
        Ok(())
    }

    async fn turn(&self, id: &str, input: Vec<Value>, effort: Option<Effort>) -> Result<()> {
        let mut params = json!({ "threadId": id, "input": input });
        let (model, chosen_effort) = self.inner.tracker.lock().unwrap().next_turn.remove(id).unwrap_or_default();
        if let Some(model) = model {
            params["model"] = json!(model);
        }
        if let Some(effort) = effort.or(chosen_effort) {
            params["effort"] = json!(codex_effort(effort));
        }
        let answer = self.inner.client.request("turn/start", params).await?;
        if let Some(turn) = answer.pointer("/turn/id").and_then(Value::as_str) {
            self.inner.tracker.lock().unwrap().active_turns.insert(id.to_owned(), turn.to_owned());
        }
        Ok(())
    }

    /// A new turn, or added to the running one (`turn/steer`) when the thread is working. Images
    /// go with the text.
    pub async fn send_with(&self, id: &str, text: &str, attachments: &[Attachment]) -> Result<()> {
        self.load(id).await?;
        let input = user_input(text, attachments)?;
        let running = self.inner.tracker.lock().unwrap().active_turns.get(id).cloned();
        if let Some(turn) = running {
            let steer = self.inner.client.request("turn/steer", json!({ "threadId": id, "input": input.clone(), "expectedTurnId": turn })).await;
            if steer.is_ok() {
                return Ok(());
            }
            // The turn ended between the check and the call: start a new one.
        }
        self.turn(id, input, None).await
    }

    /// Switches a session's model and/or effort from its next turn on: `turn/start` takes both and
    /// keeps them for the turns after it. (A running turn keeps what it started with.)
    pub fn set_next_turn(&self, id: &str, model: Option<&str>, effort: Option<Effort>) {
        let mut t = self.inner.tracker.lock().unwrap();
        let next = t.next_turn.entry(id.to_owned()).or_default();
        if let Some(model) = model {
            next.0 = Some(model.to_owned());
        }
        if effort.is_some() {
            next.1 = effort;
        }
    }
}

pub(crate) fn models_from(answer: &Value) -> Vec<ModelInfo> {
    answer
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| !m.get("hidden").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|m| {
            let efforts: Vec<Effort> = m.get("supportedReasoningEfforts").and_then(Value::as_array).into_iter().flatten().filter_map(|e| e.get("reasoningEffort")?.as_str()?.parse().ok()).collect();
            Some(ModelInfo {
                value: text_of(m, "id")?,
                display_name: text_of(m, "displayName").unwrap_or_default(),
                description: text_of(m, "description").unwrap_or_default(),
                resolved_model: text_of(m, "model"),
                supports_effort: !efforts.is_empty(),
                effort_levels: efforts,
                source: ModelsSource::Live,
            })
        })
        .collect()
}

#[async_trait]
impl AgentAdapter for CodexAdapter {
    fn harness(&self) -> Harness {
        HARNESS
    }

    /// Read-only is its `read-only` sandbox, appended instructions its `developerInstructions`, and
    /// attachments images only (`user_input` refuses the rest). No tool lists, extra folders,
    /// per-session environment, thinking switch or subagents.
    fn capabilities(&self) -> Capabilities {
        Capabilities { read_only: true, permission_mode: true, tool_lists: false, additional_dirs: false, env: false, effort: true, thinking: false, attachments: true, append_system_prompt: true, subagents: false, background_tasks: false }
    }

    async fn list_sessions(&self, dir: Option<&Path>) -> Result<Vec<SessionSummary>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..LIST_MAX_PAGES {
            let mut params = json!({ "limit": LIST_PAGE, "sortKey": "updated_at", "sourceKinds": SOURCE_KINDS, "cursor": cursor });
            if let Some(dir) = dir {
                params["cwd"] = json!(dir.to_string_lossy());
            }
            let page = self.inner.client.request("thread/list", params).await?;
            out.extend(page.get("data").and_then(Value::as_array).into_iter().flatten().filter_map(session_summary));
            cursor = text_of(&page, "nextCursor");
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    async fn messages(&self, id: &SessionId) -> Result<Vec<Message>> {
        Ok(thread_messages(&self.read(id, true).await?))
    }

    fn subscribe(&self) -> BoxStream<'static, AgentEvent> {
        BroadcastStream::new(self.inner.events.subscribe()).filter_map(|event| async move { event.ok() }).boxed()
    }

    async fn start(&self, dir: &Path, prompt: &str, opts: StartOpts) -> Result<SessionId> {
        anyhow::ensure!(dir.is_dir(), "{} is not a directory", dir.display());
        // No context channel: what the session is told about its project leads the first prompt.
        let prompt = match &opts.context {
            Some(context) => format!("{context}\n\n{prompt}"),
            None => prompt.to_owned(),
        };
        let input = user_input(&prompt, &opts.attachments)?;
        let (approval, sandbox) = policy(opts.permission_mode, opts.read_only);
        let mut params = json!({ "cwd": dir.to_string_lossy(), "serviceName": "agent-cockpit" });
        let set = |params: &mut Value, key: &str, value: Option<Value>| {
            if let Some(value) = value {
                params[key] = value;
            }
        };
        set(&mut params, "model", opts.model.clone().map(Value::String));
        set(&mut params, "approvalPolicy", approval.map(|a| json!(a)));
        set(&mut params, "sandbox", sandbox.map(|s| json!(s)));
        set(&mut params, "developerInstructions", opts.append_system_prompt.clone().filter(|a| !a.trim().is_empty()).map(Value::String));
        let config = mcp_config(opts.mcp_servers.as_ref(), dir, &opts.connectors_off);
        if !config.is_empty() {
            params["config"] = Value::Object(config);
        }
        let answer = self.inner.client.request("thread/start", params).await?;
        let id = answer.pointer("/thread/id").and_then(Value::as_str).context("thread/start answered without a thread id")?.to_owned();
        self.inner.tracker.lock().unwrap().loaded.insert(id.clone());
        self.turn(&id, input, opts.effort).await?;
        Ok(id)
    }

    async fn send(&self, id: &SessionId, text: &str) -> Result<()> {
        self.send_with(id, text, &[]).await
    }

    async fn resume(&self, id: &SessionId) -> Result<()> {
        self.load(id).await
    }

    async fn fork(&self, id: &SessionId) -> Result<SessionId> {
        let answer = self.inner.client.request("thread/fork", json!({ "threadId": id })).await?;
        let forked = answer.pointer("/thread/id").and_then(Value::as_str).context("thread/fork answered without a thread id")?.to_owned();
        self.inner.tracker.lock().unwrap().loaded.insert(forked.clone());
        Ok(forked)
    }

    async fn interrupt(&self, id: &SessionId) -> Result<()> {
        let Some(turn) = self.inner.tracker.lock().unwrap().active_turns.get(id).cloned() else { return Ok(()) };
        self.inner.client.request("turn/interrupt", json!({ "threadId": id, "turnId": turn })).await.map(|_| ())
    }

    async fn reply(&self, req: &RequestId, reply: Reply) -> Result<()> {
        let request = self.inner.tracker.lock().unwrap().pending.get(req).cloned().with_context(|| format!("no pending Codex request {req} (answered already, or the app-server restarted)"))?;
        let result = reply_result(&request.method, &request.params, reply)?;
        self.inner.client.respond(&request.rpc_id, result)?;
        self.inner.tracker.lock().unwrap().pending.remove(req);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! Notification and request payloads follow the app-server schema of codex-cli 0.142.5
    //! (`codex app-server generate-ts`); `initialize`, `model/list`, `thread/start` and
    //! `thread/list` answers were captured live on 2026-12-08. No turn ran live (not logged in).
    use super::*;
    use std::time::Duration;

    const THREAD: &str = "01a255eb-9435-72d0-b848-8cd9b1d72a34";

    fn notify(adapter: &CodexAdapter, method: &str, params: Value) {
        adapter.inner.on_incoming(Incoming::Notification { method: method.into(), params });
    }

    async fn drain(events: &mut BoxStream<'static, AgentEvent>) -> Vec<AgentEvent> {
        let mut got = Vec::new();
        while let Ok(Some(event)) = tokio::time::timeout(Duration::from_millis(50), events.next()).await {
            got.push(event);
        }
        got
    }

    #[test]
    fn permission_modes_map_to_approval_and_sandbox() {
        assert_eq!(policy(None, false), (None, None), "nothing chosen: the user's Codex config decides");
        assert_eq!(policy(None, true), (None, Some("read-only")));
        assert_eq!(policy(Some(PermissionMode::Plan), false), (Some("on-request"), Some("read-only")));
        assert_eq!(policy(Some(PermissionMode::BypassPermissions), false), (Some("never"), Some("danger-full-access")));
        assert_eq!(policy(Some(PermissionMode::BypassPermissions), true), (Some("never"), Some("read-only")));
        assert_eq!((codex_effort(Effort::Max), codex_effort(Effort::Low)), ("xhigh", "low"));
    }

    #[test]
    fn mcp_servers_become_config_overrides_and_the_cockpit_one_finds_its_session_by_folder() {
        let servers = json!({
            "cockpit": { "command": "/bin/cockpit", "args": ["mcp"], "env": { "COCKPIT_HOME": "/h" } },
            "remote": { "type": "http", "url": "https://example.com/mcp" },
            "off": { "command": "y" },
        });
        let config = mcp_config(Some(&servers), Path::new("/work/app"), &["off".into()]);
        assert_eq!(config.keys().collect::<Vec<_>>(), ["mcp_servers.cockpit", "mcp_servers.remote"]);
        let env = &config["mcp_servers.cockpit"]["env"];
        assert_eq!((env["COCKPIT_HOME"].as_str(), env["COCKPIT_SESSION_ID"].as_str(), env["CLAUDE_PROJECT_DIR"].as_str()), (Some("/h"), Some(""), Some("/work/app")));
        assert_eq!(config["mcp_servers.remote"], json!({ "url": "https://example.com/mcp" }));
    }

    #[test]
    fn images_go_as_data_urls_and_pdfs_are_refused() {
        let png = Attachment { media_type: "image/png".into(), data: "AAA".into(), name: None };
        let input = user_input("look", &[png]).unwrap();
        assert_eq!(input, vec![json!({"type": "text", "text": "look", "text_elements": []}), json!({"type": "image", "url": "data:image/png;base64,AAA"})]);
        assert!(user_input("x", &[Attachment { media_type: "application/pdf".into(), data: String::new(), name: Some("a.pdf".into()) }]).is_err());
    }

    #[test]
    fn stored_threads_become_messages() {
        let thread = json!({"id": THREAD, "cwd": "/work/app", "name": null, "preview": "fix the bug\nplease", "createdAt": 1796737832, "updatedAt": 1796737900,
            "gitInfo": {"branch": "main"}, "turns": [{"id": "turn1", "status": "completed", "startedAt": 1796737832, "items": [
                {"type": "userMessage", "id": "u1", "clientId": null, "content": [{"type": "text", "text": "fix the bug", "text_elements": []}, {"type": "localImage", "path": "/a.png"}]},
                {"type": "reasoning", "id": "r1", "summary": ["Looking at the code"], "content": []},
                {"type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/work/app", "processId": null, "source": "agent", "status": "completed", "commandActions": [], "aggregatedOutput": "a.txt\n", "exitCode": 0, "durationMs": 5},
                {"type": "fileChange", "id": "f1", "status": "completed", "changes": [
                    {"path": "/work/app/a.txt", "kind": {"type": "update", "move_path": null}, "diff": "--- a\n+++ b\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n"},
                    {"path": "/work/app/new.txt", "kind": {"type": "add"}, "diff": "hello\n"}]},
                {"type": "mcpToolCall", "id": "m1", "server": "cockpit", "tool": "notify", "status": "failed", "arguments": {"message": "hi"}, "appContext": null, "pluginId": null, "result": null, "error": {"message": "boom"}, "durationMs": 1},
                {"type": "contextCompaction", "id": "x1"},
                {"type": "agentMessage", "id": "a1", "text": "Fixed.", "phase": null, "memoryCitation": null}]}]});
        let summary = session_summary(&thread).unwrap();
        assert_eq!((summary.title.as_deref(), summary.branch.as_deref(), summary.updated_at.as_str()), (Some("fix the bug"), Some("main"), "2026-12-08T13:51:40Z"));
        let messages = thread_messages(&thread);
        assert_eq!(messages.len(), 6, "the compaction marker is skipped");
        assert_eq!((messages[0].role, messages[0].text().as_str()), (Role::User, "fix the bug\n[image]"));
        assert_eq!(messages[1].blocks, vec![Block::Thinking { text: "Looking at the code".into() }]);
        assert!(matches!(&messages[2].blocks[0], Block::ToolCall { name, input_summary, .. } if name == "Bash" && input_summary == "ls"));
        assert!(matches!(&messages[2].blocks[1], Block::ToolResult { text, is_error: false, detail: Some(ToolDetail::Command { .. }), .. } if text == "a.txt\n"));
        let files = &messages[3].blocks;
        assert_eq!(files.len(), 4, "a call and a result per file: {files:?}");
        assert!(matches!(&files[1], Block::ToolCall { id, name, .. } if id == "f1#1" && name == "Write"));
        let Block::ToolResult { detail: Some(ToolDetail::FileChange { hunks, created: false, .. }), .. } = &files[2] else { panic!("{:?}", files[2]) };
        assert_eq!(hunks, &vec![DiffHunk { old_start: 1, old_lines: 2, new_start: 1, new_lines: 2, lines: vec![" a".into(), "-b".into(), "+c".into()] }]);
        assert!(matches!(&files[3], Block::ToolResult { detail: Some(ToolDetail::FileChange { created: true, content: Some(c), .. }), .. } if c == "hello\n"));
        assert!(matches!(&messages[4].blocks[..], [Block::ToolCall { name, .. }, Block::ToolResult { is_error: true, text, .. }] if name == "mcp__cockpit__notify" && text == "boom"));
        assert_eq!((messages[5].text().as_str(), messages[5].timestamp.as_deref()), ("Fixed.", Some("2026-12-08T13:50:32Z")));
    }

    #[tokio::test]
    async fn notifications_become_events() {
        let adapter = CodexAdapter::new(None);
        let mut events = adapter.subscribe();
        notify(&adapter, "turn/started", json!({"threadId": THREAD, "turn": {"id": "turn1", "items": [], "status": "inProgress"}}));
        notify(&adapter, "item/completed", json!({"threadId": THREAD, "turnId": "turn1", "completedAtMs": 1, "item": {"type": "userMessage", "id": "u1", "clientId": null, "content": [{"type": "text", "text": "hi", "text_elements": []}]}}));
        notify(&adapter, "item/started", json!({"threadId": THREAD, "turnId": "turn1", "startedAtMs": 1, "item": {"type": "agentMessage", "id": "a1", "text": "", "phase": null, "memoryCitation": null}}));
        notify(&adapter, "item/agentMessage/delta", json!({"threadId": THREAD, "turnId": "turn1", "itemId": "a1", "delta": "o"}));
        notify(&adapter, "item/completed", json!({"threadId": THREAD, "turnId": "turn1", "completedAtMs": 2, "item": {"type": "agentMessage", "id": "a1", "text": "ok", "phase": null, "memoryCitation": null}}));
        notify(&adapter, "item/started", json!({"threadId": THREAD, "turnId": "turn1", "startedAtMs": 3, "item": {"type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/w", "status": "inProgress", "aggregatedOutput": null, "exitCode": null}}));
        notify(&adapter, "item/completed", json!({"threadId": THREAD, "turnId": "turn1", "completedAtMs": 4, "item": {"type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/w", "status": "failed", "aggregatedOutput": "no such file", "exitCode": 1}}));
        notify(&adapter, "turn/plan/updated", json!({"threadId": THREAD, "turnId": "turn1", "explanation": null, "plan": [{"step": "read", "status": "completed"}, {"step": "fix", "status": "inProgress"}]}));
        notify(&adapter, "thread/tokenUsage/updated", json!({"threadId": THREAD, "turnId": "turn1", "tokenUsage": {"total": {}, "last": {"totalTokens": 130, "inputTokens": 100, "cachedInputTokens": 60, "outputTokens": 30, "reasoningOutputTokens": 10}, "modelContextWindow": 272000}}));
        assert_eq!(adapter.inner.tracker.lock().unwrap().active_turns.get(THREAD).map(String::as_str), Some("turn1"));
        notify(&adapter, "turn/completed", json!({"threadId": THREAD, "turn": {"id": "turn1", "items": [], "status": "completed", "error": null, "durationMs": 900}}));
        notify(&adapter, "some/future/event", json!({"threadId": THREAD}));
        let got = drain(&mut events).await;

        assert_eq!(got[0], AgentEvent::StateChanged { session_id: THREAD.into(), harness: HARNESS, state: SessionState::Working });
        let messages: Vec<&Message> = got.iter().filter_map(|e| if let AgentEvent::Message { message, .. } = e { Some(message) } else { None }).collect();
        assert_eq!((messages[0].role, messages[0].text().as_str()), (Role::User, "hi"));
        assert_eq!((messages[1].id.as_deref(), messages[1].text().as_str()), (Some("a1"), "ok"));
        assert!(matches!(&messages[2].blocks[0], Block::ToolCall { id, name, .. } if id == "c1" && name == "Bash"));
        assert_eq!(messages[3].id.as_deref(), Some("c1:result"));
        assert!(matches!(&messages[3].blocks[0], Block::ToolResult { tool_call_id, is_error: true, .. } if tool_call_id == "c1"));
        assert!(matches!(&messages[4].blocks[1], Block::ToolResult { detail: Some(ToolDetail::Todos { todos }), .. } if todos.len() == 2 && todos[1].status == TodoStatus::InProgress));
        let live: Vec<&LiveEvent> = got.iter().filter_map(|e| if let AgentEvent::Live { event, .. } = e { Some(event) } else { None }).collect();
        assert!(matches!(live[..], [LiveEvent::BlockStart { .. }, LiveEvent::Delta { ref text, .. }, LiveEvent::BlockFinal { uuid: Some(ref u), .. }] if text == "o" && u == "a1"));
        let usage: Vec<&UsageEvent> = got.iter().filter_map(|e| if let AgentEvent::Usage(u) = e { Some(u) } else { None }).collect();
        assert_eq!((usage[0].kind, usage[0].input_tokens, usage[0].cache_read_tokens, usage[0].output_tokens), (Some(UsageKind::Message), 40, 60, 30));
        assert_eq!((usage[1].kind, usage[1].duration_ms, usage[1].context_tokens, usage[1].context_window), (Some(UsageKind::Turn), Some(900), Some(130), Some(272000)));
        assert!(got.contains(&AgentEvent::Finished { session_id: THREAD.into(), harness: HARNESS, ok: true, result: Some("ok".into()), error: None, failure: None, decode_errors: Vec::new() }));
        assert_eq!(got.last(), Some(&AgentEvent::StateChanged { session_id: THREAD.into(), harness: HARNESS, state: SessionState::Idle }));
        assert!(adapter.inner.tracker.lock().unwrap().active_turns.is_empty());

        notify(&adapter, "turn/completed", json!({"threadId": THREAD, "turn": {"id": "turn2", "items": [], "status": "failed", "error": {"message": "usage limit reached", "codexErrorInfo": null, "additionalDetails": null}}}));
        assert!(drain(&mut events).await.contains(&AgentEvent::Finished { session_id: THREAD.into(), harness: HARNESS, ok: false, result: None, error: Some("usage limit reached".into()), failure: None, decode_errors: Vec::new() }));
    }

    #[tokio::test]
    async fn approvals_and_questions_round_trip_and_an_exit_cancels_them() {
        let adapter = CodexAdapter::new(None);
        let mut events = adapter.subscribe();
        let request = |id: Value, method: &str, params: Value| adapter.inner.on_incoming(Incoming::Request { id, method: method.into(), params });
        request(json!(0), "item/commandExecution/requestApproval", json!({"threadId": THREAD, "turnId": "turn1", "itemId": "c1", "startedAtMs": 1, "environmentId": null, "reason": "needs network", "command": "npm install", "cwd": "/w"}));
        request(json!("q-1"), "item/tool/requestUserInput", json!({"threadId": THREAD, "turnId": "turn1", "itemId": "t1", "autoResolutionMs": null, "questions": [
            {"id": "db", "header": "Database", "question": "Which one?", "isOther": false, "isSecret": false, "options": [{"label": "SQLite", "description": "file"}]}]}));
        request(json!(5), "item/tool/call", json!({"threadId": THREAD}));
        let got = drain(&mut events).await;

        let AgentEvent::PermissionRequested(p) = got.iter().find(|e| matches!(e, AgentEvent::PermissionRequested(_))).unwrap() else { panic!() };
        assert_eq!(p.request_id, format!("cmd:{THREAD}:0"));
        assert_eq!((p.tool_name.as_str(), p.title.as_deref(), p.description.as_deref(), p.tool_use_id.as_deref()), ("Bash", Some("Run npm install?"), Some("needs network"), Some("c1")));
        let AgentEvent::QuestionAsked(q) = got.iter().find(|e| matches!(e, AgentEvent::QuestionAsked(_))).unwrap() else { panic!() };
        assert_eq!((q.request_id.as_str(), q.questions[0].key.as_str(), q.questions[0].allow_custom, q.questions[0].header.as_deref()), (format!("input:{THREAD}:q-1").as_str(), "db", false, Some("Database")));
        assert!(got.contains(&AgentEvent::StateChanged { session_id: THREAD.into(), harness: HARNESS, state: SessionState::Waiting }));
        assert_eq!(adapter.inner.tracker.lock().unwrap().pending.len(), 2, "the unhandled dynamic tool call is refused, not shown");

        // No server is running here, so answering fails, and the request stays pending.
        let allow = Reply::Allow { always: false, updated_input: None, session: false, mode: None, suggestions: None };
        assert!(adapter.reply(&p.request_id, allow).await.is_err());
        assert!(adapter.reply(&"cmd:x:99".to_string(), Reply::Cancel).await.unwrap_err().to_string().contains("no pending Codex request"));

        // Answered elsewhere: the server says so and the card goes away.
        notify(&adapter, "serverRequest/resolved", json!({"threadId": THREAD, "requestId": 0}));
        assert!(drain(&mut events).await.contains(&AgentEvent::RequestCancelled { session_id: THREAD.into(), request_id: p.request_id.clone() }));

        adapter.inner.tracker.lock().unwrap().active_turns.insert(THREAD.into(), "turn1".into());
        adapter.inner.on_incoming(Incoming::Exited);
        let got = drain(&mut events).await;
        assert!(got.contains(&AgentEvent::RequestCancelled { session_id: THREAD.into(), request_id: q.request_id.clone() }));
        assert!(got.iter().any(|e| matches!(e, AgentEvent::Finished { ok: false, error: Some(e), .. } if e.contains("exited"))));
    }

    #[test]
    fn replies_become_codex_decisions() {
        let allow = |always| Reply::Allow { always, updated_input: None, session: false, mode: None, suggestions: None };
        let cmd = "item/commandExecution/requestApproval";
        assert_eq!(reply_result(cmd, &json!({}), allow(false)).unwrap(), json!({"decision": "accept"}));
        assert_eq!(reply_result(cmd, &json!({}), allow(true)).unwrap(), json!({"decision": "acceptForSession"}));
        assert_eq!(reply_result("item/fileChange/requestApproval", &json!({}), Reply::Deny { message: None, interrupt: true }).unwrap(), json!({"decision": "cancel"}));
        let answers = json!({"db": "SQLite", "many": ["a", "b"]}).as_object().unwrap().clone();
        assert_eq!(reply_result("item/tool/requestUserInput", &json!({}), Reply::Answers { answers }).unwrap(), json!({"answers": {"db": {"answers": ["SQLite"]}, "many": {"answers": ["a", "b"]}}}));
        let asked = json!({"permissions": {"network": {"enabled": true}, "fileSystem": null}});
        assert_eq!(reply_result("item/permissions/requestApproval", &asked, allow(true)).unwrap(), json!({"permissions": {"network": {"enabled": true}}, "scope": "session"}));
        assert!(reply_result(cmd, &json!({}), Reply::Answers { answers: Map::new() }).is_err());
        assert_eq!(request_id(cmd, "t", &json!(3)), "cmd:t:3");
        assert_eq!(request_id("mcpServer/elicitation/request", "t", &json!("x")), "mcp:t:x");
    }

    #[test]
    fn model_list_becomes_model_infos() {
        // Trimmed from the live answer (codex-cli 0.142.5, 2026-12-08).
        let answer = json!({"data": [
            {"id": "gpt-5.5", "model": "gpt-5.5", "displayName": "GPT-5.5", "description": "Frontier model", "hidden": false, "isDefault": true,
             "supportedReasoningEfforts": [{"reasoningEffort": "low", "description": ""}, {"reasoningEffort": "xhigh", "description": ""}, {"reasoningEffort": "minimal", "description": ""}], "defaultReasoningEffort": "medium"},
            {"id": "old", "model": "old", "displayName": "Old", "description": "", "hidden": true, "supportedReasoningEfforts": []}], "nextCursor": null});
        let models = models_from(&answer);
        assert_eq!(models.len(), 1, "hidden models are left out");
        assert_eq!((models[0].value.as_str(), models[0].display_name.as_str(), models[0].effort_levels.as_slice()), ("gpt-5.5", "GPT-5.5", [Effort::Low, Effort::Xhigh].as_slice()));
    }

    #[tokio::test]
    async fn without_codex_every_call_says_it_is_not_installed() {
        let adapter = CodexAdapter::new(None);
        assert!(!adapter.installed());
        let dir = tempfile::tempdir().unwrap();
        let error = adapter.start(dir.path(), "hi", StartOpts::default()).await.unwrap_err();
        assert!(format!("{error:#}").contains("not installed"), "{error:#}");
        assert!(adapter.list_sessions(None).await.is_err());
        assert!(adapter.interrupt(&THREAD.to_string()).await.is_ok(), "nothing running: nothing to interrupt");
    }
}
