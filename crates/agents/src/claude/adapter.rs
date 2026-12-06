//! Claude Code adapter: observes every session through its transcript, drives app sessions through the sidecar.
use super::sidecar::{Sidecar, SIDECAR_EXITED};
use super::transcript::{self, FollowFrom};
use crate::adapter::AgentAdapter;
use crate::types::{
    AgentEvent, Message, PermissionRequest, Question, QuestionOption, QuestionRequest, Reply, RequestId, Role, SessionId, SessionSummary, StartOpts,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use cockpit_core::types::{Harness, SessionState};
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio_stream::wrappers::BroadcastStream;

pub struct ClaudeAdapter {
    projects_root: PathBuf,
    sidecar: Arc<Sidecar>,
    /// Sessions the sidecar has open, so they can be failed if it dies.
    live: Arc<Mutex<HashSet<SessionId>>>,
}

impl ClaudeAdapter {
    pub fn new(projects_root: PathBuf, sidecar: Sidecar) -> Self {
        ClaudeAdapter { projects_root, sidecar: Arc::new(sidecar), live: Arc::default() }
    }

    /// `~/.claude/projects` and the sidecar found on first use (a missing sidecar only fails drive calls).
    pub fn discover() -> Self {
        Self::new(transcript::default_projects_root(), Sidecar::lazy())
    }

    pub fn projects_root(&self) -> &Path {
        &self.projects_root
    }

    pub fn transcript_path(&self, id: &str) -> Result<PathBuf> {
        transcript::find_transcript(&self.projects_root, id)?.with_context(|| format!("no Claude Code transcript for session {id} under {}", self.projects_root.display()))
    }

    /// New messages as the transcript file grows: the live view for sessions the app does not drive.
    pub fn follow(&self, id: &str, from: FollowFrom) -> Result<BoxStream<'static, Message>> {
        Ok(transcript::follow(self.transcript_path(id)?, from).boxed())
    }

    /// What the user first asked the session; `None` while it has no transcript or no prompt yet.
    pub fn first_prompt(&self, id: &str) -> Result<Option<String>> {
        match transcript::find_transcript(&self.projects_root, id)? {
            Some(path) => transcript::first_prompt(&path),
            None => Ok(None),
        }
    }

    /// The working directory recorded in the session's transcript; the sidecar needs it to reopen the session.
    fn session_cwd(&self, id: &str) -> Result<String> {
        transcript::session_cwd(&self.transcript_path(id)?)?.with_context(|| format!("transcript for {id} records no cwd"))
    }

    /// Stops the sidecar. Its sessions stay as they are on disk (resumable); they are not failed.
    pub async fn shutdown(&self) {
        self.live.lock().unwrap().clear();
        self.sidecar.shutdown().await;
    }
}

