//! Claude Code adapter: observes every session through its transcript, drives app sessions through the sidecar.
use super::sidecar::{Sidecar, SIDECAR_EXITED};
use super::transcript::{self, FollowFrom};
use crate::adapter::{AgentAdapter, Capabilities};
use crate::live::{self, LiveEvent};
use crate::types::{
    AgentEvent, Attachment, InitInfo, InitMcpServer, Message, PermissionKind, PermissionMode, PermissionRequest, PermissionSuggestion, Question, QuestionOption, QuestionRequest, Reply, RequestId, Role,
    SendOutcome, SessionId, SessionSummary, StartOpts, UsageEvent, UsageKind,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use cockpit_core::types::{Harness, SessionState};
use cockpit_core::Db;
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, Weak};
use tokio::sync::mpsc;
use tokio::sync::broadcast;
use tokio_stream::wrappers::UnboundedReceiverStream;

/// What a session that is reopened needs besides its id and cwd, as sidecar `StartParams` fields
/// (`additionalDirectories`, `mcpServers`, `env`, ...): the transcript does not record them. Built
/// from the session's launch record (`launch::reopen_params`).
pub type ReopenParams = Arc<dyn Fn(&str) -> Result<serde_json::Map<String, Value>> + Send + Sync>;

pub struct ClaudeAdapter {
    projects_root: PathBuf,
    sidecar: Arc<Sidecar>,
    /// Sessions the sidecar has open, so they can be failed if it dies.
    live: Arc<Mutex<HashSet<SessionId>>>,
    /// Everyone who called `subscribe`. One pump task translates the sidecar's events once and hands each result to all
    /// of them, so what changes the shared `live` set (a sidecar exit closing every session) is seen by every stream.
    subscribers: Subscribers,
    pump: Once,
    reopen: Option<ReopenParams>,
    /// Where session rows record their transcript path; without it every lookup scans the project folders.
    sessions: Option<Db>,
}

impl ClaudeAdapter {
    pub fn new(projects_root: PathBuf, sidecar: Sidecar) -> Self {
        ClaudeAdapter { projects_root, sidecar: Arc::new(sidecar), live: Arc::default(), subscribers: Arc::default(), pump: Once::new(), reopen: None, sessions: None }
    }

    /// Asked for every session the sidecar has to reopen (`send` to a cold session, `resume`).
    pub fn with_reopen_params(mut self, reopen: ReopenParams) -> Self {
        self.reopen = Some(reopen);
        self
    }

    /// Looks a session's transcript up by the path its row recorded before scanning the project folders.
    pub fn with_sessions(mut self, db: Db) -> Self {
        self.sessions = Some(db);
        self
    }

    /// Whether this process's sidecar is hosting the session right now.
    pub fn is_live(&self, id: &str) -> bool {
        self.live.lock().unwrap().contains(id)
    }

    /// `{ sessionId, cwd, ...reopen params }` for a session the sidecar is not hosting.
    fn reopen_params(&self, id: &str) -> Result<Value> {
        let mut params = match &self.reopen {
            Some(reopen) => reopen(id)?,
            None => serde_json::Map::new(),
        };
        // A conversation that was rewound and not continued yet is reopened where it was rewound to
        // (`{ resume_at, old_leaf }`), for as long as its transcript still ends where it did then.
        if let Some(rewind) = params.remove("rewind") {
            let point = transcript::RewindPoint { resume_at: rewind["resume_at"].as_str().unwrap_or_default().to_owned(), old_leaf: rewind["old_leaf"].as_str().unwrap_or_default().to_owned() };
            if self.transcript_path(id).and_then(|path| transcript::leaf(&path)).ok().flatten().as_deref() == Some(point.old_leaf.as_str()) {
                params.insert("resumeSessionAt".into(), json!(point.resume_at));
            }
        }
        params.insert("sessionId".into(), json!(id));
        params.insert("cwd".into(), json!(self.session_cwd(id)?));
        Ok(Value::Object(params))
    }

    /// `~/.claude/projects` and the sidecar found on first use (a missing sidecar only fails drive calls).
    pub fn discover() -> Self {
        Self::new(cockpit_core::paths::claude_projects_root(), Sidecar::lazy())
    }

    /// The session's transcript, `None` while it has none.
    pub fn find_transcript(&self, id: &str) -> Result<Option<PathBuf>> {
        match &self.sessions {
            Some(db) => transcript::locate_transcript(db, &self.projects_root, id),
            None => transcript::find_transcript(&self.projects_root, id),
        }
    }

    pub fn projects_root(&self) -> &Path {
        &self.projects_root
    }

    pub fn transcript_path(&self, id: &str) -> Result<PathBuf> {
        self.find_transcript(id)?.with_context(|| format!("no Claude Code transcript for session {id} under {}", self.projects_root.display()))
    }

