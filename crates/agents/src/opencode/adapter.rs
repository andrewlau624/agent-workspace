//! OpenCode adapter: one shared background server, HTTP to drive it, one SSE stream to follow it.
//! The stream has no replay, so every `server.connected` (first connect and each reconnect)
//! triggers a resync of pending permissions, forms and running sessions.
use super::client::{OpenCodeClient, OpenCodeConfig, ServerEvent};
use crate::adapter::{AgentAdapter, Capabilities};
use crate::routing::types::ModelTurn;
use crate::types::{
    AgentEvent, Block, Message, PermissionRequest, Question, QuestionOption, QuestionRequest, Reply, RequestId, Role, SessionId, SessionSummary, StartOpts, UsageEvent, UsageKind,
};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use cockpit_core::types::{Harness, SessionState};
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

const HARNESS: Harness = Harness::Opencode;
/// Resync looks for pending requests in the directories of sessions touched this recently.
const RESYNC_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
const RESYNC_MAX_DIRS: usize = 20;

pub struct OpenCodeAdapter {
    inner: Arc<Inner>,
}

struct Inner {
    client: OpenCodeClient,
    events: broadcast::Sender<AgentEvent>,
    pump_started: AtomicBool,
    tracker: Mutex<Tracker>,
}

/// What the event stream has told us so far and later events refer back to.
#[derive(Default)]
struct Tracker {
    /// tool call id → tool name (`session.tool.called` does not repeat the name).
    tool_names: HashMap<String, String>,
    /// session → last assistant text, reported as the turn's result.
    last_text: HashMap<SessionId, String>,
    /// Permission/form requests announced and not yet resolved.
    pending: HashSet<RequestId>,
    /// assistant message id → the step's model (`providerID/modelID`) and when it was dispatched (ms).
    steps: HashMap<String, (String, Option<i64>)>,
    /// session → each model's share of the running turn, reported when the turn ends.
    turn_models: HashMap<SessionId, Vec<ModelTurn>>,
}

/// Adds one finished step (`session.step.ended`/`failed`: `tokens` is `TokenUsage.Info`, `cost` US$)
/// to its model's share of the turn. Reasoning tokens are written output too.
fn add_step(turn: &mut Vec<ModelTurn>, model: &str, data: &Value, generation_ms: Option<u64>) {
    let n = |p: &str| data.pointer(p).and_then(Value::as_f64).map(|v| v.max(0.0) as u64).unwrap_or(0);
    let output = n("/tokens/output") + n("/tokens/reasoning");
    let at = match turn.iter().position(|t| t.model == model) {
        Some(at) => at,
        None => {
            turn.push(ModelTurn { model: model.to_owned(), ..Default::default() });
            turn.len() - 1
        }
    };
    let t = &mut turn[at];
    t.input_tokens += n("/tokens/input");
    t.output_tokens += output;
    t.cache_read_tokens += n("/tokens/cache/read");
    t.cache_write_tokens += n("/tokens/cache/write");
    if let Some(cost) = data.get("cost").and_then(Value::as_f64) {
        t.cost_usd = Some(t.cost_usd.unwrap_or(0.0) + cost);
    }
    if let Some(ms) = generation_ms {
        t.timed_output_tokens += output;
        t.generation_ms = Some(t.generation_ms.unwrap_or(0) + ms);
    }
}

impl OpenCodeAdapter {
    pub fn new(config: OpenCodeConfig) -> Result<Self> {
        Ok(OpenCodeAdapter {
            inner: Arc::new(Inner {
                client: OpenCodeClient::new(config)?,
                events: broadcast::channel(1024).0,
                pump_started: AtomicBool::new(false),
                tracker: Mutex::default(),
            }),
        })
    }

    pub fn discover() -> Result<Self> {
        Self::new(OpenCodeConfig::discover())
    }

    pub fn client(&self) -> &OpenCodeClient {
        &self.inner.client
    }
}

fn permission_request_id(session_id: &str, id: &str) -> RequestId {
    format!("perm:{session_id}:{id}")
}

fn form_request_id(session_id: &str, id: &str) -> RequestId {
    format!("form:{session_id}:{id}")
}

fn ms_to_rfc3339(ms: Option<i64>) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(ms?).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn text_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

pub(crate) fn session_summary(s: &Value) -> Option<SessionSummary> {
    Some(SessionSummary {
        id: text_of(s, "id")?,
        harness: HARNESS,
        title: text_of(s, "title"),
        cwd: s.pointer("/location/directory").and_then(Value::as_str).map(str::to_owned),
        branch: None,
        updated_at: ms_to_rfc3339(s.pointer("/time/updated").and_then(Value::as_i64)).unwrap_or_default(),
        created_at: ms_to_rfc3339(s.pointer("/time/created").and_then(Value::as_i64)),
        transcript_path: None,
    })
}

/// Tool output content (an array of parts whose exact shape varies by tool) → display text.
fn content_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .map(|p| text_of(p, "text").unwrap_or_else(|| p.as_str().map(str::to_owned).unwrap_or_else(|| p.to_string())))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn tool_blocks(id: &str, name: &str, state: &Value) -> Vec<Block> {
    let input = state.get("input").cloned().unwrap_or(Value::Null);
    let mut blocks = vec![Block::ToolCall { id: id.to_owned(), name: name.to_owned(), input_summary: crate::claude::transcript::summarize_input(name, &input), input }];
    match state.get("status").and_then(Value::as_str) {
        Some("completed") => blocks.push(Block::ToolResult { tool_call_id: id.to_owned(), text: content_text(state.get("content").unwrap_or(&Value::Null)), is_error: false, detail: None }),
        Some("error") => {
            let error = state.get("error").map(|e| text_of(e, "message").unwrap_or_else(|| content_text(e))).unwrap_or_default();
            blocks.push(Block::ToolResult { tool_call_id: id.to_owned(), text: error, is_error: true, detail: None });
        }
        _ => {}
    }
    blocks
}

