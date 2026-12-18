//! The parts of `AgentService` behind the live session view: the event stream, the composer
//! (attachments, queue, slash menu, `@` files, prompt history), tasks, and rewind.
use super::AgentService;
use crate::claude::transcript::{self, Checkpoint, FollowFrom};
use crate::compose::{self, store, FileSuggestion, PromptEntry};
use crate::routing::types::UsageWindow;
use crate::routing::UsageWindowService;
use crate::live::{AccountInfo, CommandList, LiveEvent, LiveState, McpServerDetail, QueuedMessage, RewindOptions, RewindOutcome, RewindPreview, TaskOutput};
use crate::types::{AgentEvent, Attachment, Message, PermissionMode, SendOutcome, SessionId, TodoItem};
use anyhow::{Context, Result};
use cockpit_core::next_turn::NextTurnService;
use cockpit_core::sessions::SessionService;
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::path::Path;

impl AgentService {
    /// The live events of one session, from now on. Nothing is replayed: `live_state` has what a
    /// view that opens in the middle of a turn missed.
    pub fn live_events(&self, id: &str) -> BoxStream<'static, LiveEvent> {
        let id = id.to_owned();
        self.subscribe()
            .filter_map(move |event| {
                let keep = match event {
                    AgentEvent::Live { session_id, event } if session_id == id => Some(event),
                    _ => None,
                };
                async move { keep }
            })
            .boxed()
    }

    /// The text being streamed, the queue and the running tasks of a session right now.
    pub async fn live_state(&self, id: &str) -> Result<LiveState> {
        let Some(answer) = self.claude_for(id, "the live view")?.ask_live("live_state", id, json!({}), "live").await? else { return Ok(LiveState::default()) };
        let list = |key: &str| answer.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(LiveState {
            live: true,
            busy: answer.get("busy").and_then(Value::as_bool).unwrap_or(false),
            streaming: list("streaming")
                .into_iter()
                .map(|mut block| {
                    block["kind"] = json!("delta");
                    crate::live::from_sidecar(&block)
                })
                .collect(),
            queue: serde_json::from_value(Value::Array(list("queue"))).unwrap_or_default(),
            queue_held: answer.get("queueHeld").and_then(Value::as_bool).unwrap_or(false),
            tasks: list("tasks").iter().filter_map(|task| crate::live::from_sdk("system/task_started", task)).collect(),
            permission_mode: answer.get("permissionMode").and_then(Value::as_str).and_then(PermissionMode::from_sdk_name),
        })
    }

    /// Sends a message from the composer, with images or PDFs. While a turn runs the message is
    /// queued (see `queue`) and sent when the turn ends; otherwise it starts a turn now. A session
    /// this process is not hosting is resumed under its own id first.
    pub async fn send_message(&self, id: &str, text: &str, attachments: &[Attachment]) -> Result<SendOutcome> {
        self.ensure_not_in_terminal(id)?;
        anyhow::ensure!(!text.trim().is_empty() || !attachments.is_empty(), "there is nothing to send");
        // With the session's next-turn note; queued behind a running turn (Claude Code).
        let outcome = self.send_turn(id, text, attachments, true).await?;
        SessionService::new(&self.db).user_sent(id)?;
        if let Some(cwd) = SessionService::new(&self.db).get(id)?.and_then(|s| s.cwd) {
            store::add_prompt(&self.db, &cwd, Some(id), text)?;
        }
        Ok(outcome)
    }

    /// The messages waiting for the running turn to end, oldest first.
    pub async fn queue(&self, id: &str) -> Result<Vec<QueuedMessage>> {
        let claude = self.claude_for(id, "the message queue")?;
        // A session that is not running keeps the queue it had, saved (`session_queue`); its next turn sends it.
        if !claude.is_live(id) {
            return Ok(NextTurnService::new(&self.db).queued(id)?.into_iter().map(|q| QueuedMessage { id: q.id, text: q.text, attachments: q.attachments, queued_at: q.queued_at }).collect());
        }
        let answer = claude.ask("queue_list", json!({ "sessionId": id })).await?;
        Ok(serde_json::from_value(answer.get("items").cloned().unwrap_or_default()).unwrap_or_default())
    }

    /// Takes a message back out of the queue. `false`: it was no longer there (already sent).
    pub async fn queue_remove(&self, id: &str, queue_id: &str) -> Result<bool> {
        let claude = self.claude_for(id, "the message queue")?;
        if !claude.is_live(id) {
            return NextTurnService::new(&self.db).remove_queued(id, queue_id);
        }
        Ok(claude.ask_live("queue_remove", id, json!({ "queueId": queue_id }), "removed").await?.is_some())
    }

    /// Hands a queued message to Claude Code now instead of when the turn ends. Returns its message
    /// id, or `None` when it was no longer queued.
    pub async fn queue_send_now(&self, id: &str, queue_id: &str) -> Result<Option<String>> {
        let claude = self.claude_for(id, "the message queue")?;
        // Not running: sending now resumes it, and its saved queue (this message among it) goes out in order.
        if !claude.is_live(id) {
            let turns = NextTurnService::new(&self.db);
            let Some(item) = turns.queued(id)?.into_iter().find(|q| q.id == queue_id) else { return Ok(None) };
            turns.remove_queued(id, &item.id)?;
            return Ok(self.send_turn(id, &item.text, &[], false).await?.uuid);
        }
        let answer = claude.ask_live("queue_send_now", id, json!({ "queueId": queue_id }), "sent").await?;
        Ok(answer.and_then(|a| a.get("uuid").and_then(Value::as_str).map(str::to_owned)))
    }

    /// Every command and skill Claude Code accepts, and the agents it can delegate to: for a
    /// session (its own list when it is open here), or for a folder before a session exists.
    pub async fn commands(&self, session_id: Option<&str>, cwd: Option<&Path>) -> Result<CommandList> {
        let claude = self.claude.as_ref().context("no Claude Code adapter")?;
        let mut params = json!({});
        if let Some(id) = session_id {
            params["sessionId"] = json!(id);
        }
        // A session that is not open here is asked about through its folder.
        let folder = match (cwd, session_id) {
            (Some(cwd), _) => Some(cwd.to_string_lossy().into_owned()),
            (None, Some(id)) => SessionService::new(&self.db).get(id)?.and_then(|s| s.cwd),
            (None, None) => None,
        };
        if let Some(folder) = folder {
            params["cwd"] = json!(folder);
        }
        serde_json::from_value(claude.ask("commands", params).await?).context("the sidecar's commands answer has an unexpected shape")
    }

    /// The account Claude Code is signed in with.
    pub async fn account(&self, session_id: Option<&str>) -> Result<AccountInfo> {
        let claude = self.claude.as_ref().context("no Claude Code adapter")?;
        let answer = claude.ask("account", session_id.map(|id| json!({ "sessionId": id })).unwrap_or_else(|| json!({}))).await?;
        serde_json::from_value(answer.get("account").cloned().unwrap_or_default()).context("the sidecar's account answer has an unexpected shape")
    }

    /// The MCP servers of a session that is open here, with their tools. `None`: not open here.
    pub async fn mcp_servers(&self, id: &str) -> Result<Option<Vec<McpServerDetail>>> {
        let Some(answer) = self.claude_for(id, "MCP server status")?.ask_live("mcp_status", id, json!({}), "live").await? else { return Ok(None) };
        Ok(Some(serde_json::from_value(answer.get("servers").cloned().unwrap_or_default()).context("the sidecar's MCP answer has an unexpected shape")?))
    }

    /// Reads the plan's usage windows (5-hour, weekly) through a live session, keeps them
    /// (`routing::UsageWindowService`) and answers every window's current state. The SDK marks the
    /// call experimental: any failure, or a shape this app cannot read, is an error.
    pub async fn plan_usage(&self, id: &str) -> Result<Vec<UsageWindow>> {
        let answer = self.claude_for(id, "plan usage")?.ask_live("plan_usage", id, json!({}), "live").await?.context("the session is not open in Agent Cockpit")?;
        let windows = UsageWindowService::new(&self.db);
        match answer.get("usage") {
            Some(usage) => windows.record_plan(usage)?,
            None => anyhow::bail!("plan usage is unavailable: {}", answer.get("error").and_then(Value::as_str).unwrap_or("no answer")),
        }
        windows.current(chrono::Utc::now())
    }

    /// Stops one subagent or background task of a session. `false`: the session is not open here.
    pub async fn stop_task(&self, id: &str, task_id: &str) -> Result<bool> {
        Ok(self.claude_for(id, "stopping a task")?.ask_live("stop_task", id, json!({ "taskId": task_id }), "stopped").await?.is_some())
    }

    /// The end of what a background shell or Monitor of a session wrote. An ended task is read
    /// (its last `TASK_OUTPUT_CAP` bytes) from the output file the session itself reported for it
    /// (`task_files`); the caller names a task, never a path. A running one is asked of Claude Code
    /// (`get_task_output`: its last 8 KiB, refused for a task that is not a shell or Monitor of
    /// that session). A session that is not open here has nothing more to say: `done`.
    pub async fn task_output(&self, id: &str, task_id: &str) -> Result<TaskOutput> {
        let file = self.task_files.lock().unwrap().get(&(id.to_owned(), task_id.to_owned())).cloned();
        if let Some(path) = file {
            let (text, truncated) = read_tail(&path, TASK_OUTPUT_CAP).with_context(|| format!("reading the output of task {task_id}"))?;
            return Ok(TaskOutput { text, truncated, done: true });
        }
        let Some(answer) = self.claude_for(id, "task output")?.ask_live("task_output", id, json!({ "taskId": task_id }), "live").await? else {
            return Ok(TaskOutput { done: true, ..Default::default() });
        };
        Ok(TaskOutput {
            text: answer.get("output").and_then(Value::as_str).unwrap_or_default().to_owned(),
            truncated: answer.get("truncated").and_then(Value::as_bool).unwrap_or(false),
            done: false,
        })
    }

    /// Moves a running tool call (or, with `None`, every running one) to the background, so the
    /// turn goes on without waiting for it. `false`: nothing was moved.
    pub async fn background_task(&self, id: &str, tool_use_id: Option<&str>) -> Result<bool> {
        Ok(self.claude_for(id, "backgrounding a task")?.ask_live("background_tasks", id, json!({ "toolUseId": tool_use_id }), "backgrounded").await?.is_some())
    }

    /// Compacts the conversation now, keeping what `instructions` asks for (`/compact <instructions>`).
    pub async fn compact(&self, id: &str, instructions: Option<&str>) -> Result<SendOutcome> {
        self.ensure_not_in_terminal(id)?;
        let command = match instructions.map(str::trim).filter(|i| !i.is_empty()) {
            Some(instructions) => format!("/compact {instructions}"),
            None => "/compact".to_owned(),
        };
        // A slash command, not a turn of the conversation: no next-turn note goes with it.
        self.claude_for(id, "compacting")?.send_message(id, &command, &[], true, None).await
    }

    /// The session's checklist as it stands: the last `TodoWrite` list or the task list.
    pub async fn checklist(&self, id: &str) -> Result<Vec<TodoItem>> {
        Ok(transcript::checklist(&self.messages(id).await?))
    }

    /// The thread of the subagent that the session's `Agent` tool call `tool_use_id` ran, from its
    /// file next to the transcript: also for past turns and sessions not open here. Empty when there is none.
    pub async fn subagent_messages(&self, id: &str, tool_use_id: &str) -> Result<Vec<Message>> {
        let Some(claude) = &self.claude else { return Ok(Vec::new()) };
        let Some(path) = transcript::locate_transcript(&self.db, claude.projects_root(), id)? else { return Ok(Vec::new()) };
        let tool_use_id = tool_use_id.to_owned();
        tokio::task::spawn_blocking(move || transcript::read_subagent_messages(&path, &tool_use_id)).await?
    }

    /// Where a Claude Code conversation was rewound to, if it was and has not been continued since.
    pub(super) fn rewound(&self, id: &str) -> Option<transcript::RewindPoint> {
        store::rewind(&self.db, id).ok().flatten()
    }

    /// `messages` for a Claude Code session, without what a rewind left behind.
    pub(super) async fn claude_messages(&self, id: &str) -> Result<Vec<Message>> {
        if self.transcript_pending(id) {
            return Ok(Vec::new());
        }
        let path = self.claude.as_ref().context("no Claude Code adapter")?.transcript_path(id)?;
        let rewound = self.rewound(id);
        tokio::task::spawn_blocking(move || transcript::read_messages_at(&path, rewound.as_ref())).await?
    }

    /// `follow` for a Claude Code session, without what a rewind left behind.
    pub(super) fn claude_follow(&self, id: &str, from: FollowFrom) -> Result<BoxStream<'static, Message>> {
        self.claude.as_ref().context("no Claude Code adapter")?.follow_at(id, from, self.rewound(id))
    }

    /// The prompts the session can be rewound to, oldest first.
    pub fn checkpoints(&self, id: &str) -> Result<Vec<Checkpoint>> {
        let path = self.claude_for(id, "rewind")?.transcript_path(id)?;
        transcript::checkpoints(&path, self.rewound(id).as_ref())
    }

    /// Opens the session here if it is not, so its Claude Code process can be asked.
    async fn ensure_live(&self, id: &str) -> Result<()> {
        if !self.claude_for(id, "rewind")?.is_live(id) {
            self.resume(id).await?;
        }
        Ok(())
    }

    async fn rewind_files(&self, id: &str, message_id: &str, dry_run: bool) -> Result<RewindPreview> {
        self.ensure_live(id).await?;
        let method = if dry_run { "rewind_preview" } else { "rewind_files" };
        let answer = self.claude_for(id, "rewind")?.ask_live(method, id, json!({ "messageId": message_id }), "live").await?.context("the session could not be opened to rewind its files")?;
        serde_json::from_value(answer).context("the sidecar's rewind answer has an unexpected shape")
    }

    /// What restoring the files to the prompt `message_id` would change. Nothing is changed.
    pub async fn rewind_preview(&self, id: &str, message_id: &str) -> Result<RewindPreview> {
        self.rewind_files(id, message_id, true).await
    }

    /// Rewinds the session to the prompt `message_id`: its files (to what they were when the prompt
    /// was sent), its conversation (to just before the prompt), or both. The conversation rewind
    /// keeps the session and its id: the transcript file gets a new branch from the earlier entry,
    /// and `messages` / `follow` leave the old branch out from then on.
    pub async fn rewind(&self, id: &str, message_id: &str, options: RewindOptions) -> Result<RewindOutcome> {
        self.ensure_not_in_terminal(id)?;
        anyhow::ensure!(options.files || options.conversation, "nothing to rewind: ask for the files, the conversation, or both");
        let claude = self.claude_for(id, "rewind")?.clone();
        let checkpoint = self.checkpoints(id)?.into_iter().find(|c| c.message_id == message_id).with_context(|| format!("{message_id} is not a prompt of session {id}"))?;
        let resume_at = match (options.conversation, &checkpoint.resume_at) {
            (true, None) => anyhow::bail!("the conversation cannot be rewound past its first prompt: start a new session instead"),
            (true, Some(resume_at)) => Some(resume_at.clone()),
            (false, _) => None,
        };
        // Files first: the checkpoint is looked up by the process that still has the whole conversation.
        let files = match options.files {
            true => {
                // The rewind itself only says whether it worked: what it changes comes from a dry run first.
                let preview = self.rewind_files(id, message_id, true).await?;
                anyhow::ensure!(preview.can_rewind, "the files cannot be rewound to that prompt: {}", preview.error.as_deref().unwrap_or("no checkpoint was recorded for it"));
                let done = self.rewind_files(id, message_id, false).await?;
                anyhow::ensure!(done.can_rewind, "the files could not be rewound: {}", done.error.as_deref().unwrap_or("Claude Code gave no reason"));
                Some(preview)
            }
            false => None,
        };
        if let Some(resume_at) = resume_at {
            let path = claude.transcript_path(id)?;
            let old_leaf = transcript::leaf(&path)?.context("the transcript has no entries")?;
            claude.rewind_conversation(id, &resume_at).await?;
            // Until the next message is written the file still ends on the old branch: the point is
            // kept so reads stop at it, and so a reopen after a restart resumes from it.
            store::set_rewind(&self.db, id, &transcript::RewindPoint { resume_at, old_leaf })?;
        }
        Ok(RewindOutcome { files, conversation: options.conversation, prompt: checkpoint.prompt })
    }

    /// A copy of a Claude Code session up to and including the message `up_to` ("branch from here").
    pub(crate) async fn fork_at(&self, id: &str, up_to: Option<&str>) -> Result<SessionId> {
        self.claude_for(id, "branching from a message")?.fork_at(id, up_to).await
    }

    /// Files and folders under `cwd` matching `query`, for `@` mentions.
    pub async fn file_suggest(&self, cwd: &Path, query: &str, limit: usize) -> Result<Vec<FileSuggestion>> {
        let (cwd, query) = (cwd.to_path_buf(), query.to_owned());
        tokio::task::spawn_blocking(move || compose::file_suggest(&cwd, &query, limit)).await?
    }

    /// The prompts sent from the app in this folder, newest first.
    pub fn prompt_history(&self, cwd: &str, query: Option<&str>, limit: usize) -> Result<Vec<PromptEntry>> {
        store::prompts(&self.db, cwd, query, limit)
    }

    /// A sidecar call about the MCP servers of a session (`mcp_status`, `mcp_toggle`,
    /// `mcp_reconnect`), answered as the sidecar gave it. `None`: the session is not open here.
    pub async fn mcp_live(&self, id: &str, method: &str, params: Value) -> Result<Option<Value>> {
        self.claude_for(id, "connectors")?.ask_live(method, id, params, "live").await
    }
}