    /// New messages as the transcript file grows: the live view for sessions the app does not drive.
    pub fn follow(&self, id: &str, from: FollowFrom) -> Result<BoxStream<'static, Message>> {
        self.follow_at(id, from, None)
    }

    /// `follow` for a conversation that may have been rewound and not continued yet.
    pub fn follow_at(&self, id: &str, from: FollowFrom, rewound: Option<transcript::RewindPoint>) -> Result<BoxStream<'static, Message>> {
        Ok(transcript::follow_at(self.transcript_path(id)?, from, rewound).boxed())
    }

    /// The parameters of a `send`: the sidecar reopens the session itself when it is not live (same
    /// id, the SDK's `resume`) and needs the cwd and the session's extra folders for that. They go
    /// along even when the session looks live here: the sidecar closes a session that sat idle for a
    /// while without saying so, and then reopens it from these.
    fn send_params(&self, id: &str) -> Result<Value> {
        match self.reopen_params(id) {
            Ok(params) => Ok(params),
            // Started a moment ago: no transcript yet, and the sidecar still has it open.
            Err(_) if self.is_live(id) => Ok(json!({ "sessionId": id })),
            Err(e) => Err(e),
        }
    }

    /// Sends a message with its attachments. With `queue`, a message sent while a turn runs waits
    /// in the sidecar's queue until the turn ends; without it Claude Code gets it at once. `context`
    /// (the next-turn note) goes with the message as a `<system-reminder>` block after the text.
    pub async fn send_message(&self, id: &str, text: &str, attachments: &[Attachment], queue: bool, context: Option<&str>) -> Result<SendOutcome> {
        let mut params = self.send_params(id)?;
        params["text"] = json!(text);
        if let Some(context) = context {
            params["context"] = json!(context);
        }
        if !attachments.is_empty() {
            params["attachments"] = attachments_json(attachments);
        }
        if queue {
            params["queue"] = json!(true);
        }
        let answer = self.sidecar.request("send", params).await?;
        self.live.lock().unwrap().insert(id.to_owned());
        let text = |k: &str| answer.get(k).and_then(Value::as_str).map(str::to_owned);
        Ok(SendOutcome { queued: answer.get("queued").and_then(Value::as_bool).unwrap_or(false), queue_id: text("queueId"), uuid: text("uuid") })
    }

    /// Asks the sidecar something about a session it has open. `Ok(None)`: the session is not live
    /// there (the answer's `flag` is not `true`), and it is forgotten here.
    pub async fn ask_live(&self, method: &str, id: &str, mut params: Value, flag: &str) -> Result<Option<Value>> {
        if !self.is_live(id) {
            return Ok(None);
        }
        params["sessionId"] = json!(id);
        let answer = self.sidecar.request(method, params).await?;
        if answer.get(flag).and_then(Value::as_bool) != Some(true) {
            // A request that names something else that is gone (a queued message, a task) does not mean the session is.
            if flag == "live" {
                self.live.lock().unwrap().remove(id);
            }
            return Ok(None);
        }
        Ok(Some(answer))
    }

    /// A sidecar request that needs no live session (`commands`, `account`).
    pub async fn ask(&self, method: &str, params: Value) -> Result<Value> {
        self.sidecar.request(method, params).await
    }

    /// Closes the session's process and reopens it so that the conversation continues from the
    /// transcript entry `resume_at`. Everything after it stays in the file as an abandoned branch.
    pub async fn rewind_conversation(&self, id: &str, resume_at: &str) -> Result<()> {
        let mut params = self.reopen_params(id)?;
        params["resumeSessionAt"] = json!(resume_at);
        self.sidecar.request("rewind_conversation", params).await?;
        self.live.lock().unwrap().insert(id.to_owned());
        Ok(())
    }

    /// Size of the transcript file in bytes; 0 while there is none.
    pub fn transcript_len(&self, id: &str) -> u64 {
        self.transcript_path(id).ok().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0)
    }

    /// The messages in the last `max_bytes` of the transcript (see `transcript::tail_messages`).
    pub fn tail_messages(&self, id: &str, max_bytes: u64) -> Result<Vec<Message>> {
        transcript::tail_messages(&self.transcript_path(id)?, max_bytes)
    }

    /// What the user first asked the session; `None` while it has no transcript or no prompt yet.
    pub fn first_prompt(&self, id: &str) -> Result<Option<String>> {
        Ok(self.names(id)?.first_prompt)
    }

    /// Claude Code's own title for the session, its first prompt and the last thing the agent said.
    /// All `None` while it has no transcript.
    pub fn names(&self, id: &str) -> Result<transcript::Names> {
        match self.find_transcript(id)? {
            Some(path) => transcript::names(&path),
            None => Ok(transcript::Names::default()),
        }
    }

    /// The working directory recorded in the session's transcript; the sidecar needs it to reopen the session.
    fn session_cwd(&self, id: &str) -> Result<String> {
        transcript::session_cwd(&self.transcript_path(id)?)?.with_context(|| format!("transcript for {id} records no cwd"))
    }

    /// The models Claude Code offers, as the sidecar's `models` answer (`{ models, source, fetchedAt }`).
    /// Starts the sidecar when it is not running: the list only exists inside a Claude Code process.
    pub async fn models(&self) -> Result<Value> {
        self.sidecar.request("models", json!({})).await
    }

    /// Sends a setting to the session if the sidecar has it open. `Ok(None)`: not live, nothing sent
    /// (the sidecar is not started just to find that out). `Ok(Some(answer))`: applied.
    async fn set_live(&self, method: &str, id: &str, key: &str, value: &str) -> Result<Option<Value>> {
        if !self.is_live(id) {
            return Ok(None);
        }
        let answer = self.sidecar.request(method, json!({ "sessionId": id, key: value })).await?;
        // The sidecar closes idle sessions without saying so.
        if answer.get("applied").and_then(Value::as_bool) != Some(true) {
            self.live.lock().unwrap().remove(id);
            return Ok(None);
        }
        Ok(Some(answer))
    }

    /// Changes the model of a live session from its next response on. `false`: the session is not live.
    pub async fn set_model_live(&self, id: &str, model: &str) -> Result<bool> {
        Ok(self.set_live("set_model", id, "model", model).await?.is_some())
    }

    /// Changes a live session's permission mode and returns the mode now in effect. `None`: not live.
    pub async fn set_permission_mode_live(&self, id: &str, mode: PermissionMode) -> Result<Option<PermissionMode>> {
        let answer = self.set_live("set_permission_mode", id, "mode", mode.sdk_name()).await?;
        Ok(answer.map(|a| a.get("mode").and_then(Value::as_str).and_then(PermissionMode::from_sdk_name).unwrap_or(mode)))
    }

    /// Changes a live session's effort level. `false`: the session is not live.
    pub async fn set_effort_live(&self, id: &str, effort: &str) -> Result<bool> {
        Ok(self.set_live("set_effort", id, "effort", effort).await?.is_some())
    }

    /// What only the running Claude Code process knows (the sidecar's `inspect` answer). `None`: not live.
    pub async fn inspect_live(&self, id: &str) -> Result<Option<Value>> {
        if !self.is_live(id) {
            return Ok(None);
        }
        let answer = self.sidecar.request("inspect", json!({ "sessionId": id })).await?;
        if answer.get("live").and_then(Value::as_bool) != Some(true) {
            self.live.lock().unwrap().remove(id);
            return Ok(None);
        }
        Ok(Some(answer))
    }

    /// A copy of the session under a new id: all of it, or only up to and including the message `up_to`.
    pub async fn fork_at(&self, id: &str, up_to: Option<&str>) -> Result<SessionId> {
        let mut params = json!({ "sessionId": id });
        if let Some(up_to) = up_to {
            params["upToMessageId"] = json!(up_to);
        }
        let result = self.sidecar.request("fork", params).await?;
        Ok(result.get("sessionId").and_then(Value::as_str).context("sidecar fork returned no sessionId")?.to_owned())
    }

    /// Caps how many sessions keep a Claude Code process at once (0 = no cap). Over the cap, the sidecar
    /// hibernates the session idle longest; `send` resumes it in place. Applied to a running sidecar
    /// now and to the next one at its start.
    pub async fn set_max_live(&self, max_live: u32) -> Result<()> {
        self.sidecar.set_spawn_env(MAX_LIVE_ENV, &max_live.to_string());
        self.sidecar.request_if_running("limits", json!({ "maxLive": max_live })).await?;
        Ok(())
    }

    /// How many sessions the sidecar has open. `None`: no sidecar process is up (nothing is started to ask).
    pub async fn live_count(&self) -> Option<u32> {
        let answer = self.sidecar.request_if_running("ping", json!({})).await.ok()??;
        answer.get("live").and_then(Value::as_u64).map(|n| n as u32)
    }

    /// The sessions the sidecar hosts now.
    pub fn live_sessions(&self) -> Vec<SessionId> {
        self.live.lock().unwrap().iter().cloned().collect()
    }

    /// Stops the sidecar. Its sessions stay on disk (resumable); the caller records their stop first
    /// (`AgentService::shutdown`), since the sidecar's own `closed` events may not be read before the app exits.
    pub async fn shutdown(&self) {
        self.sidecar.shutdown().await;
        self.live.lock().unwrap().clear();
    }
}

/// Sidecar event params → the app's event. `None` for events the app does not need (`ready`, `init`).
/// The sidecar's variable for the cap on live sessions (sidecar/claude/index.ts).
const MAX_LIVE_ENV: &str = "COCKPIT_SIDECAR_MAX_LIVE";

