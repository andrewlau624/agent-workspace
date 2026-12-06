//! `AgentService`: the facade the Tauri app (and the CLI) calls. It routes each call to the right
//! adapter, and its bridge turns adapter events into session state and inbox items, and answered
//! inbox items back into replies.
use crate::adapter::AgentAdapter;
use crate::claude::transcript::FollowFrom;
use crate::claude::ClaudeAdapter;
use crate::opencode::OpenCodeAdapter;
use crate::types::{AgentEvent, Message, PermissionRequest, QuestionRequest, Reply, RequestId, SessionId, SessionSummary, StartOpts};
use anyhow::{Context, Result};
use cockpit_core::inbox::{InboxService, NewInboxItem};
use cockpit_core::sessions::{SessionSeen, SessionService};
use cockpit_core::types::{Harness, InboxKind, InboxState, SessionOrigin, SessionState};
use cockpit_core::Db;
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `payload.source` of inbox items created from adapter events.
pub const ADAPTER_SOURCE: &str = "adapter";
const ANSWER_POLL: Duration = Duration::from_millis(400);

/// A permission/question an adapter is holding open, keyed by its inbox item.
#[derive(Debug, Clone)]
struct PendingRequest {
    harness: Harness,
    request_id: RequestId,
}

pub struct AgentService {
    db: Db,
    adapters: HashMap<Harness, Arc<dyn AgentAdapter>>,
    /// Kept besides `adapters` for the transcript tail, which only Claude Code has.
    claude: Option<Arc<ClaudeAdapter>>,
    /// inbox item id → the adapter request it answers.
    pending: Mutex<HashMap<String, PendingRequest>>,
}

impl AgentService {
    pub fn new(db: Db, claude: Option<Arc<ClaudeAdapter>>, others: Vec<Arc<dyn AgentAdapter>>) -> Self {
        let mut adapters: HashMap<Harness, Arc<dyn AgentAdapter>> = others.into_iter().map(|a| (a.harness(), a)).collect();
        if let Some(c) = &claude {
            adapters.insert(Harness::ClaudeCode, c.clone());
        }
        AgentService { db, adapters, claude, pending: Mutex::default() }
    }

    /// Claude Code (`~/.claude/projects` + the sidecar, started on first drive call) and the shared OpenCode server.
    pub fn discover(db: Db) -> Result<Self> {
        let opencode: Arc<dyn AgentAdapter> = Arc::new(OpenCodeAdapter::discover()?);
        Ok(Self::new(db, Some(Arc::new(ClaudeAdapter::discover())), vec![opencode]))
    }

    fn adapter(&self, harness: Harness) -> Result<&Arc<dyn AgentAdapter>> {
        self.adapters.get(&harness).with_context(|| format!("no adapter for {harness}"))
    }

    /// The harness a session belongs to: its row if there is one, else by id shape (OpenCode ids are `ses_...`).
    pub fn harness_of(&self, id: &str) -> Result<Harness> {
        if let Some(session) = SessionService::new(&self.db).get(id)? {
            return Ok(session.harness);
        }
        Ok(if id.starts_with("ses_") { Harness::Opencode } else { Harness::ClaudeCode })
    }

    /// Sessions of one harness, or of all of them, most recently updated first.
    /// With `harness = None` an unreachable harness (OpenCode server not running) is left out.
    pub async fn list_sessions(&self, harness: Option<Harness>, dir: Option<&Path>) -> Result<Vec<SessionSummary>> {
        let mut all = Vec::new();
        match harness {
            Some(h) => all = self.adapter(h)?.list_sessions(dir).await?,
            None => {
                for adapter in self.adapters.values() {
                    if let Ok(sessions) = adapter.list_sessions(dir).await {
                        all.extend(sessions);
                    }
                }
            }
        }
        all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        Ok(all)
    }

    pub async fn messages(&self, id: &str) -> Result<Vec<Message>> {
        self.adapter(self.harness_of(id)?)?.messages(&id.to_owned()).await
    }