/// How much of an ended task's output `task_output` reads: its last 64 KiB.
const TASK_OUTPUT_CAP: u64 = 64 * 1024;

/// The last `cap` bytes of `path` as text, and whether there was more before them. A cut tail
/// starts at its first whole line. A file that is gone reads as empty; anything but a plain file
/// (a FIFO would block) is refused.
fn read_tail(path: &Path, cap: u64) -> Result<(String, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((String::new(), false)),
        Err(e) => return Err(e.into()),
    };
    anyhow::ensure!(meta.is_file(), "{} is not a file", path.display());
    let mut file = std::fs::File::open(path)?;
    let truncated = meta.len() > cap;
    if truncated {
        file.seek(SeekFrom::Start(meta.len() - cap))?;
    }
    let mut bytes = Vec::new();
    file.take(cap).read_to_end(&mut bytes)?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        if let Some(newline) = text.find('\n') {
            text.drain(..=newline);
        }
    }
    Ok((text, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_tail_keeps_the_end_from_a_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.output");
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
        assert_eq!(read_tail(&path, 1024).unwrap(), ("one\ntwo\nthree\n".to_owned(), false));
        assert_eq!(read_tail(&path, 8).unwrap(), ("three\n".to_owned(), true));
        assert_eq!(read_tail(&dir.path().join("gone"), 8).unwrap(), (String::new(), false));
        assert!(read_tail(dir.path(), 8).is_err());
    }
}