/// One `/api/session/:id/message` entry → a message. Unknown message types are skipped.
pub(crate) fn normalize_message(session_id: &str, m: &Value) -> Option<Message> {
    let (role, blocks) = match m.get("type")?.as_str()? {
        "user" => (Role::User, vec![Block::Text { text: text_of(m, "text")? }]),
        "assistant" => {
            let blocks: Vec<Block> = m
                .get("content")?
                .as_array()?
                .iter()
                .flat_map(|part| match part.get("type").and_then(Value::as_str) {
                    Some("text") => text_of(part, "text").filter(|t| !t.is_empty()).map(|text| Block::Text { text }).into_iter().collect(),
                    Some("reasoning") => text_of(part, "text").filter(|t| !t.is_empty()).map(|text| Block::Thinking { text }).into_iter().collect(),
                    Some("tool") => tool_blocks(part.get("id").and_then(Value::as_str).unwrap_or_default(), part.get("name").and_then(Value::as_str).unwrap_or("tool"), part.get("state").unwrap_or(&Value::Null)),
                    _ => Vec::new(),
                })
                .collect();
            (Role::Assistant, blocks)
        }
        _ => return None, // shell, synthetic, compaction, ...
    };
    if blocks.is_empty() {
        return None;
    }
    Some(Message { id: text_of(m, "id"), session_id: session_id.to_owned(), role, blocks, timestamp: ms_to_rfc3339(m.pointer("/time/created").and_then(Value::as_i64)) })
}