    /// New messages of a Claude Code session as its transcript grows, including sessions running in a terminal.
    pub fn follow(&self, id: &str, from: FollowFrom) -> Result<BoxStream<'static, Message>> {
        anyhow::ensure!(self.harness_of(id)? == Harness::ClaudeCode, "follow reads Claude Code transcripts; use subscribe() for OpenCode");
        self.claude.as_ref().context("no Claude Code adapter")?.follow(id, from)
    }

    /// What the user first asked a Claude Code session, for naming one that has no title. `None` for other harnesses.
    pub fn first_prompt(&self, id: &str) -> Result<Option<String>> {
        match (&self.claude, self.harness_of(id)?) {
            (Some(claude), Harness::ClaudeCode) => claude.first_prompt(id),
            _ => Ok(None),
        }
    }

    /// Live events from every adapter. Must be called inside a tokio runtime.
    pub fn subscribe(&self) -> BoxStream<'static, AgentEvent> {
        futures::stream::select_all(self.adapters.values().map(|a| a.subscribe())).boxed()
    }

    pub async fn start(&self, harness: Harness, dir: &Path, prompt: &str, opts: StartOpts) -> Result<SessionId> {
        let origin = opts.origin.unwrap_or(SessionOrigin::App);
        let model = opts.model.clone();
        let id = self.adapter(harness)?.start(dir, prompt, opts).await?;
        let cwd = dir.to_string_lossy();
        let sessions = SessionService::new(&self.db);
        sessions.seen(&SessionSeen { id: &id, harness, origin, state: SessionState::Working, cwd: Some(&cwd), transcript_path: None })?;
        if let Some(model) = model {
            sessions.set_field(&id, "model", Some(&model))?;
        }
        Ok(id)
    }

    pub async fn send(&self, id: &str, text: &str) -> Result<()> {
        self.adapter(self.harness_of(id)?)?.send(&id.to_owned(), text).await
    }

    pub async fn resume(&self, id: &str) -> Result<()> {
        self.adapter(self.harness_of(id)?)?.resume(&id.to_owned()).await
    }

    pub async fn fork(&self, id: &str) -> Result<SessionId> {
        self.adapter(self.harness_of(id)?)?.fork(&id.to_owned()).await
    }

    pub async fn interrupt(&self, id: &str) -> Result<()> {
        self.adapter(self.harness_of(id)?)?.interrupt(&id.to_owned()).await
    }

    /// Answers a pending permission/question directly (the inbox path is `answer_inbox`).
    pub async fn reply(&self, harness: Harness, request_id: &str, reply: Reply) -> Result<()> {
        self.adapter(harness)?.reply(&request_id.to_owned(), reply).await
    }

    /// Answers an inbox item and, when it stands for a pending adapter request, forwards the reply now.
    pub async fn answer_inbox(&self, item_id: &str, answer: &Value) -> Result<()> {
        if self.pending.lock().unwrap().contains_key(item_id) {
            Reply::from_answer(answer)?; // reject a malformed answer before it closes the item
        }
        InboxService::new(&self.db).answer(item_id, answer)?;
        self.deliver(item_id).await
    }

    /// Applies one adapter event to the database. Public so the app can drive it from its own event loop.
    pub fn apply(&self, event: &AgentEvent) -> Result<()> {
        match event {
            AgentEvent::StateChanged { session_id, harness, state } => {
                // `seen` never overwrites the origin of a session that already has a row.
                SessionService::new(&self.db).seen(&SessionSeen { id: session_id, harness: *harness, origin: SessionOrigin::App, state: *state, cwd: None, transcript_path: None })
            }
            AgentEvent::PermissionRequested(p) => self.permission_item(p),
            AgentEvent::QuestionAsked(q) => self.question_item(q),
            AgentEvent::RequestCancelled { request_id, .. } => {
                let item = self.pending.lock().unwrap().iter().find(|(_, p)| &p.request_id == request_id).map(|(id, _)| id.clone());
                if let Some(item_id) = item {
                    self.pending.lock().unwrap().remove(&item_id);
                    let _ = InboxService::new(&self.db).dismiss(&item_id); // already answered: fine
                }
                Ok(())
            }
            AgentEvent::Message { .. } | AgentEvent::Finished { .. } => Ok(()),
        }
    }

    fn permission_item(&self, p: &PermissionRequest) -> Result<()> {
        let summary = crate::claude::transcript::summarize_input(&p.tool_name, &p.input);
        let id = InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Permission,
            session_id: Some(p.session_id.clone()),
            work_item_id: None,
            title: p.title.clone().unwrap_or_else(|| format!("Allow {}?", p.tool_name)),
            body: p.description.clone().filter(|d| !d.is_empty()).unwrap_or(summary),
            payload: json!({
                "source": ADAPTER_SOURCE, "harness": p.harness, "request_id": p.request_id, "tool_name": p.tool_name,
                "input": p.input, "can_always_allow": p.can_always_allow, "answerable": true,
            }),
        })?;
        self.pending.lock().unwrap().insert(id, PendingRequest { harness: p.harness, request_id: p.request_id.clone() });
        Ok(())
    }

    fn question_item(&self, q: &QuestionRequest) -> Result<()> {
        let first = q.questions.first().map(|x| x.question.clone());
        let id = InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Question,
            session_id: Some(q.session_id.clone()),
            work_item_id: None,
            title: q.title.clone().or(first).unwrap_or_else(|| "The agent has a question".into()),
            body: q.questions.iter().map(|x| x.question.as_str()).collect::<Vec<_>>().join("\n"),
            // The schema superset (spec Risks): normalized `questions` plus the harness's `raw` shape.
            payload: json!({ "source": ADAPTER_SOURCE, "harness": q.harness, "request_id": q.request_id, "questions": q.questions, "raw": q.raw, "answerable": true }),
        })?;
        self.pending.lock().unwrap().insert(id, PendingRequest { harness: q.harness, request_id: q.request_id.clone() });
        Ok(())
    }

    /// If the inbox item behind a pending request was closed, sends the matching reply to its adapter.
    async fn deliver(&self, item_id: &str) -> Result<()> {
        let Some(request) = self.pending.lock().unwrap().get(item_id).cloned() else { return Ok(()) };
        let reply = match InboxService::new(&self.db).get(item_id)? {
            Some(item) if item.state == InboxState::Open => return Ok(()),
            Some(item) if item.state == InboxState::Answered => match Reply::from_answer(item.answer.as_ref().unwrap_or(&Value::Null)) {
                Ok(reply) => reply,
                // An answer written by another process in a shape we cannot use must not leave the agent hanging.
                Err(e) => {
                    self.db.log_error("agents.inbox_answer", &format!("{e:#}"));
                    Reply::Deny { message: Some(format!("The answer from Agent Cockpit could not be read: {e}")), interrupt: false }
                }
            },
            _ => Reply::Cancel, // dismissed or deleted
        };
        self.pending.lock().unwrap().remove(item_id);
        self.adapter(request.harness)?.reply(&request.request_id, reply).await
    }

    /// Runs until the service is dropped: adapter events → session rows and inbox items, and inbox
    /// items answered anywhere (app, CLI, notification action) → replies to the waiting agent.
    pub fn spawn_bridge(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let mut events = self.subscribe();
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(ANSWER_POLL);
            loop {
                tokio::select! {
                    event = events.next() => {
                        let (Some(event), Some(service)) = (event, weak.upgrade()) else { return };
                        if let Err(e) = service.apply(&event) {
                            service.db.log_error("agents.bridge.apply", &format!("{e:#}"));
                        }
                    }
                    _ = tick.tick() => {
                        let Some(service) = weak.upgrade() else { return };
                        let waiting: Vec<String> = service.pending.lock().unwrap().keys().cloned().collect();
                        for item_id in waiting {
                            if let Err(e) = service.deliver(&item_id).await {
                                service.db.log_error("agents.bridge.reply", &format!("{e:#}"));
                            }
                        }
                    }
                }
            }
        })
    }

    pub async fn shutdown(&self) {
        if let Some(claude) = &self.claude {
            claude.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::sidecar::testing::{fake_sidecar, FakePeer};

    fn service() -> (Arc<AgentService>, FakePeer, tempfile::TempDir, Db) {
        let (sidecar, peer) = fake_sidecar(|method, _| match method {
            "start" => Ok(json!({ "sessionId": "sess-1" })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let claude = Arc::new(ClaudeAdapter::new(dir.path().join("projects"), sidecar));
        (Arc::new(AgentService::new(db.clone(), Some(claude), vec![])), peer, dir, db)
    }

    async fn wait_for<T>(mut probe: impl FnMut() -> Option<T>) -> T {
        for _ in 0..200 {
            if let Some(found) = probe() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("condition not met in time");
    }

    async fn next_reply(peer: &mut FakePeer) -> Value {
        loop {
            let request = tokio::time::timeout(Duration::from_secs(5), peer.requests.recv()).await.unwrap().unwrap();
            if request["method"] == "reply" {
                return request["params"].clone();
            }
        }
    }

    #[tokio::test]
    async fn events_become_inbox_items_and_answers_become_replies() {
        let (service, mut peer, dir, db) = service();
        let _bridge = service.spawn_bridge();
        let inbox = InboxService::new(&db);
        let id = service.start(Harness::ClaudeCode, dir.path(), "hi", StartOpts { model: Some("haiku".into()), ..Default::default() }).await.unwrap();
        let row = SessionService::new(&db).get(&id).unwrap().unwrap();
        assert_eq!((row.origin, row.state, row.model.as_deref()), (SessionOrigin::App, SessionState::Working, Some("haiku")));
        assert_eq!(service.harness_of(&id).unwrap(), Harness::ClaudeCode);
        assert_eq!(service.harness_of("ses_abc").unwrap(), Harness::Opencode);

        // Permission: answered by another process straight in the database (what `cockpit inbox answer` does).
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r1", "toolName": "Bash", "input": {"command": "ls"}, "canAlwaysAllow": true}));
        let item = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        assert_eq!((item.title.as_str(), item.body.as_str(), item.payload["request_id"].as_str()), ("Allow Bash?", "ls", Some("r1")));
        inbox.answer(&item.id, &json!({"type": "allow", "always": true})).unwrap();
        assert_eq!(next_reply(&mut peer).await, json!({"requestId": "r1", "reply": {"type": "allow", "always": true, "updated_input": null}}));

        // Question: answered through the service, with the normalized schema in the payload.
        peer.emit(json!({"type": "question_asked", "sessionId": id, "requestId": "r2", "questions": [{"question": "Which db?", "header": "DB", "multiSelect": false, "options": [{"label": "SQLite", "description": "file"}]}]}));
        let question = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Question)).unwrap().pop()).await;
        assert_eq!(question.payload["questions"][0]["options"][0]["label"], "SQLite");
        assert!(service.answer_inbox(&question.id, &json!({"choice": "SQLite"})).await.is_err(), "a malformed answer is refused and the item stays open");
        service.answer_inbox(&question.id, &json!({"type": "answers", "answers": {"Which db?": "SQLite"}})).await.unwrap();
        assert_eq!(next_reply(&mut peer).await["reply"], json!({"type": "answers", "answers": {"Which db?": "SQLite"}}));

        // Dismissed → cancel. Unreadable answer → deny, so the agent never hangs.
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r3", "toolName": "Edit", "input": {}}));
        let third = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        inbox.dismiss(&third.id).unwrap();
        assert_eq!(next_reply(&mut peer).await["reply"], json!({"type": "cancel"}));
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r4", "toolName": "Edit", "input": {}}));
        let fourth = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        inbox.answer(&fourth.id, &json!("yes please")).unwrap();
        assert_eq!(next_reply(&mut peer).await["reply"]["type"], "deny");

        // Withdrawn by the harness → the item is dismissed. State events update the session row.
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r5", "toolName": "Edit", "input": {}}));
        let fifth = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        peer.emit(json!({"type": "request_cancelled", "sessionId": id, "requestId": "r5"}));
        wait_for(|| (inbox.get(&fifth.id).unwrap().unwrap().state == InboxState::Dismissed).then_some(())).await;
        peer.emit(json!({"type": "state", "sessionId": id, "state": "idle"}));
        wait_for(|| (SessionService::new(&db).get(&id).unwrap().unwrap().state == SessionState::Idle).then_some(())).await;
    }
}