pub(crate) fn translate(raw: &Value, live: &Mutex<HashSet<SessionId>>) -> Vec<AgentEvent> {
    let text = |k: &str| raw.get(k).and_then(Value::as_str).map(str::to_owned);
    let Some(kind) = text("type") else { return Vec::new() };
    let session_id = text("sessionId").unwrap_or_default();
    let harness = Harness::ClaudeCode;
    match kind.as_str() {
        "message" => {
            let role = match raw.get("role").and_then(Value::as_str) {
                Some("user") => Role::User,
                _ => Role::Assistant,
            };
            let blocks = transcript::normalize_with_result(raw.pointer("/message/content").unwrap_or(&Value::Null), raw.get("toolUseResult").filter(|r| !r.is_null()));
            if blocks.is_empty() {
                return Vec::new();
            }
            let message = Message { id: text("uuid"), session_id: session_id.clone(), role, blocks, timestamp: Some(cockpit_core::now()) };
            match text("parentToolUseId") {
                // A subagent's own conversation: not part of the main one, sent on with the call it runs under.
                Some(parent_tool_use_id) => vec![AgentEvent::Live { session_id, event: LiveEvent::SubagentMessage { parent_tool_use_id, agent_id: text("agentId"), subagent_type: text("subagentType"), message } }],
                None => vec![AgentEvent::Message { session_id, message }],
            }
        }
        // Shaped by the sidecar (streamed text, a turn's result, the queue), and every other SDK message as it came.
        "live" => vec![AgentEvent::Live { session_id, event: live::from_sidecar(raw.get("event").unwrap_or(&Value::Null)) }],
        "sdk" => live::from_sdk(&text("sdkType").unwrap_or_default(), raw.get("payload").unwrap_or(&Value::Null)).map(|event| AgentEvent::Live { session_id, event }).into_iter().collect(),
        // The sidecar closed the session's process; `send` resumes it. Whether that stopped anything
        // is the lifecycle's to decide from the reason and the state it was in.
        "closed" => {
            live.lock().unwrap().remove(&session_id);
            let mut decode_errors = Vec::new();
            // A reason this app does not know still means the process is gone: it is closed as lost, and says so.
            let reason = match text("reason").map(|r| (r.parse(), r)) {
                Some((Ok(reason), _)) => reason,
                other => {
                    decode_errors.push(format!("the sidecar closed the session for {}", other.map_or("no reason".to_owned(), |(_, r)| format!("the unknown reason {r:?}"))));
                    crate::lifecycle::CloseReason::Lost
                }
            };
            vec![AgentEvent::Closed {
                session_id,
                harness,
                reason,
                state: text("state").and_then(|s| s.parse().ok()),
                error: text("error"),
                queue: decode_list(raw, "queue", "the queued messages", &mut decode_errors),
                tasks: decode_list(raw, "tasks", "the running tasks", &mut decode_errors),
                decode_errors,
            }]
        }
        "state" => {
            let Some(state) = text("state").and_then(|s| s.parse::<SessionState>().ok()) else { return Vec::new() };
            // A state comes from a session the sidecar hosts: that is also how a rewound session, closed and reopened
            // under its id, becomes live again whichever of the `closed` and this reaches the pump last.
            if matches!(state, SessionState::Done | SessionState::Failed) {
                live.lock().unwrap().remove(&session_id);
            } else {
                live.lock().unwrap().insert(session_id.clone());
            }
            vec![AgentEvent::StateChanged { session_id, harness, state }]
        }
        "permission_requested" => vec![AgentEvent::PermissionRequested(PermissionRequest {
            title: text("title"),
            description: text("description").or_else(|| text("decisionReason")),
            can_always_allow: raw.get("canAlwaysAllow").and_then(Value::as_bool).unwrap_or(false),
            kind: text("requestKind").and_then(|k| k.parse().ok()).unwrap_or(PermissionKind::Tool),
            plan: text("plan"),
            plan_file_path: text("planFilePath"),
            tool_use_id: text("toolUseId"),
            display_name: text("displayName"),
            decision_reason: text("decisionReason"),
            blocked_path: text("blockedPath"),
            suggestions: raw.get("suggestions").and_then(Value::as_array).map(|s| s.iter().map(PermissionSuggestion::from_sdk).collect()).unwrap_or_default(),
            agent_id: text("agentId"),
            mcp_server: raw.get("mcpServer").filter(|m| !m.is_null()).cloned(),
            default_to_no: raw.get("defaultToNo").and_then(Value::as_bool).unwrap_or(false),
            ..PermissionRequest::tool(text("requestId").unwrap_or_default(), session_id, harness, text("toolName").unwrap_or_default(), raw.get("input").cloned().unwrap_or(Value::Null))
        })],
        "question_asked" => {
            let raw_questions = raw.get("questions").cloned().unwrap_or(Value::Null);
            let questions = raw_questions.as_array().map(|qs| qs.iter().filter_map(claude_question).collect()).unwrap_or_default();
            vec![AgentEvent::QuestionAsked(QuestionRequest {
                request_id: text("requestId").unwrap_or_default(),
                session_id,
                harness,
                title: None,
                questions,
                raw: raw_questions,
            })]
        }
        "request_cancelled" => vec![AgentEvent::RequestCancelled { session_id, request_id: text("requestId").unwrap_or_default() }],
        "finished" => {
            let mut decode_errors = Vec::new();
            let failure = decode_one(raw, "failure", "the turn's failure detail", &mut decode_errors);
            vec![AgentEvent::Finished { session_id, harness, ok: raw.get("ok").and_then(Value::as_bool).unwrap_or(false), result: text("result"), error: text("error"), failure, decode_errors }]
        }
        "usage" => {
            let usage = raw.get("usage").unwrap_or(&Value::Null);
            let count = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
            let kind = text("kind").and_then(|k| k.parse::<UsageKind>().ok());
            let mut decode_errors = Vec::new();
            let models = decode_list(raw, "models", "the per-model turn usage", &mut decode_errors);
            let tools = decode_list(raw, "tools", "the tool timings", &mut decode_errors);

            vec![AgentEvent::Usage(UsageEvent {
                session_id,
                kind,
                model: text("model"),
                input_tokens: count("input_tokens"),
                output_tokens: count("output_tokens"),
                cache_read_tokens: count("cache_read_input_tokens"),
                cache_write_tokens: count("cache_creation_input_tokens"),
                cost_usd: raw.get("costUsd").and_then(Value::as_f64),
                duration_ms: raw.get("durationMs").and_then(Value::as_u64),
                duration_api_ms: raw.get("durationApiMs").and_then(Value::as_u64),
                num_turns: raw.get("numTurns").and_then(Value::as_u64),
                interrupted: raw.get("interrupted").and_then(Value::as_bool).unwrap_or(false),
                // The sidecar's timed tool calls (`measure.ts` `ToolClock`), already in `ToolTiming`'s shape.
                tools,
                context_tokens: raw.get("contextTokens").and_then(Value::as_u64),
                context_window: raw.get("contextWindow").and_then(Value::as_u64),
                subagent: raw.get("subagent").and_then(Value::as_bool).unwrap_or(false),
                // The sidecar's per-model share of the turn (`measure.ts`), already in `ModelTurn`'s shape.
                models,
                decode_errors,
            })]
        }
        "init" => vec![AgentEvent::Init(init_info(raw, session_id))],
        "compacted" => vec![AgentEvent::Compacted {
            session_id,
            trigger: text("trigger"),
            pre_tokens: raw.get("preTokens").and_then(Value::as_u64),
            post_tokens: raw.get("postTokens").and_then(Value::as_u64),
        }],
        SIDECAR_EXITED => {
            // Every session the dead process was hosting lost its process; the lifecycle decides from
            // each session's row whether work was lost.
            let orphaned: Vec<SessionId> = live.lock().unwrap().drain().collect();
            orphaned
                .into_iter()
                .map(|session_id| AgentEvent::Closed { session_id, harness, reason: crate::lifecycle::CloseReason::SidecarExit, state: None, error: None, queue: Vec::new(), tasks: Vec::new(), decode_errors: Vec::new() })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Translates the sidecar's events once and hands the result to every subscriber, until the sidecar is gone.
async fn pump(mut raw: broadcast::Receiver<Value>, sidecar: Weak<Sidecar>, live: Arc<Mutex<HashSet<SessionId>>>, subscribers: Subscribers, db: Option<Db>) {
    loop {
        let events = match raw.recv().await {
            Ok(raw) => translate(&raw, &live),
            // The pump fell behind and lost events (the UI catches up on messages through `messages`): what they
            // said about each session's state is read again instead.
            Err(broadcast::error::RecvError::Lagged(_)) => match sidecar.upgrade() {
                Some(sidecar) => resync(&sidecar, &live, db.as_ref()).await,
                None => return,
            },
            Err(broadcast::error::RecvError::Closed) => return,
        };
        deliver(&subscribers, &events, db.as_ref());
    }
}

/// Everyone who called `subscribe`.
type Subscribers = Arc<Mutex<Vec<Subscriber>>>;

/// How many events a subscriber that is not reading may have waiting before the ones that may be lost are dropped.
const SUBSCRIBER_BACKLOG: usize = 1024;

/// One subscriber's channel. It never refuses a `Closed` or a `StateChanged` (a `Closed` that a slow reader lost would
/// leave its session `working` for good, and the two are small and only as many as the sessions change); every other
/// event waits only while fewer than `SUBSCRIBER_BACKLOG` of them are queued, else it is dropped, and the reader
/// catches up on messages and prompts the way it does after a lagging pump (`messages`, the next resync).
struct Subscriber {
    tx: mpsc::UnboundedSender<AgentEvent>,
    /// Droppable events sent and not yet read.
    queued: Arc<AtomicUsize>,
    /// Whether the last droppable event was dropped, so one drop episode is logged once.
    dropping: bool,
}

/// Whether the subscriber must get this event whatever it has queued.
fn guaranteed(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::Closed { .. } | AgentEvent::StateChanged { .. })
}

impl Subscriber {
    fn new() -> (Self, BoxStream<'static, AgentEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let read = queued.clone();
        let stream = UnboundedReceiverStream::new(rx)
            .inspect(move |event| {
                if !guaranteed(event) {
                    read.fetch_sub(1, Ordering::SeqCst);
                }
            })
            .boxed();
        (Subscriber { tx, queued, dropping: false }, stream)
    }

    /// `false`: the stream was dropped and nobody is left to tell.
    fn send(&mut self, event: &AgentEvent, db: Option<&Db>) -> bool {
        if guaranteed(event) {
            return self.tx.send(event.clone()).is_ok();
        }
        if self.queued.load(Ordering::SeqCst) >= SUBSCRIBER_BACKLOG {
            if !self.dropping {
                self.dropping = true;
                if let Some(db) = db {
                    db.log_error("agents.sidecar.subscriber", &format!("a subscriber is {SUBSCRIBER_BACKLOG} events behind; dropping what it can catch up on until it reads"));
                }
            }
            return !self.tx.is_closed();
        }
        self.dropping = false;
        self.queued.fetch_add(1, Ordering::SeqCst);
        self.tx.send(event.clone()).is_ok()
    }
}

/// Hands events to every subscriber; one whose stream was dropped has nobody to tell and is forgotten.
fn deliver(subscribers: &Mutex<Vec<Subscriber>>, events: &[AgentEvent], db: Option<&Db>) {
    subscribers.lock().unwrap().retain_mut(|subscriber| events.iter().all(|event| subscriber.send(event, db)));
}

/// After lost events: the state and running tasks of every session the sidecar hosts, and a `Lost`
/// close for each one this side thought live that it no longer hosts.
async fn resync(sidecar: &Sidecar, live: &Mutex<HashSet<SessionId>>, db: Option<&Db>) -> Vec<AgentEvent> {
    let hosted = match sidecar.request_if_running("live_sessions", json!({})).await {
        Ok(Some(answer)) => answer.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default(),
        // No sidecar: its exit event says what happened to its sessions.
        Ok(None) => return Vec::new(),
        // Nothing better is known; the next event of each session sets it right.
        Err(e) => {
            if let Some(db) = db {
                db.log_error("agents.sidecar.resync", &format!("could not read the hosted sessions after lost events: {e:#}"));
            }
            return Vec::new();
        }
    };
    resync_events(&hosted, live)
}

pub(crate) fn resync_events(hosted: &[Value], live: &Mutex<HashSet<SessionId>>) -> Vec<AgentEvent> {
    let harness = Harness::ClaudeCode;
    let mut events = Vec::new();
    let mut ids = HashSet::new();
    for session in hosted {
        let Some(session_id) = session.get("sessionId").and_then(Value::as_str).map(str::to_owned) else { continue };
        ids.insert(session_id.clone());
        if let Some(state) = session.get("state").and_then(Value::as_str).and_then(|s| s.parse::<SessionState>().ok()) {
            events.push(AgentEvent::StateChanged { session_id: session_id.clone(), harness, state });
        }
        let tasks = session.get("tasks").cloned().and_then(|t| serde_json::from_value(t).ok()).unwrap_or_default();
        events.push(AgentEvent::Live { session_id: session_id.clone(), event: LiveEvent::TasksRunning { tasks } });
        let call = session.get("call").cloned().and_then(|c| serde_json::from_value(c).ok());
        events.push(AgentEvent::Live { session_id, event: LiveEvent::ToolRunning { call } });
    }
    let mut known = live.lock().unwrap();
    let gone: Vec<SessionId> = known.iter().filter(|id| !ids.contains(*id)).cloned().collect();
    for session_id in gone {
        known.remove(&session_id);
        events.push(AgentEvent::Closed { session_id, harness, reason: crate::lifecycle::CloseReason::Lost, state: None, error: None, queue: Vec::new(), tasks: Vec::new(), decode_errors: Vec::new() });
    }
    known.extend(ids);
    events
}

/// The sidecar `StartParams` fields of a session's options, for a start and for a reopen alike
/// (the reopen leaves out what only goes with the first message: prompt, attachments, context).
pub(crate) fn start_params(opts: &StartOpts) -> serde_json::Map<String, Value> {
    let mut fields = serde_json::Map::new();
    fields.insert("origin".into(), json!(opts.origin.unwrap_or(cockpit_core::types::SessionOrigin::App).to_string()));
    if let Some(model) = &opts.model {
        fields.insert("model".into(), json!(model));
    }
    if let Some(mode) = opts.permission_mode {
        fields.insert("permissionMode".into(), json!(mode.sdk_name()));
    }
    if let Some(servers) = &opts.mcp_servers {
        fields.insert("mcpServers".into(), servers.clone());
    }
    if let Some(tools) = &opts.tools {
        fields.insert("tools".into(), json!(tools));
    }
    if !opts.additional_dirs.is_empty() {
        fields.insert("additionalDirectories".into(), json!(opts.additional_dirs));
    }
    if !opts.env.is_empty() {
        fields.insert("env".into(), json!(opts.env));
    }
    // Agent profile options (`profiles::ProfileService::apply`).
    if let Some(append) = &opts.append_system_prompt {
        fields.insert("appendSystemPrompt".into(), json!(append));
    }
    if let Some(effort) = opts.effort {
        fields.insert("effort".into(), json!(effort));
    }
    if opts.thinking_off {
        fields.insert("thinking".into(), json!("off"));
    }
    if !opts.allowed_tools.is_empty() {
        fields.insert("allowedTools".into(), json!(opts.allowed_tools));
    }
    if !opts.disallowed_tools.is_empty() {
        fields.insert("disallowedTools".into(), json!(opts.disallowed_tools));
    }
    if !opts.connectors_off.is_empty() {
        fields.insert("deniedMcpServers".into(), json!(opts.connectors_off));
    }
    if opts.read_only {
        fields.insert("readOnly".into(), json!(true));
    }
    // The agent profiles as subagents its Agent tool can pick (`profiles::ProfileService::subagents`).
    if let Some(agents) = opts.agents.as_ref().filter(|a| !a.is_empty()) {
        fields.insert("agents".into(), json!(agents));
    }
    fields
}

fn attachments_json(attachments: &[Attachment]) -> Value {
    json!(attachments.iter().map(|a| json!({ "mediaType": a.media_type, "data": a.data, "name": a.name })).collect::<Vec<_>>())
}

/// `decode_list` for one value.
fn decode_one<T: serde::de::DeserializeOwned>(raw: &Value, key: &str, what: &str, errors: &mut Vec<String>) -> Option<T> {
    let value = raw.get(key).filter(|v| !v.is_null())?;
    match serde_json::from_value(value.clone()) {
        Ok(decoded) => Some(decoded),
        Err(e) => {
            errors.push(format!("the sidecar's {what} have an unexpected shape, not recorded: {e}"));
            None
        }
    }
}

/// A list the sidecar sends in a typed shape (`key` of `raw`): empty when absent; when it does not decode,
/// empty with the reason added to `errors` (the service logs them), never dropped silently.
fn decode_list<T: serde::de::DeserializeOwned>(raw: &Value, key: &str, what: &str, errors: &mut Vec<String>) -> Vec<T> {
    let Some(value) = raw.get(key).filter(|v| !v.is_null()) else { return Vec::new() };
    serde_json::from_value(value.clone()).unwrap_or_else(|e| {
        errors.push(format!("the sidecar's {what} have an unexpected shape, not recorded: {e}"));
        Vec::new()
    })
}

/// The sidecar's `init` payload (also the `init` part of its `inspect` answer) → `InitInfo`.
pub(crate) fn init_info(raw: &Value, session_id: SessionId) -> InitInfo {
    let text = |k: &str| raw.get(k).and_then(Value::as_str).map(str::to_owned);
    let names = |k: &str| raw.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    let servers = raw.get("mcpServers").and_then(Value::as_array).map(|a| a.iter().filter_map(|s| Some(InitMcpServer { name: s.get("name")?.as_str()?.to_owned(), status: s.get("status").and_then(Value::as_str).unwrap_or_default().to_owned() })).collect());
    InitInfo {
        session_id,
        model: text("model"),
        permission_mode: text("permissionMode").and_then(|m| PermissionMode::from_sdk_name(&m)),
        effort: text("effort"),
        claude_code_version: text("claudeCodeVersion"),
        tools: names("tools"),
        mcp_servers: servers.unwrap_or_default(),
        skills: names("skills"),
        slash_commands: names("slashCommands"),
        agents: names("agents"),
    }
}

/// One `AskUserQuestion` entry → the normalized question. Claude always lets the user type something else.
fn claude_question(q: &Value) -> Option<Question> {
    let question = q.get("question")?.as_str()?.to_owned();
    let multi_select = q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false);
    let options = q
        .get("options")
        .and_then(Value::as_array)
        .map(|opts| {
            opts.iter()
                .filter_map(|o| {
                    Some(QuestionOption {
                        label: o.get("label")?.as_str()?.to_owned(),
                        description: o.get("description").and_then(Value::as_str).map(str::to_owned),
                        value: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Question {
        key: question.clone(),
        question,
        header: q.get("header").and_then(Value::as_str).map(str::to_owned),
        options,
        multi_select,
        allow_custom: true,
        value_type: if multi_select { "multiselect" } else { "string" }.into(),
        required: true,
    })
}

#[async_trait]
impl AgentAdapter for ClaudeAdapter {
    fn harness(&self) -> Harness {
        Harness::ClaudeCode
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::ALL
    }

    async fn list_sessions(&self, dir: Option<&Path>) -> Result<Vec<SessionSummary>> {
        let (root, dir) = (self.projects_root.clone(), dir.map(Path::to_path_buf));
        tokio::task::spawn_blocking(move || transcript::list_sessions(&root, dir.as_deref())).await?
    }

    async fn messages(&self, id: &SessionId) -> Result<Vec<Message>> {
        let path = self.transcript_path(id)?;
        tokio::task::spawn_blocking(move || transcript::read_messages(&path)).await?
    }

    fn subscribe(&self) -> BoxStream<'static, AgentEvent> {
        let (subscriber, stream) = Subscriber::new();
        self.subscribers.lock().unwrap().push(subscriber);
        self.pump.call_once(|| {
            tokio::spawn(pump(self.sidecar.subscribe(), Arc::downgrade(&self.sidecar), self.live.clone(), self.subscribers.clone(), self.sessions.clone()));
        });
        stream
    }

    async fn start(&self, dir: &Path, prompt: &str, opts: StartOpts) -> Result<SessionId> {
        anyhow::ensure!(dir.is_dir(), "{} is not a directory", dir.display());
        let mut fields = start_params(&opts);
        fields.insert("cwd".into(), json!(dir));
        fields.insert("prompt".into(), json!(prompt));
        if !opts.attachments.is_empty() {
            fields.insert("attachments".into(), attachments_json(&opts.attachments));
        }
        if let Some(context) = &opts.context {
            fields.insert("context".into(), json!(context));
        }
        let params = Value::Object(fields);
        let result = self.sidecar.request("start", params).await?;
        let id = result.get("sessionId").and_then(Value::as_str).context("sidecar start returned no sessionId")?.to_owned();
        self.live.lock().unwrap().insert(id.clone());
        Ok(id)
    }

    async fn send(&self, id: &SessionId, text: &str) -> Result<()> {
        self.send_message(id, text, &[], false, None).await.map(|_| ())
    }

    async fn resume(&self, id: &SessionId) -> Result<()> {
        self.sidecar.request("resume", self.reopen_params(id)?).await?;
        self.live.lock().unwrap().insert(id.clone());
        Ok(())
    }

    async fn fork(&self, id: &SessionId) -> Result<SessionId> {
        self.fork_at(id, None).await
    }


    async fn interrupt(&self, id: &SessionId) -> Result<()> {
        let answer = self.sidecar.request("interrupt", json!({ "sessionId": id })).await?;
        // The sidecar does not host it: a session this side thought live lost its process unseen, and stopping it is
        // what clears it (the same close as a resync that finds it gone).
        if answer.get("interrupted").and_then(Value::as_bool) != Some(true) && self.live.lock().unwrap().remove(id) {
            let lost = AgentEvent::Closed { session_id: id.clone(), harness: Harness::ClaudeCode, reason: crate::lifecycle::CloseReason::Lost, state: None, error: None, queue: Vec::new(), tasks: Vec::new(), decode_errors: Vec::new() };
            deliver(&self.subscribers, &[lost], self.sessions.as_ref());
        }
        Ok(())
    }

    async fn reply(&self, req: &RequestId, reply: Reply) -> Result<()> {
        self.sidecar.request("reply", json!({ "requestId": req, "reply": reply })).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::sidecar::testing::fake_sidecar;
    use super::*;
    use crate::types::Block;
    use std::time::Duration;

    #[tokio::test]
    async fn a_subscriber_that_is_not_reading_holds_a_bounded_backlog_and_still_gets_every_close() {
        let subscribers: Subscribers = Arc::default();
        let (subscriber, mut stream) = Subscriber::new();
        subscribers.lock().unwrap().push(subscriber);
        let cancelled = |n: usize| AgentEvent::RequestCancelled { session_id: "s".into(), request_id: format!("r{n}") };
        for n in 0..SUBSCRIBER_BACKLOG * 3 {
            deliver(&subscribers, &[cancelled(n)], None);
        }
        let closed = AgentEvent::Closed { session_id: "s".into(), harness: Harness::ClaudeCode, reason: crate::lifecycle::CloseReason::SidecarExit, state: None, error: None, queue: Vec::new(), tasks: Vec::new(), decode_errors: Vec::new() };
        deliver(&subscribers, &[closed], None);
        assert_eq!(subscribers.lock().unwrap().len(), 1, "a reader that is merely slow stays subscribed");
        let mut read = Vec::new();
        while let Ok(Some(event)) = tokio::time::timeout(Duration::from_millis(20), stream.next()).await {
            read.push(event);
        }
        assert_eq!(read.len(), SUBSCRIBER_BACKLOG + 1, "the backlog and the close, nothing more");
        assert!(matches!(read.last(), Some(AgentEvent::Closed { .. })));
        // Once it has read, it gets everything again.
        deliver(&subscribers, &[cancelled(0)], None);
        assert!(matches!(stream.next().await, Some(AgentEvent::RequestCancelled { .. })));
    }

    fn adapter_with_fake() -> (ClaudeAdapter, super::super::sidecar::testing::FakePeer, tempfile::TempDir) {
        let (sidecar, peer) = fake_sidecar(|method, params| match method {
            "start" => Ok(json!({ "sessionId": "sess-1" })),
            "fork" => Ok(json!({ "sessionId": format!("{}-fork", params["sessionId"].as_str().unwrap()) })),
            "reply" if params["requestId"] == "gone" => Err("no pending request gone".into()),
            _ => Ok(json!({ "ok": true })),
        });
        let root = tempfile::tempdir().unwrap();
        (ClaudeAdapter::new(root.path().to_path_buf(), sidecar), peer, root)
    }

    async fn next(stream: &mut BoxStream<'static, AgentEvent>) -> AgentEvent {
        tokio::time::timeout(Duration::from_secs(5), stream.next()).await.expect("event in time").expect("stream open")
    }

    #[tokio::test]
    async fn drives_a_session_and_translates_events() {
        let (adapter, mut peer, root) = adapter_with_fake();
        let mut events = adapter.subscribe();
        let opts = StartOpts { model: Some("haiku".into()), permission_mode: Some(crate::types::PermissionMode::AcceptEdits), tools: Some(vec![]), additional_dirs: vec!["/work/other".into()], env: [("COCKPIT_WORK_ITEM_URL".to_owned(), "https://x/1".to_owned())].into(), context: Some("This session belongs to my project \"X\".".into()), ..Default::default() };
        let id = adapter.start(root.path(), "hi", opts).await.unwrap();
        assert_eq!(id, "sess-1");
        let start = peer.requests.recv().await.unwrap();
        assert_eq!(start["params"]["permissionMode"], "acceptEdits");
        assert_eq!(start["params"]["tools"], json!([]));
        assert_eq!(start["params"]["origin"], "app");
        assert_eq!(start["params"]["context"], "This session belongs to my project \"X\".");
        assert_eq!((&start["params"]["additionalDirectories"], &start["params"]["env"]), (&json!(["/work/other"]), &json!({"COCKPIT_WORK_ITEM_URL": "https://x/1"})));
        assert!(start["params"].get("agents").is_none(), "no subagents given, none sent");
        let scout = crate::profiles::types::AgentDefinition { description: "Use to search.".into(), prompt: "Search.".into(), disallowed_tools: vec!["Edit".into()], model: Some("haiku".into()), effort: None };
        adapter.start(root.path(), "hi", StartOpts { agents: Some([("scout".to_owned(), scout)].into()), ..Default::default() }).await.unwrap();
        let start = peer.requests.recv().await.unwrap();
        assert_eq!(start["params"]["agents"], json!({"scout": {"description": "Use to search.", "prompt": "Search.", "disallowedTools": ["Edit"], "model": "haiku"}}));

        peer.emit(json!({"type": "ready", "sessionId": ""}));
        peer.emit(json!({"type": "state", "sessionId": id, "state": "working"}));
        peer.emit(json!({"type": "message", "sessionId": id, "role": "assistant", "uuid": "m1", "message": {"content": [{"type": "text", "text": "ok"}, {"type": "tool_use", "id": "t", "name": "Read", "input": {"file_path": "/a"}}]}}));
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r1", "toolName": "Bash", "input": {"command": "ls"}, "title": "Claude wants to run ls", "canAlwaysAllow": true}));
        peer.emit(json!({"type": "question_asked", "sessionId": id, "requestId": "r2", "questions": [{"question": "Which db?", "header": "DB", "multiSelect": false, "options": [{"label": "SQLite", "description": "file"}, {"label": "Postgres", "description": "server"}]}]}));
        peer.emit(json!({"type": "finished", "sessionId": id, "ok": true, "result": "ok", "error": null}));

        assert_eq!(next(&mut events).await, AgentEvent::StateChanged { session_id: id.clone(), harness: Harness::ClaudeCode, state: SessionState::Working });
        let AgentEvent::Message { message, .. } = next(&mut events).await else { panic!() };
        assert_eq!(message.text(), "ok");
        assert!(matches!(&message.blocks[1], Block::ToolCall { name, input_summary, .. } if name == "Read" && input_summary == "/a"));
        let AgentEvent::PermissionRequested(p) = next(&mut events).await else { panic!() };
        assert_eq!((p.request_id.as_str(), p.tool_name.as_str(), p.can_always_allow), ("r1", "Bash", true));
        let AgentEvent::QuestionAsked(q) = next(&mut events).await else { panic!() };
        assert_eq!((q.questions[0].key.as_str(), q.questions[0].options.len(), q.questions[0].allow_custom), ("Which db?", 2, true));
        assert!(matches!(next(&mut events).await, AgentEvent::Finished { ok: true, .. }));

        adapter.reply(&"r1".to_string(), Reply::Allow { always: true, updated_input: None, session: false, mode: None, suggestions: None }).await.unwrap();
        let reply = loop {
            let request = peer.requests.recv().await.unwrap();
            if request["method"] == "reply" {
                break request;
            }
        };
        assert_eq!(reply["params"], json!({"requestId": "r1", "reply": {"type": "allow", "always": true, "updated_input": null}}));
        assert!(adapter.reply(&"gone".to_string(), Reply::Cancel).await.unwrap_err().to_string().contains("no pending request"));
        assert_eq!(adapter.fork(&id).await.unwrap(), "sess-1-fork");
    }

    #[tokio::test]
    async fn send_to_a_cold_session_passes_the_transcript_cwd() {
        let (adapter, mut peer, root) = adapter_with_fake();
        let adapter = adapter.with_reopen_params(Arc::new(|id| Ok(json!({ "additionalDirectories": ["/work/notes"], "for": id }).as_object().cloned().map(|mut m| { m.remove("for"); m }).unwrap())));
        let project = root.path().join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("old-1.jsonl"), "{\"type\":\"user\",\"cwd\":\"/work/app\",\"message\":{\"content\":\"hi\"}}\n").unwrap();
        adapter.send(&"old-1".to_string(), "continue").await.unwrap();
        assert_eq!(peer.requests.recv().await.unwrap()["params"], json!({"sessionId": "old-1", "text": "continue", "cwd": "/work/app", "additionalDirectories": ["/work/notes"]}));
        // Live now, and the cwd still goes along: the sidecar may have closed the idle session meanwhile.
        adapter.send(&"old-1".to_string(), "more").await.unwrap();
        assert_eq!(peer.requests.recv().await.unwrap()["params"]["cwd"], "/work/app");
        assert!(adapter.send(&"unknown".to_string(), "x").await.unwrap_err().to_string().contains("no Claude Code transcript"));
        assert_eq!(adapter.messages(&"old-1".to_string()).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn every_subscriber_sees_the_close_of_a_dead_sidecar() {
        let (adapter, mut peer, root) = adapter_with_fake();
        let (mut first, mut second) = (adapter.subscribe(), adapter.subscribe());
        let id = adapter.start(root.path(), "hi", StartOpts::default()).await.unwrap();
        peer.requests.recv().await.unwrap();
        peer.emit(json!({"type": "state", "sessionId": id, "state": "working"}));
        peer.emit(json!({"type": SIDECAR_EXITED, "sessionId": ""}));
        for stream in [&mut first, &mut second] {
            assert!(matches!(next(stream).await, AgentEvent::StateChanged { .. }));
            assert!(matches!(next(stream).await, AgentEvent::Closed { session_id, reason: crate::lifecycle::CloseReason::SidecarExit, .. } if session_id == id));
        }
        assert!(adapter.live_sessions().is_empty());
    }

    #[tokio::test]
    async fn stopping_a_session_the_sidecar_no_longer_hosts_closes_it() {
        let (sidecar, mut peer) = fake_sidecar(|method, _| match method {
            "start" => Ok(json!({ "sessionId": "sess-1" })),
            "interrupt" => Ok(json!({ "interrupted": false })),
            _ => Ok(json!({ "ok": true })),
        });
        let root = tempfile::tempdir().unwrap();
        let adapter = ClaudeAdapter::new(root.path().to_path_buf(), sidecar);
        let mut events = adapter.subscribe();
        let id = adapter.start(root.path(), "hi", StartOpts::default()).await.unwrap();
        peer.requests.recv().await.unwrap();
        adapter.interrupt(&id).await.unwrap();
        assert!(matches!(next(&mut events).await, AgentEvent::Closed { session_id, reason: crate::lifecycle::CloseReason::Lost, .. } if session_id == id));
        assert!(adapter.live_sessions().is_empty());
    }

    #[test]
    fn a_dead_sidecar_closes_its_live_sessions() {
        let live = Mutex::new(HashSet::from(["s1".to_string()]));
        let events = translate(&json!({"type": SIDECAR_EXITED, "sessionId": ""}), &live);
        assert!(matches!(&events[..], [AgentEvent::Closed { session_id, reason: crate::lifecycle::CloseReason::SidecarExit, state: None, .. }] if session_id == "s1"));
        assert!(live.lock().unwrap().is_empty());
        assert!(translate(&json!({"type": "something_new", "sessionId": "s1"}), &live).is_empty());
    }

    #[test]
    fn a_failed_turn_and_a_closed_process_carry_their_typed_detail() {
        let live = Mutex::new(HashSet::from(["s1".to_string()]));
        let finished = translate(&json!({"type": "finished", "sessionId": "s1", "ok": false, "result": null, "error": "rate limited",
            "failure": {"subtype": "error_during_execution", "terminalReason": "api_error", "apiErrorStatus": 429, "assistantError": "rate_limit", "rateLimited": true, "rateLimitResetsAt": 1796742000u64, "interrupted": false}}), &live);
        let [AgentEvent::Finished { failure: Some(f), .. }] = finished.as_slice() else { panic!("{finished:?}") };
        assert_eq!((f.api_error_status, f.assistant_error(), f.rate_limit_resets_at), (Some(429), Some(crate::lifecycle::AssistantError::RateLimit), Some(1796742000)));
        let closed = translate(&json!({"type": "closed", "sessionId": "s1", "reason": "shutdown", "state": "background", "busy": false, "error": null,
            "queue": [{"id": "q1", "text": "also lint", "attachments": 0, "queued_at": "t"}],
            "tasks": [{"task_id": "b1", "description": "make ci-local", "task_type": "local_bash", "parent_task_id": null, "started_at": "2026-12-08T10:00:00Z"}], "pending": []}), &live);
        let [AgentEvent::Closed { reason, state, queue, tasks, .. }] = closed.as_slice() else { panic!("{closed:?}") };
        assert_eq!((*reason, *state, queue.len(), tasks[0].description.as_str()), (crate::lifecycle::CloseReason::Shutdown, Some(SessionState::Background), 1, "make ci-local"));
        assert!(live.lock().unwrap().is_empty(), "a closed session is no longer live here");
    }

    #[test]
    fn live_sdk_and_subagent_events_are_translated() {
        let live = Mutex::default();
        let one = |raw: Value| {
            let mut events = translate(&raw, &live);
            assert_eq!(events.len(), 1, "{events:?}");
            events.remove(0)
        };
        // Shaped by the sidecar, and an SDK message passed on as it came.
        assert!(matches!(one(json!({"type": "live", "sessionId": "s1", "event": {"kind": "delta", "message_id": "msg_1", "index": 0, "block": "text", "text": "Hel", "parent_tool_use_id": null}})), AgentEvent::Live { event: LiveEvent::Delta { text, .. }, .. } if text == "Hel"));
        assert!(matches!(one(json!({"type": "sdk", "sessionId": "s1", "sdkType": "system/api_retry", "payload": {"attempt": 3, "max_retries": 10, "retry_delay_ms": 8000, "error_status": 529, "error": "overloaded"}})), AgentEvent::Live { event: LiveEvent::ApiRetry { attempt: 3, error_status: Some(529), .. }, .. }));
        assert!(matches!(one(json!({"type": "sdk", "sessionId": "s1", "sdkType": "never_seen", "payload": {"a": 1}})), AgentEvent::Live { event: LiveEvent::Other { sdk_type, .. }, .. } if sdk_type == "never_seen"));
        assert!(translate(&json!({"type": "sdk", "sessionId": "s1", "sdkType": "system/files_persisted", "payload": {}}), &live).is_empty());

        // A subagent's message is not part of the main conversation; a tool result keeps its structured output.
        let AgentEvent::Live { event: LiveEvent::SubagentMessage { parent_tool_use_id, subagent_type, message, .. }, .. } =
            one(json!({"type": "message", "sessionId": "s1", "role": "assistant", "uuid": "m9", "parentToolUseId": "toolu_agent", "subagentType": "Explore", "message": {"content": [{"type": "text", "text": "Looking."}]}}))
        else {
            panic!()
        };
        assert_eq!((parent_tool_use_id.as_str(), subagent_type.as_deref(), message.text().as_str()), ("toolu_agent", Some("Explore"), "Looking."));
        let AgentEvent::Message { message, .. } = one(json!({"type": "message", "sessionId": "s1", "role": "user", "uuid": "m2", "parentToolUseId": null, "toolUseResult": {"filePath": "/a", "oldString": "x", "newString": "y", "originalFile": "x", "structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": ["-x", "+y"]}]}, "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "updated"}]}})) else { panic!() };
        assert!(matches!(&message.blocks[0], Block::ToolResult { detail: Some(crate::types::ToolDetail::FileChange { hunks, .. }), .. } if hunks[0].lines == ["-x", "+y"]));

        // A plan asking for approval, and a permission that says what "always allow" would save and who asks.
        let AgentEvent::PermissionRequested(plan) = one(json!({"type": "permission_requested", "sessionId": "s1", "requestId": "r1", "requestKind": "plan", "plan": "# Plan\n1. Edit", "planFilePath": "/p.md", "toolName": "ExitPlanMode", "input": {"plan": "# Plan\n1. Edit"}, "toolUseId": "t5"})) else { panic!() };
        assert_eq!((plan.kind, plan.plan.as_deref(), plan.tool_use_id.as_deref()), (PermissionKind::Plan, Some("# Plan\n1. Edit"), Some("t5")));
        let AgentEvent::PermissionRequested(bash) = one(json!({"type": "permission_requested", "sessionId": "s1", "requestId": "r2", "toolName": "Bash", "input": {"command": "npm test"}, "agentId": "agent-7", "blockedPath": "/etc", "canAlwaysAllow": true,
            "suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "npm test:*"}], "behavior": "allow", "destination": "localSettings"}, {"type": "setMode", "mode": "acceptEdits", "destination": "session"}]})) else { panic!() };
        assert_eq!((bash.kind, bash.agent_id.as_deref(), bash.blocked_path.as_deref()), (PermissionKind::Tool, Some("agent-7"), Some("/etc")));
        assert_eq!(bash.suggestions.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Always allow Bash(npm test:*) in this project (just you)", "Switch to accept edits for this session"]);
        assert_eq!(serde_json::to_value(Reply::Allow { always: false, updated_input: None, session: false, mode: Some(PermissionMode::AcceptEdits), suggestions: Some(vec![0]) }).unwrap(), json!({"type": "allow", "always": false, "updated_input": null, "mode": "accept_edits", "suggestions": [0]}));
    }

    #[test]
    fn after_lost_events_the_hosted_states_are_read_again_and_vanished_sessions_closed() {
        let live = Mutex::new(HashSet::from(["s1".to_string(), "gone".to_string()]));
        let hosted = [json!({"sessionId": "s1", "state": "working", "tasks": [{"task_id": "b1", "description": "make ci-local", "task_type": "local_bash", "parent_task_id": null, "started_at": "t"}],
            "call": {"tool_use_id": "t1", "tool": "Bash", "input": {"command": "gh run watch"}, "started_at_ms": 1_800_000_000_000_i64}})];
        let events = resync_events(&hosted, &live);
        assert!(matches!(&events[0], AgentEvent::StateChanged { session_id, state: SessionState::Working, .. } if session_id == "s1"));
        assert!(matches!(&events[1], AgentEvent::Live { event: LiveEvent::TasksRunning { tasks }, .. } if tasks.len() == 1));
        assert!(matches!(&events[2], AgentEvent::Live { event: LiveEvent::ToolRunning { call: Some(call) }, .. } if call.tool_use_id == "t1"));
        assert!(matches!(&events[3], AgentEvent::Closed { session_id, reason: crate::lifecycle::CloseReason::Lost, .. } if session_id == "gone"));
        assert_eq!(*live.lock().unwrap(), HashSet::from(["s1".to_string()]));
    }

    #[test]
    fn a_rewound_session_is_live_again_after_its_close() {
        let live = Mutex::new(HashSet::from(["s1".to_string()]));
        translate(&json!({"type": "closed", "sessionId": "s1", "reason": "rewind", "state": "idle", "queue": [], "tasks": [], "pending": []}), &live);
        assert!(live.lock().unwrap().is_empty());
        translate(&json!({"type": "state", "sessionId": "s1", "state": "idle"}), &live);
        assert!(live.lock().unwrap().contains("s1"));
    }

    #[test]
    fn what_a_close_or_a_failure_says_that_cannot_be_read_is_reported_not_dropped() {
        let live = Mutex::new(HashSet::from(["s1".to_string()]));
        let closed = translate(&json!({"type": "closed", "sessionId": "s1", "reason": "cap", "state": "idle", "queue": [{"id": 1}], "tasks": "none", "pending": []}), &live);
        let [AgentEvent::Closed { reason, queue, decode_errors, .. }] = closed.as_slice() else { panic!("{closed:?}") };
        assert_eq!((*reason, queue.len(), decode_errors.len()), (crate::lifecycle::CloseReason::Cap, 0, 2), "{decode_errors:?}");
        // A reason from a newer sidecar still means the process is gone.
        let unknown = translate(&json!({"type": "closed", "sessionId": "s1", "reason": "teleported", "queue": [], "tasks": []}), &live);
        let [AgentEvent::Closed { reason, decode_errors, .. }] = unknown.as_slice() else { panic!("{unknown:?}") };
        assert_eq!(*reason, crate::lifecycle::CloseReason::Lost);
        assert!(decode_errors[0].contains("teleported"), "{decode_errors:?}");
        let finished = translate(&json!({"type": "finished", "sessionId": "s1", "ok": false, "failure": {"apiErrorStatus": "not a number"}}), &live);
        assert!(matches!(finished.as_slice(), [AgentEvent::Finished { failure: None, decode_errors, .. }] if decode_errors.len() == 1));
    }

    #[test]
    fn a_hibernated_session_is_no_longer_live() {
        let live = Mutex::new(HashSet::from(["s1".to_string(), "s2".to_string()]));
        let events = translate(&json!({"type": "closed", "sessionId": "s1", "reason": "cap", "state": "idle", "queue": [], "tasks": [], "pending": []}), &live);
        assert!(matches!(&events[..], [AgentEvent::Closed { reason: crate::lifecycle::CloseReason::Cap, .. }]));
        assert_eq!(*live.lock().unwrap(), HashSet::from(["s2".to_string()]));
    }

    #[tokio::test]
    async fn the_cap_reaches_a_running_sidecar_and_never_starts_one() {
        let (sidecar, mut peer) = fake_sidecar(|method, _| Ok(if method == "ping" { json!({ "ok": true, "live": 2 }) } else { json!({ "ok": true }) }));
        let adapter = ClaudeAdapter::new(std::env::temp_dir(), sidecar);
        adapter.set_max_live(3).await.unwrap();
        let limits = peer.requests.recv().await.unwrap();
        assert_eq!((limits["method"].as_str(), limits["params"]["maxLive"].as_u64()), (Some("limits"), Some(3)));
        assert_eq!(adapter.live_count().await, Some(2));
        let idle = ClaudeAdapter::new(std::env::temp_dir(), Sidecar::lazy());
        idle.set_max_live(3).await.unwrap();
        assert_eq!(idle.live_count().await, None);
        assert!(!idle.sidecar.is_running().await);
    }

    #[test]
    fn init_usage_and_compaction_events_are_translated() {
        let live = Mutex::default();
        let init = translate(&json!({"type": "init", "sessionId": "s1", "model": "claude-haiku-4-5", "permissionMode": "acceptEdits", "claudeCodeVersion": "2.1.0", "effort": null, "tools": ["Read", "Bash"], "mcpServers": [{"name": "cockpit", "status": "connected"}, {"status": "nameless"}], "skills": ["learn"], "slashCommands": ["compact"], "agents": ["Explore"]}), &live);
        let [AgentEvent::Init(info)] = init.as_slice() else { panic!("{init:?}") };
        assert_eq!((info.model.as_deref(), info.permission_mode, info.tools.len(), info.skills.as_slice()), (Some("claude-haiku-4-5"), Some(PermissionMode::AcceptEdits), 2, ["learn".to_owned()].as_slice()));
        assert_eq!(info.mcp_servers, [InitMcpServer { name: "cockpit".into(), status: "connected".into() }]);
        // A mode this build does not know reads as unknown, not as an error.
        assert!(matches!(translate(&json!({"type": "init", "sessionId": "s1", "permissionMode": "brandNew"}), &live).as_slice(), [AgentEvent::Init(i)] if i.permission_mode.is_none()));
        let usage = translate(&json!({"type": "usage", "sessionId": "s1", "kind": "turn", "usage": {"input_tokens": 2, "output_tokens": 9, "cache_read_input_tokens": 50, "cache_creation_input_tokens": 7}, "model": "claude-a", "contextTokens": 34000, "contextWindow": 200000, "costUsd": 0.5, "durationMs": 900}), &live);
        let [AgentEvent::Usage(u)] = usage.as_slice() else { panic!("{usage:?}") };
        assert_eq!((u.kind, u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens, u.cost_usd, u.duration_ms, u.context_tokens, u.context_window), (Some(UsageKind::Turn), 2, 9, 50, 7, Some(0.5), Some(900), Some(34000), Some(200000)));
        assert!(u.models.is_empty());
        // Each model's share of the turn, as measure.ts sends it.
        let share = json!({"model": "claude-a", "input_tokens": 2, "output_tokens": 9, "cache_read_tokens": 50, "cache_write_tokens": 7, "cost_usd": 0.01, "timed_output_tokens": 9, "generation_ms": 300});
        let usage = translate(&json!({"type": "usage", "sessionId": "s1", "kind": "turn", "models": [share]}), &live);
        let [AgentEvent::Usage(u)] = usage.as_slice() else { panic!("{usage:?}") };
        assert_eq!((u.models[0].model.as_str(), u.models[0].cost_usd, u.models[0].generation_ms), ("claude-a", Some(0.01), Some(300)));
        // Where the turn's time went, as the sidecar sends it (measure.ts `ToolClock`).
        let call = json!({"tool_use_id": "t1", "tool": "Bash", "input": {"command": "make"}, "started_at_ms": 1_800_000_000_000_i64, "ms": 4000, "subagent": false, "background": false, "is_error": null, "finished": false});
        let usage = translate(&json!({"type": "usage", "sessionId": "s1", "kind": "turn", "durationMs": 9000, "durationApiMs": 3000, "numTurns": 4, "interrupted": true, "tools": [call]}), &live);
        let [AgentEvent::Usage(u)] = usage.as_slice() else { panic!("{usage:?}") };
        assert_eq!((u.duration_ms, u.duration_api_ms, u.num_turns, u.interrupted), (Some(9000), Some(3000), Some(4), true));
        assert_eq!((u.tools[0].tool.as_str(), u.tools[0].ms, u.tools[0].is_error, u.tools[0].finished), ("Bash", 4000, None, false));
        let usage = translate(&json!({"type": "usage", "sessionId": "s1", "kind": "turn", "tools": [{"tool": 3}]}), &live);
        let [AgentEvent::Usage(u)] = usage.as_slice() else { panic!("{usage:?}") };
        assert!(u.tools.is_empty() && u.decode_errors.len() == 1 && u.decode_errors[0].contains("tool timings"), "{:?}", u.decode_errors);
        assert_eq!(translate(&json!({"type": "compacted", "sessionId": "s1", "trigger": "auto", "preTokens": 150000, "postTokens": null}), &live), [AgentEvent::Compacted { session_id: "s1".into(), trigger: Some("auto".into()), pre_tokens: Some(150000), post_tokens: None }]);
    }
}