pub(crate) fn permission_from(p: &Value) -> Option<PermissionRequest> {
    let (id, session_id) = (text_of(p, "id")?, text_of(p, "sessionID")?);
    let resources: Vec<String> = p.get("resources").and_then(Value::as_array).map(|r| r.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    Some(PermissionRequest {
        title: text_of(p, "message"),
        description: (!resources.is_empty()).then(|| resources.join(", ")),
        can_always_allow: true,
        ..PermissionRequest::tool(
            permission_request_id(&session_id, &id),
            session_id,
            HARNESS,
            text_of(p, "action").unwrap_or_else(|| "permission".into()),
            json!({ "resources": resources, "metadata": p.get("metadata").cloned().unwrap_or(Value::Null) }),
        )
    })
}

/// An OpenCode form (JSON-schema-like fields) → the question superset. `raw` keeps the form as sent.
pub(crate) fn form_from(form: &Value) -> Option<QuestionRequest> {
    let (id, session_id) = (text_of(form, "id")?, text_of(form, "sessionID")?);
    let questions = form
        .get("fields")
        .and_then(Value::as_array)
        .map(|fields| {
            fields
                .iter()
                .filter_map(|f| {
                    let key = text_of(f, "key")?;
                    let value_type = text_of(f, "type").unwrap_or_else(|| "string".into());
                    let options: Vec<QuestionOption> = f
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|opts| {
                            opts.iter()
                                .filter_map(|o| Some(QuestionOption { label: text_of(o, "label")?, description: text_of(o, "description"), value: o.get("value").cloned() }))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(Question {
                        question: text_of(f, "title").unwrap_or_else(|| key.clone()),
                        header: text_of(f, "description"),
                        multi_select: value_type == "multiselect",
                        allow_custom: options.is_empty() || f.get("custom").and_then(Value::as_bool).unwrap_or(false),
                        required: f.get("required").and_then(Value::as_bool).unwrap_or(false),
                        key,
                        options,
                        value_type,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(QuestionRequest { request_id: form_request_id(&session_id, &id), session_id, harness: HARNESS, title: text_of(form, "title"), questions, raw: form.clone() })
}

impl Inner {
    fn emit(&self, event: AgentEvent) {
        let _ = self.events.send(event);
    }

    fn state(&self, session_id: &str, state: SessionState) {
        self.emit(AgentEvent::StateChanged { session_id: session_id.to_owned(), harness: HARNESS, state });
    }

    fn announce_permission(&self, p: &Value) {
        let Some(request) = permission_from(p) else { return };
        if self.tracker.lock().unwrap().pending.insert(request.request_id.clone()) {
            self.state(&request.session_id, SessionState::Waiting);
            self.emit(AgentEvent::PermissionRequested(request));
        }
    }

    fn announce_form(&self, form: &Value) {
        let Some(request) = form_from(form) else { return };
        if self.tracker.lock().unwrap().pending.insert(request.request_id.clone()) {
            self.state(&request.session_id, SessionState::Waiting);
            self.emit(AgentEvent::QuestionAsked(request));
        }
    }

    fn resolved(&self, session_id: &str, request_id: RequestId) {
        if self.tracker.lock().unwrap().pending.remove(&request_id) {
            self.emit(AgentEvent::RequestCancelled { session_id: session_id.to_owned(), request_id });
        }
    }

    /// Catches up after (re)connecting: the stream does not replay what was missed.
    async fn resync(&self) -> Result<()> {
        let now = chrono::Utc::now().timestamp_millis();
        let mut dirs: Vec<String> = Vec::new();
        for session in self.client.sessions(100).await? {
            let recent = session.pointer("/time/updated").and_then(Value::as_i64).is_some_and(|t| now - t < RESYNC_WINDOW_MS);
            if let Some(dir) = session.pointer("/location/directory").and_then(Value::as_str).filter(|_| recent) {
                if !dirs.iter().any(|d| d == dir) && dirs.len() < RESYNC_MAX_DIRS {
                    dirs.push(dir.to_owned());
                }
            }
        }
        let mut still_pending: HashSet<RequestId> = HashSet::new();
        for dir in &dirs {
            for p in self.client.permission_requests(dir).await? {
                if let Some(request) = permission_from(&p) {
                    still_pending.insert(request.request_id);
                }
                self.announce_permission(&p);
            }
            for form in self.client.form_requests(dir).await? {
                if let Some(request) = form_from(&form) {
                    still_pending.insert(request.request_id);
                }
                self.announce_form(&form);
            }
        }
        // Requests answered while we were disconnected.
        let gone: Vec<RequestId> = self.tracker.lock().unwrap().pending.iter().filter(|r| !still_pending.contains(*r)).cloned().collect();
        for request_id in gone {
            let session_id = request_id.split(':').nth(1).unwrap_or_default().to_owned();
            self.resolved(&session_id, request_id);
        }
        for session_id in self.client.active_session_ids().await? {
            if !still_pending.iter().any(|r| r.split(':').nth(1) == Some(session_id.as_str())) {
                self.state(&session_id, SessionState::Working);
            }
        }
        Ok(())
    }

    async fn on_event(&self, event: ServerEvent) {
        let data = &event.data;
        let session_id = text_of(data, "sessionID").unwrap_or_default();
        let assistant_message = |blocks: Vec<Block>, suffix: &str| AgentEvent::Message {
            session_id: session_id.clone(),
            message: Message {
                id: text_of(data, "assistantMessageID").map(|id| format!("{id}{suffix}")),
                session_id: session_id.clone(),
                role: Role::Assistant,
                blocks,
                timestamp: Some(cockpit_core::now()),
            },
        };
        match event.kind.as_str() {
            "server.connected" => {
                if let Err(e) = self.resync().await {
                    eprintln!("cockpit: opencode resync failed: {e:#}");
                }
            }
            "session.execution.started" => self.state(&session_id, SessionState::Working),
            "session.step.started" => {
                let model = data.get("model").and_then(|m| Some(format!("{}/{}", m.get("providerID")?.as_str()?, m.get("id")?.as_str()?)));
                if let (Some(message), Some(model)) = (text_of(data, "assistantMessageID"), model) {
                    self.tracker.lock().unwrap().steps.insert(message, (model, data.get("started").and_then(Value::as_i64)));
                }
            }
            "session.step.ended" | "session.step.failed" => {
                let mut t = self.tracker.lock().unwrap();
                let Some((model, started)) = text_of(data, "assistantMessageID").and_then(|m| t.steps.remove(&m)) else { return };
                // From dispatch to the step's end: how long the provider took to write it.
                let generation_ms = started.and_then(|s| u64::try_from(chrono::Utc::now().timestamp_millis() - s).ok());
                add_step(t.turn_models.entry(session_id.clone()).or_default(), &model, data, generation_ms);
            }
            "session.execution.succeeded" | "session.execution.failed" | "session.execution.interrupted" => {
                let models = self.tracker.lock().unwrap().turn_models.remove(&session_id).unwrap_or_default();
                if !models.is_empty() {
                    self.emit(AgentEvent::Usage(UsageEvent { session_id: session_id.clone(), kind: Some(UsageKind::Turn), models, ..Default::default() }));
                }
                let ok = event.kind.ends_with("succeeded");
                let result = self.tracker.lock().unwrap().last_text.remove(&session_id);
                let error = (!ok).then(|| data.pointer("/error/message").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| event.kind.rsplit('.').next().unwrap_or("failed").to_owned()));
                self.emit(AgentEvent::Finished { session_id: session_id.clone(), harness: HARNESS, ok, result: if ok { result } else { None }, error, failure: None, decode_errors: Vec::new() });
                self.state(&session_id, SessionState::Idle);
            }
            "session.inbox.enqueued" => {
                if data.pointer("/item/type").and_then(Value::as_str) == Some("user") {
                    if let Some(text) = data.pointer("/item/payload/text").and_then(Value::as_str) {
                        self.emit(AgentEvent::Message {
                            session_id: session_id.clone(),
                            message: Message { id: text_of(data, "inboxID"), session_id, role: Role::User, blocks: vec![Block::Text { text: text.to_owned() }], timestamp: Some(cockpit_core::now()) },
                        });
                    }
                }
            }
            "session.text.ended" => {
                let Some(text) = text_of(data, "text").filter(|t| !t.is_empty()) else { return };
                self.tracker.lock().unwrap().last_text.insert(session_id.clone(), text.clone());
                self.emit(assistant_message(vec![Block::Text { text }], &format!(":{}", data.get("ordinal").and_then(Value::as_i64).unwrap_or(0))));
            }
            "session.reasoning.ended" => {
                let Some(text) = text_of(data, "text").filter(|t| !t.is_empty()) else { return };
                self.emit(assistant_message(vec![Block::Thinking { text }], &format!(":r{}", data.get("ordinal").and_then(Value::as_i64).unwrap_or(0))));
            }
            "session.tool.input.started" => {
                if let (Some(id), Some(name)) = (text_of(data, "id"), text_of(data, "name")) {
                    self.tracker.lock().unwrap().tool_names.insert(id, name);
                }
            }
            "session.tool.called" => {
                let id = text_of(data, "id").unwrap_or_default();
                let name = self.tracker.lock().unwrap().tool_names.get(&id).cloned().unwrap_or_else(|| "tool".into());
                self.emit(assistant_message(tool_blocks(&id, &name, &json!({ "input": data.get("input") })), &format!(":{id}")));
            }
            "session.tool.success" | "session.tool.failed" => {
                let id = text_of(data, "id").unwrap_or_default();
                self.tracker.lock().unwrap().tool_names.remove(&id);
                let failed = event.kind.ends_with("failed");
                let text = if failed {
                    data.pointer("/error/message").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| content_text(data.get("error").unwrap_or(&Value::Null)))
                } else {
                    content_text(data.get("content").unwrap_or(&Value::Null))
                };
                self.emit(assistant_message(vec![Block::ToolResult { tool_call_id: id.clone(), text, is_error: failed, detail: None }], &format!(":{id}:result")));
            }
            "permission.asked" => self.announce_permission(data),
            "permission.replied" => {
                if let Some(id) = text_of(data, "requestID") {
                    self.resolved(&session_id, permission_request_id(&session_id, &id));
                }
            }
            "form.created" => self.announce_form(data.get("form").unwrap_or(&Value::Null)),
            "form.replied" | "form.cancelled" => {
                if let Some(id) = text_of(data, "id") {
                    self.resolved(&session_id, form_request_id(&session_id, &id));
                }
            }
            _ => {} // deltas, usage, renames, instructions...: not needed
        }
    }
}

/// Keeps one SSE connection open, reconnecting with backoff, until the adapter is dropped.
async fn pump(weak: Weak<Inner>) {
    let mut backoff = Duration::from_millis(250);
    loop {
        let Some(client) = weak.upgrade().map(|inner| inner.client.clone()) else { return };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let reader = tokio::spawn(async move {
            client
                .read_events(move |event| {
                    let _ = tx.send(event);
                })
                .await
        });
        let mut alive = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                event = rx.recv() => {
                    let Some(event) = event else { break };
                    let Some(inner) = weak.upgrade() else { reader.abort(); return };
                    backoff = Duration::from_millis(250);
                    inner.on_event(event).await;
                }
                _ = alive.tick() => {
                    if weak.strong_count() == 0 { reader.abort(); return }
                }
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}

#[async_trait]
impl AgentAdapter for OpenCodeAdapter {
    fn harness(&self) -> Harness {
        HARNESS
    }

    /// One shared server runs every OpenCode session: no per-session process (sandbox,
    /// environment, folders), no permission modes, tool lists, effort or thinking switches, and no
    /// attachments or system-prompt option on its prompt call.
    fn capabilities(&self) -> Capabilities {
        Capabilities { read_only: false, permission_mode: false, tool_lists: false, additional_dirs: false, env: false, effort: false, thinking: false, attachments: false, append_system_prompt: false, subagents: false, background_tasks: false }
    }

    async fn list_sessions(&self, dir: Option<&Path>) -> Result<Vec<SessionSummary>> {
        let dir = dir.map(|d| d.to_string_lossy().into_owned());
        let sessions = self.inner.client.sessions(500).await?;
        Ok(sessions.iter().filter_map(session_summary).filter(|s| dir.is_none() || s.cwd == dir).collect())
    }

    async fn messages(&self, id: &SessionId) -> Result<Vec<Message>> {
        Ok(self.inner.client.messages(id).await?.iter().filter_map(|m| normalize_message(id, m)).collect())
    }

    fn subscribe(&self) -> BoxStream<'static, AgentEvent> {
        let stream = BroadcastStream::new(self.inner.events.subscribe()).filter_map(|event| async move { event.ok() }).boxed();
        if !self.inner.pump_started.swap(true, Ordering::SeqCst) {
            tokio::spawn(pump(Arc::downgrade(&self.inner)));
        }
        stream
    }

    async fn start(&self, dir: &Path, prompt: &str, opts: StartOpts) -> Result<SessionId> {
        anyhow::ensure!(dir.is_dir(), "{} is not a directory", dir.display());
        let id = self.inner.client.create_session(dir).await?;
        // Before the first prompt, so the first turn already has the tools. Replaced even when
        // connected: who else works in the folder may have changed. A server that cannot be added
        // leaves the session without it rather than failing a session that already exists.
        if let Err(e) = self.add_mcp_servers(dir, mcp_configs(opts.mcp_servers.as_ref(), &id, &opts.connectors_off), true).await {
            eprintln!("cockpit: opencode MCP servers not added: {e:#}");
        }
        if let Some(model) = &opts.model {
            self.inner.client.set_model(&id, model).await?;
        }
        let prompt = match &opts.context {
            Some(context) => format!("{context}\n\n{prompt}"),
            None => prompt.to_owned(),
        };
        self.inner.client.prompt(&id, &prompt).await?;
        Ok(id)
    }

    async fn send(&self, id: &SessionId, text: &str) -> Result<()> {
        self.inner.client.prompt(id, text).await
    }

    /// Sessions live on the server, so there is nothing to reopen; this only checks the session exists.
    async fn resume(&self, id: &SessionId) -> Result<()> {
        self.inner.client.messages(id).await.map(|_| ())
    }

    async fn fork(&self, id: &SessionId) -> Result<SessionId> {
        self.inner.client.fork(id).await
    }

    async fn interrupt(&self, id: &SessionId) -> Result<()> {
        self.inner.client.interrupt(id).await.map(|_| ())
    }

    async fn reply(&self, req: &RequestId, reply: Reply) -> Result<()> {
        let mut parts = req.splitn(3, ':');
        let (Some(kind), Some(session_id), Some(id)) = (parts.next(), parts.next(), parts.next()) else { bail!("not an OpenCode request id: {req}") };
        let client = &self.inner.client;
        match (kind, reply) {
            // OpenCode's "always" lasts for the session, which is also what `session` asks for.
            ("perm", Reply::Allow { always, session, .. }) => client.permission_reply(session_id, id, if always || session { "always" } else { "once" }, None).await?,
            ("perm", Reply::Deny { message, .. }) => client.permission_reply(session_id, id, "reject", message.as_deref()).await?,
            ("perm", Reply::Cancel) => client.permission_reply(session_id, id, "reject", None).await?,
            ("form", Reply::Answers { answers }) => client.form_reply(session_id, id, &Value::Object(answers)).await?,
            ("form", Reply::Cancel | Reply::Deny { .. }) => client.form_cancel(session_id, id).await?,
            (kind, reply) => bail!("reply {reply:?} does not fit an OpenCode {kind} request"),
        }
        self.inner.tracker.lock().unwrap().pending.remove(req);
        Ok(())
    }

    async fn attach_mcp(&self, id: &SessionId, dir: &Path, servers: &Value, replace: bool) -> Result<()> {
        self.add_mcp_servers(dir, mcp_configs(Some(servers), id, &[]), replace).await
    }
}

impl OpenCodeAdapter {
    /// Starts the background server if needed (`opencode service start`) and returns its version.
    pub async fn ensure_server(&self) -> Result<String> {
        self.inner.client.ensure_server().await.context("OpenCode server")
    }

    /// Adds the servers to `dir`'s instance. Without `replace`, one that is already connected is
    /// skipped, so a session sending again does not restart the process another session's call
    /// may be running in.
    async fn add_mcp_servers(&self, dir: &Path, configs: Vec<(String, Value)>, replace: bool) -> Result<()> {
        if configs.is_empty() {
            return Ok(());
        }
        let connected = if replace { Vec::new() } else { self.inner.client.connected_mcp(dir).await? };
        for (name, config) in configs.iter().filter(|(name, _)| !connected.contains(name)) {
            self.inner.client.add_mcp(dir, name, config).await.with_context(|| format!("MCP server {name}"))?;
        }
        Ok(())
    }
}

/// `opts.mcp_servers` (the Claude `mcpServers` shape: name → `{command, args, env}`) as OpenCode
/// runtime MCP configs. OpenCode runs one MCP process per directory for every session there, so
/// the session id goes in its environment the way the Claude sidecar sets it for its sessions:
/// `COCKPIT_SESSION_ID`, unless the entry already sets it (an empty value means "find the session
/// by cwd"). Remote (`url`) entries and connectors switched off for the session are skipped.
fn mcp_configs(servers: Option<&Value>, session_id: &str, off: &[String]) -> Vec<(String, Value)> {
    let Some(servers) = servers.and_then(Value::as_object) else { return Vec::new() };
    servers
        .iter()
        .filter(|(name, _)| !off.contains(name))
        .filter_map(|(name, server)| {
            let command = server.get("command").and_then(Value::as_str)?;
            let args = server.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
            let mut env = server.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
            env.entry("COCKPIT_SESSION_ID").or_insert_with(|| json!(session_id));
            let command: Vec<&str> = std::iter::once(command).chain(args).collect();
            Some((name.clone(), json!({ "type": "local", "command": command, "environment": env })))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    //! Runs the adapter against a local server that replays payloads recorded from a real
    //! OpenCode server (opencode2 v0.0.0-beta-19425, 2026-12-06). The permission payloads follow
    //! the server's schema but were not captured live: this machine's config auto-allows them.
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const SESSION: &str = "ses_db3261cc3ffelrwfdAwGt46PeS";

    #[test]
    fn steps_add_up_to_each_models_share_of_the_turn() {
        let mut turn = Vec::new();
        let step = |cost: f64| json!({"cost": cost, "tokens": {"input": 1200, "output": 300, "reasoning": 100, "cache": {"read": 5000, "write": 0}}});
        add_step(&mut turn, "opencode-go/deepseek-v4.1", &step(0.001), Some(10_000));
        add_step(&mut turn, "opencode-go/deepseek-v4.1", &step(0.002), None);
        add_step(&mut turn, "opencode/kimi-k3", &json!({"tokens": {"input": 10, "output": 5, "reasoning": 0, "cache": {"read": 0, "write": 0}}}), None);
        assert_eq!(turn.len(), 2);
        let ds = &turn[0];
        assert_eq!((ds.input_tokens, ds.output_tokens, ds.cache_read_tokens, ds.timed_output_tokens, ds.generation_ms), (2400, 800, 10_000, 400, Some(10_000)));
        assert!((ds.cost_usd.unwrap() - 0.003).abs() < 1e-12);
        assert_eq!((turn[1].cost_usd, turn[1].generation_ms), (None, None));
    }

    /// Requests the fixture server received: (method, path-with-query, body).
    pub(crate) type Seen = Arc<Mutex<Vec<(String, String, Value)>>>;

    fn recorded(method: &str, path: &str, now_ms: i64) -> (u16, Value) {
        let bare = path.split('?').next().unwrap();
        let session = json!({"id": SESSION, "projectID": "cac37", "agent": "build", "cost": 0, "time": {"created": now_ms - 5000, "updated": now_ms},
            "title": "Acknowledged", "location": {"directory": "/work/app"}});
        match (method, bare) {
            ("GET", "/api/health") => (200, json!({"healthy": true, "version": "0.0.0-beta-19425", "pid": 1})),
            ("GET", "/api/session") => (200, json!({"data": [session, {"id": "ses_old", "title": "Old", "time": {"created": 1, "updated": 2}, "location": {"directory": "/elsewhere"}}], "cursor": {}})),
            ("POST", "/api/session") => (200, json!({"data": session})),
            ("GET", "/api/session/active") => (200, json!({"data": {"ses_running": {}}})),
            ("GET", p) if p.contains("ses_bogus") => (404, json!({"_tag": "SessionNotFoundError", "sessionID": "ses_bogus", "message": "Session not found: ses_bogus"})),
            ("GET", p) if p.ends_with("/message") => (200, json!({"data": [
                {"id": "msg_2", "time": {"created": 1796585689042i64, "completed": 1796585689112i64}, "type": "assistant", "agent": "build",
                 "content": [{"type": "reasoning", "text": "thinking"}, {"type": "text", "text": "ok"},
                             {"type": "tool", "id": "call_1", "name": "bash", "state": {"status": "completed", "input": {"command": "ls"}, "content": [{"type": "text", "text": "a.txt"}]}},
                             {"type": "hologram"}], "finish": "stop"},
                {"id": "msg_x", "type": "compaction"},
                {"id": "msg_1", "time": {"created": 1796585687916i64}, "text": "reply with the single word ok", "type": "user"}], "cursor": {}})),
            ("POST", p) if p.ends_with("/prompt") => (200, json!({"data": {"id": "msg_1", "sessionID": SESSION, "type": "user", "payload": {"text": "x"}, "delivery": "steer"}})),
            ("POST", p) if p.ends_with("/fork") => (200, json!({"data": {"id": "ses_fork", "fork": {"sessionID": SESSION, "boundary": {"type": "through", "messageID": "msg_2"}}}})),
            ("POST", p) if p.ends_with("/interrupt") => (200, json!({"interrupted": false})),
            ("POST", p) if p.ends_with("/model") => (200, json!({})),
            ("PUT", p) if p.starts_with("/api/mcp/") => (204, Value::Null),
            // A folder whose name says so has a connected cockpit server; one named "missing" has none to remove.
            ("GET", "/api/mcp") if path.contains("connected") => (200, json!({"data": [{"name": "cockpit", "status": {"status": "connected"}}, {"name": "other", "status": {"status": "failed", "error": "x"}}]})),
            ("GET", "/api/mcp") => (200, json!({"data": [{"name": "cockpit", "status": {"status": "failed", "error": "Connection closed"}}]})),
            ("DELETE", p) if p.starts_with("/api/mcp/") && path.contains("missing") => (404, json!({"_tag": "McpServerNotFoundError", "server": "cockpit", "message": "not found"})),
            ("DELETE", p) if p.starts_with("/api/mcp/") => (204, Value::Null),
            ("GET", "/api/permission/request") => (200, json!({"location": {"directory": "/work/app"}, "data": [
                {"id": "per_1", "sessionID": SESSION, "action": "bash", "resources": ["rm -rf build"], "message": "Run rm -rf build?"}]})),
            ("GET", "/api/form/request") => (200, json!({"location": {"directory": "/work/app"}, "data": []})),
            ("POST", p) if p.ends_with("/reply") || p.ends_with("/cancel") => (204, Value::Null),
            _ => (404, json!({"_tag": "NotFound", "message": format!("no fixture for {method} {path}")})),
        }
    }

    /// Serves the recorded responses; each `/api/event` connection replays the next script, then closes.
    pub(crate) async fn fixture_server(event_scripts: Vec<Vec<Value>>) -> (OpenCodeConfig, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = OpenCodeConfig { base_url: format!("http://{}", listener.local_addr().unwrap()), username: "opencode".into(), password: Some("secret".into()) };
        let seen: Seen = Arc::default();
        let scripts = Arc::new(Mutex::new(event_scripts.into_iter().collect::<std::collections::VecDeque<_>>()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                let (log, scripts) = (log.clone(), scripts.clone());
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let (head, mut body) = loop {
                        let mut chunk = [0u8; 4096];
                        let n = socket.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        raw.extend_from_slice(&chunk[..n]);
                        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break (String::from_utf8_lossy(&raw[..end]).into_owned(), raw[end + 4..].to_vec());
                        }
                    };
                    let mut request_line = head.lines().next().unwrap_or_default().split(' ');
                    let (method, path) = (request_line.next().unwrap_or_default().to_owned(), request_line.next().unwrap_or_default().to_owned());
                    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned()));
                    let length: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                    while body.len() < length {
                        let mut chunk = [0u8; 4096];
                        let n = socket.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&chunk[..n]);
                    }
                    // basic auth for opencode:secret
                    if header("authorization").as_deref() != Some("Basic b3BlbmNvZGU6c2VjcmV0") {
                        let _ = socket.write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
                        return;
                    }
                    log.lock().unwrap().push((method.clone(), path.clone(), serde_json::from_slice(&body).unwrap_or(Value::Null)));
                    if path == "/api/event" {
                        let script = scripts.lock().unwrap().pop_front();
                        let Some(script) = script else {
                            let _ = socket.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
                            return;
                        };
                        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n").await;
                        for event in script {
                            let _ = socket.write_all(format!("data: {event}\n\n: heartbeat\n\n").as_bytes()).await;
                            tokio::time::sleep(Duration::from_millis(15)).await;
                        }
                        return; // closing the connection is what makes the client reconnect
                    }
                    let (status, json) = recorded(&method, &path, chrono::Utc::now().timestamp_millis());
                    let payload = if json.is_null() { String::new() } else { json.to_string() };
                    let response = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}", payload.len());
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        (config, seen)
    }

    fn event(kind: &str, data: Value) -> Value {
        json!({"id": "evt_x", "created": 1796585687877i64, "type": kind, "data": data})
    }

    /// The MCP servers the fixture server was given: (path with query, body).
    pub(crate) fn mcp_puts(seen: &Seen) -> Vec<(String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "PUT" && p.starts_with("/api/mcp/")).map(|(_, p, b)| (p.clone(), b.clone())).collect()
    }

    #[test]
    fn mcp_servers_become_opencode_configs_that_know_their_session() {
        let servers = json!({
            "cockpit": { "command": "/bin/cockpit", "args": ["mcp"], "env": { "COCKPIT_HOME": "/h" } },
            "pinned": { "command": "x", "env": { "COCKPIT_SESSION_ID": "" } },
            "remote": { "type": "http", "url": "https://example.com/mcp" },
            "off": { "command": "y" },
        });
        let configs: HashMap<_, _> = mcp_configs(Some(&servers), "ses_1", &["off".into()]).into_iter().collect();
        assert_eq!(configs.len(), 2, "remote and switched-off servers are skipped: {configs:?}");
        assert_eq!(configs["cockpit"], json!({ "type": "local", "command": ["/bin/cockpit", "mcp"], "environment": { "COCKPIT_HOME": "/h", "COCKPIT_SESSION_ID": "ses_1" } }));
        assert_eq!(configs["pinned"]["environment"], json!({ "COCKPIT_SESSION_ID": "" }), "an id the caller set (even empty) is kept");
        assert!(mcp_configs(None, "ses_1", &[]).is_empty());
    }

    #[tokio::test]
    async fn attaching_again_keeps_a_connected_server_and_replaces_a_dead_one() {
        let (config, seen) = fixture_server(vec![]).await;
        let adapter = OpenCodeAdapter::new(config.clone()).unwrap();
        let servers = json!({ "cockpit": { "command": "cockpit", "args": ["mcp"] } });
        adapter.attach_mcp(&"ses_1".into(), Path::new("/work/connected"), &servers, false).await.unwrap();
        assert!(mcp_puts(&seen).is_empty(), "connected: left alone, so a call in flight is not cut off");
        adapter.attach_mcp(&"ses_1".into(), Path::new("/work/restarted"), &servers, false).await.unwrap();
        adapter.attach_mcp(&"ses_1".into(), Path::new("/work/connected"), &servers, true).await.unwrap();
        let puts: Vec<String> = mcp_puts(&seen).into_iter().map(|(p, _)| p).collect();
        assert_eq!(puts.len(), 2, "{puts:?}");
        assert!(puts[0].contains("restarted") && puts[1].contains("connected"), "{puts:?}");

        let client = OpenCodeClient::new(config).unwrap();
        assert!(client.remove_mcp(Path::new("/work/a"), "cockpit").await.unwrap());
        assert!(!client.remove_mcp(Path::new("/work/missing"), "cockpit").await.unwrap(), "nothing to remove is not an error");
    }

    #[tokio::test]
    async fn start_adds_mcp_servers_to_the_directory_before_prompting() {
        let (config, seen) = fixture_server(vec![]).await;
        let adapter = OpenCodeAdapter::new(config).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let opts = StartOpts { mcp_servers: Some(json!({ "cockpit": { "command": "cockpit", "args": ["mcp"] } })), ..Default::default() };
        let id = adapter.start(dir.path(), "hi", opts).await.unwrap();
        let url = reqwest::Url::parse_with_params("http://x/api/mcp/cockpit", [("location[directory]", dir.path().to_string_lossy())]).unwrap();
        assert_eq!(mcp_puts(&seen), [(format!("{}?{}", url.path(), url.query().unwrap()), json!({ "config": { "type": "local", "command": ["cockpit", "mcp"], "environment": { "COCKPIT_SESSION_ID": id } } }))]);
        let order: Vec<String> = seen.lock().unwrap().iter().map(|(m, p, _)| format!("{m} {}", p.split('?').next().unwrap())).collect();
        assert_eq!(order, ["POST /api/session", "PUT /api/mcp/cockpit", &format!("POST /api/session/{id}/prompt")]);
    }

    fn posts(seen: &Seen) -> Vec<(String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m == "POST").map(|(_, p, b)| (p.clone(), b.clone())).collect()
    }

    #[tokio::test]
    async fn lists_reads_and_drives_sessions() {
        let (config, seen) = fixture_server(vec![]).await;
        let adapter = OpenCodeAdapter::new(config).unwrap();
        assert_eq!(adapter.ensure_server().await.unwrap(), "0.0.0-beta-19425");

        let all = adapter.list_sessions(None).await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].id.as_str(), all[0].title.as_deref(), all[0].cwd.as_deref()), (SESSION, Some("Acknowledged"), Some("/work/app")));
        assert_eq!(adapter.list_sessions(Some(Path::new("/elsewhere"))).await.unwrap()[0].id, "ses_old");

        let messages = adapter.messages(&SESSION.to_string()).await.unwrap();
        assert_eq!(messages.len(), 2, "oldest first; the compaction record is skipped");
        assert_eq!((messages[0].role, messages[0].text().as_str()), (Role::User, "reply with the single word ok"));
        assert_eq!(messages[0].timestamp.as_deref(), Some("2026-12-06T19:34:47Z"));
        assert_eq!(messages[1].blocks.len(), 4);
        assert!(matches!(&messages[1].blocks[2], Block::ToolCall { name, input_summary, .. } if name == "bash" && input_summary == "ls"));
        assert_eq!(messages[1].blocks[3], Block::ToolResult { tool_call_id: "call_1".into(), text: "a.txt".into(), is_error: false, detail: None });

        let dir = tempfile::tempdir().unwrap();
        let opts = StartOpts { model: Some("opencode-go/deepseek-v4.1-flash".into()), ..Default::default() };
        let id = adapter.start(dir.path(), "reply with the single word ok", opts).await.unwrap();
        adapter.send(&id, "again").await.unwrap();
        assert_eq!(adapter.fork(&id).await.unwrap(), "ses_fork");
        adapter.interrupt(&id).await.unwrap();
        adapter.reply(&format!("perm:{id}:per_1"), Reply::Allow { always: true, updated_input: None, session: false, mode: None, suggestions: None }).await.unwrap();
        adapter.reply(&format!("perm:{id}:per_2"), Reply::Deny { message: Some("no".into()), interrupt: false }).await.unwrap();
        adapter.reply(&format!("form:{id}:frm_1"), Reply::Answers { answers: json!({"db": "sqlite"}).as_object().unwrap().clone() }).await.unwrap();
        adapter.reply(&format!("form:{id}:frm_2"), Reply::Cancel).await.unwrap();
        assert!(adapter.reply(&format!("form:{id}:frm_3"), Reply::Allow { always: false, updated_input: None, session: false, mode: None, suggestions: None }).await.is_err());
        assert!(adapter.reply(&"garbage".to_string(), Reply::Cancel).await.is_err());

        assert_eq!(
            posts(&seen),
            vec![
                ("/api/session".to_string(), json!({"location": {"directory": dir.path()}})),
                (format!("/api/session/{id}/model"), json!({"model": {"providerID": "opencode-go", "id": "deepseek-v4.1-flash"}})),
                (format!("/api/session/{id}/prompt"), json!({"text": "reply with the single word ok"})),
                (format!("/api/session/{id}/prompt"), json!({"text": "again"})),
                (format!("/api/session/{id}/fork"), json!({"boundary": {"type": "through"}})),
                (format!("/api/session/{id}/interrupt"), json!({})),
                (format!("/api/session/{id}/permission/per_1/reply"), json!({"reply": "always"})),
                (format!("/api/session/{id}/permission/per_2/reply"), json!({"reply": "reject", "message": "no"})),
                (format!("/api/session/{id}/form/frm_1/reply"), json!({"answer": {"db": "sqlite"}})),
                (format!("/api/session/{id}/form/frm_2/cancel"), json!({})),
            ]
        );
        let error = adapter.resume(&"ses_bogus".to_string()).await.unwrap_err();
        assert!(format!("{error:#}").contains("Session not found: ses_bogus"), "{error:#}");
    }

    #[tokio::test]
    async fn follows_events_and_resyncs_after_reconnect() {
        let turn = vec![
            event("server.connected", json!({})),
            event("session.inbox.enqueued", json!({"inboxID": "msg_1", "sessionID": SESSION, "item": {"type": "user", "payload": {"text": "hi"}, "delivery": "steer"}})),
            event("session.execution.started", json!({"sessionID": SESSION})),
            event("session.text.delta", json!({"sessionID": SESSION, "assistantMessageID": "msg_2", "ordinal": 0, "delta": "ok"})),
            event("session.text.ended", json!({"sessionID": SESSION, "assistantMessageID": "msg_2", "ordinal": 0, "text": "ok"})),
            event("session.tool.input.started", json!({"sessionID": SESSION, "assistantMessageID": "msg_2", "id": "call_1", "name": "bash"})),
            event("session.tool.called", json!({"sessionID": SESSION, "assistantMessageID": "msg_2", "id": "call_1", "input": {"command": "ls"}, "executed": true})),
            event("session.tool.failed", json!({"sessionID": SESSION, "assistantMessageID": "msg_2", "id": "call_1", "error": {"message": "exit 1"}})),
            event("form.created", json!({"form": {"id": "frm_1", "sessionID": SESSION, "title": "Pick", "fields": [{"key": "db", "title": "Which db?", "type": "string", "options": [{"value": "sqlite", "label": "SQLite"}]}]}})),
            event("form.replied", json!({"id": "frm_1", "sessionID": SESSION, "answer": {"db": "sqlite"}})),
            event("session.execution.succeeded", json!({"sessionID": SESSION})),
            event("some.future.event", json!({"sessionID": SESSION})),
        ];
        // Second connection: only `server.connected`; the pending permission must come from the resync.
        let (config, seen) = fixture_server(vec![turn, vec![event("server.connected", json!({}))]]).await;
        let adapter = OpenCodeAdapter::new(config).unwrap();
        let mut events = adapter.subscribe();
        let mut got: Vec<AgentEvent> = Vec::new();
        while !got.iter().any(|e| matches!(e, AgentEvent::Finished { .. })) || got.iter().filter(|e| matches!(e, AgentEvent::PermissionRequested(_))).count() < 1 {
            got.push(tokio::time::timeout(Duration::from_secs(10), events.next()).await.expect("event in time").unwrap());
        }
        let kinds: Vec<String> = got.iter().map(|e| serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_owned()).collect();

        // First connect resyncs too: the recorded pending permission and the running session show up.
        let AgentEvent::PermissionRequested(p) = got.iter().find(|e| matches!(e, AgentEvent::PermissionRequested(_))).unwrap() else { panic!() };
        assert_eq!((p.request_id.as_str(), p.tool_name.as_str(), p.title.as_deref()), (format!("perm:{SESSION}:per_1").as_str(), "bash", Some("Run rm -rf build?")));
        assert_eq!(kinds.iter().filter(|k| *k == "permission_requested").count(), 1, "the reconnect resync must not announce it twice: {kinds:?}");
        assert!(got.contains(&AgentEvent::StateChanged { session_id: "ses_running".into(), harness: HARNESS, state: SessionState::Working }));

        let messages: Vec<&Message> = got.iter().filter_map(|e| if let AgentEvent::Message { message, .. } = e { Some(message) } else { None }).collect();
        assert_eq!((messages[0].role, messages[0].text().as_str()), (Role::User, "hi"));
        assert_eq!(messages[1].text(), "ok");
        assert!(matches!(&messages[2].blocks[0], Block::ToolCall { name, .. } if name == "bash"));
        assert_eq!(messages[3].blocks[0], Block::ToolResult { tool_call_id: "call_1".into(), text: "exit 1".into(), is_error: true, detail: None });

        let AgentEvent::QuestionAsked(q) = got.iter().find(|e| matches!(e, AgentEvent::QuestionAsked(_))).unwrap() else { panic!() };
        assert_eq!((q.request_id.as_str(), q.questions[0].key.as_str(), q.questions[0].allow_custom), (format!("form:{SESSION}:frm_1").as_str(), "db", false));
        assert_eq!(q.questions[0].options[0].value, Some(json!("sqlite")));
        assert!(got.contains(&AgentEvent::RequestCancelled { session_id: SESSION.into(), request_id: format!("form:{SESSION}:frm_1") }));
        assert!(got.contains(&AgentEvent::Finished { session_id: SESSION.into(), harness: HARNESS, ok: true, result: Some("ok".into()), error: None, failure: None, decode_errors: Vec::new() }));

        // The client reconnected after the first stream closed, and resynced both times.
        tokio::time::sleep(Duration::from_millis(600)).await;
        let log = seen.lock().unwrap();
        assert!(log.iter().filter(|(_, p, _)| p == "/api/event").count() >= 2);
        assert!(log.iter().filter(|(_, p, _)| p.starts_with("/api/permission/request?location%5Bdirectory%5D=%2Fwork%2Fapp")).count() >= 2, "{log:?}");
    }
}