/// Sidecar event params → the app's event. `None` for events the app does not need (`ready`, `init`).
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
            let blocks = transcript::normalize_content(raw.pointer("/message/content").unwrap_or(&Value::Null));
            if blocks.is_empty() {
                return Vec::new();
            }
            vec![AgentEvent::Message {
                session_id: session_id.clone(),
                message: Message { id: text("uuid"), session_id, role, blocks, timestamp: Some(cockpit_core::now()) },
            }]
        }
        "state" => {
            let Some(state) = text("state").and_then(|s| s.parse::<SessionState>().ok()) else { return Vec::new() };
            if matches!(state, SessionState::Done | SessionState::Failed) {
                live.lock().unwrap().remove(&session_id);
            }
            vec![AgentEvent::StateChanged { session_id, harness, state }]
        }
        "permission_requested" => vec![AgentEvent::PermissionRequested(PermissionRequest {
            request_id: text("requestId").unwrap_or_default(),
            session_id,
            harness,
            tool_name: text("toolName").unwrap_or_default(),
            input: raw.get("input").cloned().unwrap_or(Value::Null),
            title: text("title"),
            description: text("description").or_else(|| text("decisionReason")),
            can_always_allow: raw.get("canAlwaysAllow").and_then(Value::as_bool).unwrap_or(false),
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
        "finished" => vec![AgentEvent::Finished {
            session_id,
            harness,
            ok: raw.get("ok").and_then(Value::as_bool).unwrap_or(false),
            result: text("result"),
            error: text("error"),
        }],
        SIDECAR_EXITED => {
            // Every session the dead process was hosting is over as far as the app can tell.
            let orphaned: Vec<SessionId> = live.lock().unwrap().drain().collect();
            orphaned
                .into_iter()
                .flat_map(|session_id| {
                    [
                        AgentEvent::Finished { session_id: session_id.clone(), harness, ok: false, result: None, error: Some("the Claude sidecar exited".into()) },
                        AgentEvent::StateChanged { session_id, harness, state: SessionState::Failed },
                    ]
                })
                .collect()
        }
        _ => Vec::new(),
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

    async fn list_sessions(&self, dir: Option<&Path>) -> Result<Vec<SessionSummary>> {
        let (root, dir) = (self.projects_root.clone(), dir.map(Path::to_path_buf));
        tokio::task::spawn_blocking(move || transcript::list_sessions(&root, dir.as_deref())).await?
    }

    async fn messages(&self, id: &SessionId) -> Result<Vec<Message>> {
        let path = self.transcript_path(id)?;
        tokio::task::spawn_blocking(move || transcript::read_messages(&path)).await?
    }

    fn subscribe(&self) -> BoxStream<'static, AgentEvent> {
        let live = self.live.clone();
        BroadcastStream::new(self.sidecar.subscribe())
            // A lagged receiver lost events; the UI catches up through `messages`.
            .filter_map(|raw| async move { raw.ok() })
            .flat_map(move |raw| futures::stream::iter(translate(&raw, &live)))
            .boxed()
    }

    async fn start(&self, dir: &Path, prompt: &str, opts: StartOpts) -> Result<SessionId> {
        anyhow::ensure!(dir.is_dir(), "{} is not a directory", dir.display());
        let mut params = json!({
            "cwd": dir,
            "prompt": prompt,
            "origin": opts.origin.unwrap_or(cockpit_core::types::SessionOrigin::App).to_string(),
        });
        let fields = params.as_object_mut().expect("object");
        if let Some(model) = opts.model {
            fields.insert("model".into(), json!(model));
        }
        if let Some(mode) = opts.permission_mode {
            fields.insert("permissionMode".into(), json!(mode.sdk_name()));
        }
        if let Some(servers) = opts.mcp_servers {
            fields.insert("mcpServers".into(), servers);
        }
        if let Some(tools) = opts.tools {
            fields.insert("tools".into(), json!(tools));
        }
        let result = self.sidecar.request("start", params).await?;
        let id = result.get("sessionId").and_then(Value::as_str).context("sidecar start returned no sessionId")?.to_owned();
        self.live.lock().unwrap().insert(id.clone());
        Ok(id)
    }

    async fn send(&self, id: &SessionId, text: &str) -> Result<()> {
        // The sidecar reopens the session itself when it is not live, and needs the cwd for that.
        let cwd = if self.live.lock().unwrap().contains(id) { None } else { Some(self.session_cwd(id)?) };
        self.sidecar.request("send", json!({ "sessionId": id, "text": text, "cwd": cwd })).await?;
        self.live.lock().unwrap().insert(id.clone());
        Ok(())
    }

    async fn resume(&self, id: &SessionId) -> Result<()> {
        let cwd = self.session_cwd(id)?;
        self.sidecar.request("resume", json!({ "sessionId": id, "cwd": cwd })).await?;
        self.live.lock().unwrap().insert(id.clone());
        Ok(())
    }

    async fn fork(&self, id: &SessionId) -> Result<SessionId> {
        let result = self.sidecar.request("fork", json!({ "sessionId": id })).await?;
        Ok(result.get("sessionId").and_then(Value::as_str).context("sidecar fork returned no sessionId")?.to_owned())
    }

    async fn interrupt(&self, id: &SessionId) -> Result<()> {
        self.sidecar.request("interrupt", json!({ "sessionId": id })).await?;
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
        let opts = StartOpts { model: Some("haiku".into()), permission_mode: Some(crate::types::PermissionMode::AcceptEdits), tools: Some(vec![]), ..Default::default() };
        let id = adapter.start(root.path(), "hi", opts).await.unwrap();
        assert_eq!(id, "sess-1");
        let start = peer.requests.recv().await.unwrap();
        assert_eq!(start["params"]["permissionMode"], "acceptEdits");
        assert_eq!(start["params"]["tools"], json!([]));
        assert_eq!(start["params"]["origin"], "app");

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

        adapter.reply(&"r1".to_string(), Reply::Allow { always: true, updated_input: None }).await.unwrap();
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
        let project = root.path().join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("old-1.jsonl"), "{\"type\":\"user\",\"cwd\":\"/work/app\",\"message\":{\"content\":\"hi\"}}\n").unwrap();
        adapter.send(&"old-1".to_string(), "continue").await.unwrap();
        assert_eq!(peer.requests.recv().await.unwrap()["params"], json!({"sessionId": "old-1", "text": "continue", "cwd": "/work/app"}));
        // Now live: no cwd lookup needed.
        adapter.send(&"old-1".to_string(), "more").await.unwrap();
        assert_eq!(peer.requests.recv().await.unwrap()["params"]["cwd"], Value::Null);
        assert!(adapter.send(&"unknown".to_string(), "x").await.unwrap_err().to_string().contains("no Claude Code transcript"));
        assert_eq!(adapter.messages(&"old-1".to_string()).await.unwrap().len(), 1);
    }

    #[test]
    fn a_dead_sidecar_fails_its_live_sessions() {
        let live = Mutex::new(HashSet::from(["s1".to_string()]));
        let events = translate(&json!({"type": SIDECAR_EXITED, "sessionId": ""}), &live);
        assert!(matches!(&events[0], AgentEvent::Finished { ok: false, session_id, .. } if session_id == "s1"));
        assert!(matches!(&events[1], AgentEvent::StateChanged { state: SessionState::Failed, .. }));
        assert!(live.lock().unwrap().is_empty());
        assert!(translate(&json!({"type": "something_new", "sessionId": "s1"}), &live).is_empty());
    }
}
