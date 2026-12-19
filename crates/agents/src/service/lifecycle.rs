//! The parts of `AgentService` that act on a session's lifecycle: recording what the harness says
//! about stops, sending every message with the session's next-turn note, resuming due retries,
//! sweeping at start what the last run left at work, telling parents about their children, and telling
//! a session that watched a pull request's checks how they finished.
use super::AgentService;
use crate::check_watch::types::CheckWatch;
use crate::check_watch::CheckWatchService;
use crate::children::service::{ChildService, CHILD_START_PROBLEM};
use crate::children::types::ChildSession;
use crate::session_pr::SessionPrService;
use crate::lifecycle::{close_stop, turn_stop, CloseReason, TurnFailure};
use crate::live::QueuedMessage;
use crate::types::{Attachment, Block, SendOutcome};
use anyhow::{Context, Result};
use cockpit_core::lifecycle::{RunningTask, SessionLifecycle, Stop, StopRecord};
use cockpit_core::attention::record_problem;
use cockpit_core::next_turn::{NextTurnService, NoteKind, QueuedText, TurnFacts};
use cockpit_core::remedy::Problem;
use cockpit_core::session_links::SessionLinkService;
use cockpit_core::sessions::{Session, SessionService};
use cockpit_core::types::{Harness, SessionOrigin, SessionState};
use std::collections::VecDeque;

/// The text of the automatic turn that resumes a stopped session; the next-turn note says what happened.
pub const RESUME_TEXT: &str = "Continue where you left off.";
/// The text of the turn that brings a parent its children's news (the note carries the news).
const CHILD_NEWS_TEXT: &str = "News about your child sessions (see the note).";
/// The text of the turn that brings a session news of checks it watched (the note names the pull request and the outcome).
const CHECKS_NEWS_TEXT: &str = "News about the CI checks you are watching (see the note).";
/// How much of a transcript's end is read for the last tool call that did not return.
const UNFINISHED_TOOL_TAIL: u64 = 256 * 1024;
/// A child left `Starting` this long was being started by a process that is gone.
const STALE_START_MINUTES: i64 = 10;
/// How much of a child's last message its parent is told.
const CHILD_RESULT_CHARS: usize = 1500;

impl AgentService {
    /// A turn that did not succeed: the stop it is, recorded on the session.
    pub(super) fn record_turn_failure(&self, session_id: &str, failure: Option<&TurnFailure>, error: Option<&str>) -> Result<Option<StopRecord>> {
        SessionLifecycle::new(&self.db).stop(session_id, &turn_stop(failure, error))
    }

    /// The harness closed a session's process: what it held is kept (`held`: its queue and running
    /// tasks as it reported them; `None` when it said nothing, and what was mirrored from its events
    /// stays), its open requests can no longer be answered by reply (an answer now reaches it on
    /// resume), and when work was going on the stop is recorded. A hibernation (idle or over the cap) leaves it asleep.
    pub(super) fn record_close(&self, session_id: &str, reason: CloseReason, state: Option<SessionState>, error: Option<&str>, held: Option<(&[QueuedMessage], &[RunningTask])>) -> Result<Option<StopRecord>> {
        self.pending.lock().unwrap().retain(|_, p| p.session_id != session_id);
        let Some(row) = SessionService::new(&self.db).get(session_id)? else { return Ok(None) };
        if let Some((queue, tasks)) = held {
            self.mirror_queue(session_id, queue)?;
            SessionLifecycle::new(&self.db).set_tasks(session_id, tasks)?;
        }
        if let Some(cause) = reason.sleep() {
            SessionLifecycle::new(&self.db).sleep(session_id, cause)?;
        }
        let Some(stop) = close_stop(reason, state.or(Some(row.state)), error) else { return Ok(None) };
        SessionLifecycle::new(&self.db).stop(session_id, &stop)
    }

    /// Keeps the sidecar's queue in the database, so it outlives the process.
    pub(super) fn mirror_queue(&self, session_id: &str, items: &[QueuedMessage]) -> Result<()> {
        let items: Vec<QueuedText> = items.iter().map(|q| QueuedText { id: q.id.clone(), text: q.text.clone(), attachments: q.attachments, queued_at: q.queued_at.clone() }).collect();
        NextTurnService::new(&self.db).set_queue(session_id, &items)
    }

    /// The last tool call of the session's transcript that has no result: what a stop may have cut short.
    fn unfinished_tool(&self, id: &str) -> Option<String> {
        let claude = self.claude.as_ref()?;
        let messages = claude.tail_messages(id, UNFINISHED_TOOL_TAIL).ok()?;
        let blocks: Vec<&Block> = messages.iter().flat_map(|m| m.blocks.iter()).collect();
        let answered: std::collections::HashSet<&str> = blocks.iter().filter_map(|b| if let Block::ToolResult { tool_call_id, .. } = b { Some(tool_call_id.as_str()) } else { None }).collect();
        blocks.iter().rev().find_map(|b| match b {
            Block::ToolCall { id, name, input_summary, .. } if !answered.contains(id.as_str()) => Some(if input_summary.is_empty() { name.clone() } else { format!("{name}: {input_summary}") }),
            _ => None,
        })
    }

    /// Every message to a session goes through here. A session that is not running still holds what
    /// the user queued (`session_queue`): those go out first, oldest first, as the user's own messages,
    /// then this one. The first message starts the turn and carries the next-turn note; the rest queue
    /// behind it. Each queued message leaves the saved queue only once the harness took it.
    pub(super) async fn send_turn(&self, id: &str, text: &str, attachments: &[Attachment], queue: bool) -> Result<SendOutcome> {
        let live = self.claude.as_ref().is_some_and(|c| c.is_live(id));
        let backlog = if live { Vec::new() } else { NextTurnService::new(&self.db).queued(id)? };
        let mut queue = queue;
        for item in backlog {
            self.send_one(id, &item.text, &[], queue).await?;
            NextTurnService::new(&self.db).remove_queued(id, &item.id)?;
            queue = true;
        }
        self.send_one(id, text, attachments, queue).await
    }

    /// One message, with the session's next-turn note (`cockpit_core::next_turn`) when there is one.
    /// The note is settled only once the harness took the message.
    async fn send_one(&self, id: &str, text: &str, attachments: &[Attachment], queue: bool) -> Result<SendOutcome> {
        let harness = self.harness_of(id)?;
        let turn = match SessionService::new(&self.db).get(id)? {
            Some(session) => {
                let live = self.claude.as_ref().is_some_and(|c| c.is_live(id));
                let unfinished_tool = session.stop.as_ref().filter(|s| s.acknowledged_at.is_none()).and_then(|_| self.unfinished_tool(id));
                NextTurnService::new(&self.db).compose(id, &TurnFacts { live, unfinished_tool }, self.notes.as_deref())?
            }
            // Never recorded here (a session first seen by this send): nothing to tell it.
            None => None,
        };
        let context = turn.as_ref().map(|t| t.text.as_str());
        // No context channel outside Claude Code: the note rides in the message, after the text, the same way.
        let with_note = || match context {
            Some(context) => format!("{text}\n\n<system-reminder>\n{context}\n</system-reminder>"),
            None => text.to_owned(),
        };
        let outcome = match harness {
            Harness::ClaudeCode => self.claude.as_ref().context("no Claude Code adapter")?.send_message(id, text, attachments, queue, context).await?,
            // Images go with the text; a running turn takes the message as a steer.
            Harness::Codex => {
                self.codex.as_ref().context("no Codex adapter")?.send_with(id, &with_note(), attachments).await?;
                SendOutcome::default()
            }
            Harness::Opencode => {
                anyhow::ensure!(attachments.is_empty(), "attachments are not supported for {harness} sessions");
                self.adapter(harness)?.send(&id.to_owned(), &with_note()).await?;
                SendOutcome::default()
            }
        };
        if let Some(turn) = &turn {
            NextTurnService::new(&self.db).commit(id, turn)?;
        }
        Ok(outcome)
    }

    /// The automatic turn that continues a stopped session, with the note on what happened.
    pub async fn resume_turn(&self, id: &str) -> Result<()> {
        self.ensure_not_in_terminal(id)?;
        if let Some(dir) = self.opencode_cwd(id)? {
            self.attach_opencode_mcp(id, &dir, self.cockpit_servers(id), false).await;
        }
        self.send_turn(id, RESUME_TEXT, &[], false).await.map(drop)
    }

    /// Resumes every session whose retry is due (wall clock, so a retry that came due during sleep
    /// runs on the next pass). A resume that cannot even be sent is a failed turn, backed off.
    /// Also fails children whose start was abandoned. Returns the sessions resumed.
    pub async fn retry_due(&self) -> Result<Vec<String>> {
        self.reclaim_stale_children().await?;
        let lifecycle = SessionLifecycle::new(&self.db);
        let now = chrono::Utc::now();
        let mut resumed = Vec::new();
        for id in lifecycle.due(now)? {
            if !lifecycle.claim_retry(&id, now)? {
                continue;
            }
            match self.resume_turn(&id).await {
                Ok(()) => resumed.push(id),
                Err(e) => {
                    self.db.log_error("agents.retry", &format!("{id}: {e:#}"));
                    lifecycle.stop(&id, &Stop { cause: cockpit_core::types::StopCause::TurnFailed, detail: Some(format!("could not resume: {e:#}")), retry: cockpit_core::lifecycle::Retry::Backoff })?;
                }
            }
        }
        Ok(resumed)
    }

    /// The user's "Resume now" on a session with a retry pending: the retry is taken and the session resumed.
    pub async fn retry_now(&self, id: &str) -> Result<Session> {
        SessionService::new(&self.db).get(id)?.with_context(|| format!("no session {id}"))?;
        // Taken the way the retry pass takes it, so a click that races the pass (or a second click) resumes the session once.
        let lifecycle = SessionLifecycle::new(&self.db);
        let retry_at = lifecycle.claim_pending_retry(id)?.with_context(|| format!("session {id} has no retry pending"))?;
        // A resume that fails leaves the retry as it was, for the next pass or click.
        if let Err(e) = self.resume_turn(id).await {
            lifecycle.restore_retry(id, &retry_at)?;
            return Err(e);
        }
        SessionService::new(&self.db).get(id)?.with_context(|| format!("no session {id}"))
    }

    /// At start, before anything is hosted: every session this app drives (Claude Code, started
    /// here) that the database still has at work lost its process when the app last stopped. Each
    /// goes through the stop transition (`app_stopped`); those that were working resume on the next
    /// retry pass, those waiting on the user resume when the answer comes. Returns how many.
    pub fn sweep_stopped(&self) -> Result<usize> {
        let lifecycle = SessionLifecycle::new(&self.db);
        let mut stopped = 0;
        for session in lifecycle.active(Harness::ClaudeCode, SessionOrigin::App)? {
            if self.claude.as_ref().is_some_and(|c| c.is_live(&session.id)) {
                continue;
            }
            let stop = close_stop(CloseReason::Shutdown, Some(session.state), None).context("an active session's shutdown is a stop")?;
            stopped += usize::from(lifecycle.stop(&session.id, &stop)?.is_some());
        }
        Ok(stopped)
    }

    /// Fails children whose start was abandoned, and tells their parents.
    async fn reclaim_stale_children(&self) -> Result<()> {
        let cutoff = cockpit_core::lifecycle::rfc3339(chrono::Utc::now() - chrono::Duration::minutes(STALE_START_MINUTES));
        for child in ChildService::new(&self.db).reclaim_stale(&cutoff)? {
            let problem = Problem::plain(child.error.clone().unwrap_or_else(|| "its start was abandoned".to_owned()));
            self.child_not_started(&child, &problem).await?;
        }
        Ok(())
    }

    /// A child (already marked failed) could not be started: the problem is the parent session's (an `errors` row
    /// with the parent as its place, so the attention feed and the parent's banner show it), and the parent is told
    /// the way it hears every child's news.
    pub(crate) async fn child_not_started(&self, child: &ChildSession, problem: &Problem) -> Result<()> {
        let parent = SessionService::new(&self.db).get(&child.parent_session_id)?;
        let project = parent.as_ref().and_then(|p| p.work_item_id.as_deref());
        let problem = Problem { message: format!("Child session for \"{}\" could not be started: {}", first_line(&child.task), problem.message), remedy: problem.remedy.clone() };
        record_problem(&self.db, CHILD_START_PROBLEM, &problem, Some(&child.parent_session_id), project)?;
        // Fail-open: the problem is recorded and a note that could not be delivered now goes with the parent's next turn.
        if let Err(e) = self.tell(&child.parent_session_id, NoteKind::Child, &format!("{}.", problem.message.trim_end_matches('.')), CHILD_NEWS_TEXT).await {
            self.db.log_error(CHILD_START_PROBLEM, &format!("telling {} that a child did not start: {e:#}", child.parent_session_id));
        }
        Ok(())
    }

    /// Stops a session's turn and the turns of every child (and grandchild) it started that is at work.
    pub async fn interrupt_tree(&self, id: &str) -> Result<Vec<String>> {
        let children = ChildService::new(&self.db);
        let mut stopped = Vec::new();
        let mut todo = VecDeque::from([id.to_owned()]);
        while let Some(current) = todo.pop_front() {
            match self.adapter(self.harness_of(&current)?)?.interrupt(&current).await {
                Ok(()) => stopped.push(current.clone()),
                Err(e) if current == id => return Err(e),
                // One child that cannot be reached does not keep the others running.
                Err(e) => self.db.log_error("agents.interrupt_tree", &format!("{current}: {e:#}")),
            }
            for child in children.list(&current)? {
                if let (Some(child_id), Some(SessionState::Working | SessionState::Waiting | SessionState::Background)) = (child.session_id, child.session_state) {
                    todo.push_back(child_id);
                }
            }
        }
        Ok(stopped)
    }

    /// After an event was applied: a child that finished its turn or stopped tells its parent.
    pub(super) async fn follow_up(&self, event: &crate::types::AgentEvent, stop: Option<&StopRecord>) -> Result<()> {
        use crate::types::AgentEvent;
        let line = match (event, stop) {
            (AgentEvent::Finished { ok: true, result, .. }, _) => result.as_deref().map(|r| format!("finished its turn. Its last message:\n{}", crate::claude::transcript::truncate(r.trim(), CHILD_RESULT_CHARS))),
            (AgentEvent::Finished { .. } | AgentEvent::Closed { .. }, Some(stop)) => {
                let detail = stop.detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default();
                let retry = stop.retry_at.as_deref().map(|at| format!(" It will be retried at {at}.")).unwrap_or_default();
                Some(format!("stopped ({}){detail}.{retry}", stop.cause))
            }
            _ => None,
        };
        let Some(line) = line else { return Ok(()) };
        let session_id = event.session_id();
        let Some(child) = ChildService::new(&self.db).of_session(session_id)? else { return Ok(()) };
        let title = child.title.clone().unwrap_or_else(|| first_line(&child.task));
        let prs = self.child_pull_requests(session_id)?;
        self.tell(&child.parent_session_id, NoteKind::Child, &format!("Child session \"{title}\" ({session_id}) {line}{prs}"), CHILD_NEWS_TEXT).await
    }

    /// The pull requests a child (and its own children) acted on, as a line for its parent's note; empty when none.
    /// Its transcript is read first, so a pull request opened in the turn that just ended is among them.
    fn child_pull_requests(&self, session_id: &str) -> Result<String> {
        if let (Some(claude), Harness::ClaudeCode) = (self.claude.as_ref(), self.harness_of(session_id)?) {
            // Fail-open: the news still goes out with the links already known.
            if let Err(e) = SessionPrService::new(&self.db).scan_session(claude.projects_root(), session_id) {
                self.db.log_error("agents.children.prs", &format!("{session_id}: {e:#}"));
            }
        }
        let links = SessionLinkService::new(&self.db).of_session(session_id)?;
        Ok(match links.is_empty() {
            true => String::new(),
            false => format!("\nIts pull requests: {}", links.iter().map(|l| l.url.as_str()).collect::<Vec<_>>().join(", ")),
        })
    }

    /// A pull request's checks finished (`outcome` says how, read by the app from the ops crate): the session that
    /// watched them (`check_watch`) is told once, the same way a parent hears from its children, and the watch is
    /// gone. Nothing is told when the watch was re-armed since it was read.
    pub async fn settle_check_watch(&self, watch: &CheckWatch, outcome: &str) -> Result<()> {
        if !CheckWatchService::new(&self.db).clear(watch)? {
            return Ok(());
        }
        self.tell(&watch.session_id, NoteKind::Notice, outcome, CHECKS_NEWS_TEXT).await
    }

    /// Adds a note for the session and delivers it now when the session can take a message: queued
    /// behind a running turn, or as a turn of its own (`turn_text`) when it rests. A session that
    /// stopped or ended, runs in a terminal or on another harness, gets it with its next turn.
    async fn tell(&self, session_id: &str, kind: NoteKind, line: &str, turn_text: &str) -> Result<()> {
        NextTurnService::new(&self.db).add(session_id, kind, line)?;
        let Some(session) = SessionService::new(&self.db).get(session_id)? else { return Ok(()) };
        let reachable = session.harness == Harness::ClaudeCode && matches!(session.state, SessionState::Working | SessionState::Waiting | SessionState::Background | SessionState::Idle);
        if !reachable || self.ensure_not_in_terminal(session_id).is_err() {
            return Ok(());
        }
        self.send_turn(session_id, turn_text, &[], true).await.map(drop)
    }
}

fn first_line(text: &str) -> String {
    crate::claude::transcript::truncate(text.lines().next().unwrap_or_default().trim(), 80)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{service, wait_for};
    use super::*;
    use crate::claude::sidecar::testing::FakePeer;
    use crate::claude::sidecar::SIDECAR_EXITED;
    use crate::launch::{LaunchFolder, LaunchSpec, SessionLauncher};
    use cockpit_core::inbox::{InboxService, NewInboxItem};
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{InboxKind, InboxState, StartedBy, StopCause};
    use serde_json::{json, Value};
    use std::path::Path;
    use std::time::Duration;

    /// A transcript for `id` recorded in `/work/app`, so the sidecar can reopen it.
    fn transcript(root: &Path, id: &str) {
        let project = root.join("projects").join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        let lines = [
            json!({"type": "user", "cwd": "/work/app", "message": {"content": "run the checks"}}),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "make ci-local"}}]}}),
        ];
        std::fs::write(project.join(format!("{id}.jsonl")), lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    }

    fn row(db: &cockpit_core::Db, id: &str) -> Session {
        SessionService::new(db).get(id).unwrap().unwrap()
    }

    fn put(db: &cockpit_core::Db, id: &str, origin: SessionOrigin, state: SessionState) {
        SessionService::new(db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin, state, cwd: Some("/work/app"), transcript_path: None }).unwrap();
    }

    /// The next request of `method` the fake sidecar received.
    async fn next(peer: &mut FakePeer, method: &str) -> Value {
        loop {
            let request = tokio::time::timeout(Duration::from_secs(5), peer.requests.recv()).await.expect("a request in time").unwrap();
            if request["method"] == method {
                return request["params"].clone();
            }
        }
    }

    fn task(id: &str, description: &str, parent: Option<&str>) -> Value {
        json!({"task_id": id, "description": description, "task_type": "local_bash", "parent_task_id": parent, "started_at": "2026-12-08T10:00:00Z"})
    }

    #[tokio::test]
    async fn a_hibernated_session_sleeps_without_a_stop_and_a_message_wakes_it() {
        let (service, mut peer, dir, db) = service();
        let _bridge = service.spawn_bridge();
        let spec = LaunchSpec { folder: LaunchFolder::Path(dir.path().into()), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "look around") };
        let id = SessionLauncher::new(&service).launch(spec).await.unwrap().session.id;
        transcript(dir.path(), &id);
        peer.emit(json!({"type": "state", "sessionId": id, "state": "idle"}));
        wait_for(|| (row(&db, &id).state == SessionState::Idle).then_some(())).await;

        // Over the cap of live sessions: its process closes, and it reads as asleep, not stopped.
        peer.emit(json!({"type": "closed", "sessionId": id, "reason": "cap", "state": "idle", "queue": [], "tasks": [], "pending": []}));
        let asleep = wait_for(|| Some(row(&db, &id)).filter(|s| s.sleep.is_some())).await;
        assert_eq!((asleep.state, asleep.sleep.unwrap().cause, asleep.stop), (SessionState::Idle, cockpit_core::types::SleepCause::Cap, None));

        // The user's next message goes to the sidecar, which reopens it in place; once it works it is awake.
        service.send(&id, "carry on", crate::types::MessageSender::User).await.unwrap();
        assert_eq!(next(&mut peer, "send").await["text"].as_str(), Some("carry on"));
        peer.emit(json!({"type": "state", "sessionId": id, "state": "working"}));
        wait_for(|| row(&db, &id).sleep.is_none().then_some(())).await;

        // A close for any other reason is no sleep.
        peer.emit(json!({"type": "closed", "sessionId": id, "reason": "rewind", "state": "idle", "queue": [], "tasks": [], "pending": []}));
        peer.emit(json!({"type": "closed", "sessionId": id, "reason": "idle", "state": "idle", "queue": [], "tasks": [], "pending": []}));
        assert_eq!(wait_for(|| row(&db, &id).sleep).await.cause, cockpit_core::types::SleepCause::Idle);
    }

    #[tokio::test]
    async fn every_stop_the_sidecar_reports_is_recorded_with_its_cause_and_told_on_the_next_turn() {
        let (service, mut peer, dir, db) = service();
        let _bridge = service.spawn_bridge();
        let spec = LaunchSpec { folder: LaunchFolder::Path(dir.path().into()), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "run the checks") };
        let id = SessionLauncher::new(&service).launch(spec).await.unwrap().session.id;
        transcript(dir.path(), &id);
        let cause = |db: &cockpit_core::Db| row(db, &id).stop.map(|s| s.cause);
        let working = |peer: &FakePeer| peer.emit(json!({"type": "state", "sessionId": id, "state": "working"}));

        // A rate limit: failed, retried when it resets.
        peer.emit(json!({"type": "finished", "sessionId": id, "ok": false, "result": null, "error": "You've hit your limit",
            "failure": {"subtype": "error_during_execution", "rateLimited": true, "rateLimitResetsAt": 1796742000u64, "apiErrorStatus": 429}}));
        wait_for(|| (cause(&db) == Some(StopCause::RateLimited)).then_some(())).await;
        let limited = row(&db, &id);
        assert_eq!((limited.state, limited.stop.unwrap().retry_at.as_deref()), (SessionState::Failed, Some("2026-12-08T15:00:00Z")));

        // The user's interrupt.
        working(&peer);
        peer.emit(json!({"type": "finished", "sessionId": id, "ok": false, "result": null, "error": "error_during_execution", "failure": {"interrupted": true}}));
        wait_for(|| (cause(&db) == Some(StopCause::UserInterrupt)).then_some(())).await;
        assert_eq!(row(&db, &id).stop.unwrap().retry_at, None);

        // A foreground command the turn waits on is on the row, summarized, until it returns.
        peer.emit(json!({"type": "live", "sessionId": id, "event": {"kind": "tool_running", "call": {"tool_use_id": "t9", "tool": "Bash", "input": {"command": "gh run watch 123"}, "started_at_ms": 1_796_742_000_000_i64}}}));
        let held = wait_for(|| row(&db, &id).running_call).await;
        assert_eq!((held.summary.as_str(), held.started_at.as_str()), ("gh run watch 123", "2026-12-08T15:00:00.000Z"));
        peer.emit(json!({"type": "live", "sessionId": id, "event": {"kind": "tool_running", "call": null}}));
        wait_for(|| row(&db, &id).running_call.is_none().then_some(())).await;

        // The turn ends with a shell a subagent started still running: background, with the task kept, and no news yet.
        working(&peer);
        wait_for(|| (row(&db, &id).state == SessionState::Working).then_some(())).await;
        SessionService::new(&db).mark_seen(&id).unwrap();
        peer.emit(json!({"type": "live", "sessionId": id, "event": {"kind": "tasks_running", "tasks": [task("b7", "make ci-local", Some("a1"))]}}));
        peer.emit(json!({"type": "live", "sessionId": id, "event": {"kind": "queue_changed", "items": [{"id": "q1", "text": "also fix the lint", "attachments": 0, "queued_at": "2026-12-08T10:05:00Z"}], "held": false}}));
        peer.emit(json!({"type": "state", "sessionId": id, "state": "background"}));
        let resting = wait_for(|| Some(row(&db, &id)).filter(|s| s.state == SessionState::Background && !s.background_tasks.is_empty())).await;
        assert_eq!((resting.background_tasks[0].description.as_str(), resting.background_tasks[0].parent_task_id.as_deref(), resting.changed_since_seen), ("make ci-local", Some("a1"), false));

        // The process dies with it running: a stop that lists it, and the queue outlives the process.
        peer.emit(json!({"type": "closed", "sessionId": id, "reason": "process_exit", "state": "background", "busy": false, "error": "Claude Code process exited with code 1",
            "queue": [{"id": "q1", "text": "also fix the lint", "attachments": 0, "queued_at": "2026-12-08T10:05:00Z"}], "tasks": [task("b7", "make ci-local", Some("a1"))], "pending": []}));
        wait_for(|| (cause(&db) == Some(StopCause::ProcessLost)).then_some(())).await;
        let lost = row(&db, &id);
        assert!(lost.background_tasks.is_empty() && lost.stop.as_ref().unwrap().retry_at.is_some() && !service.claude.as_ref().unwrap().is_live(&id));

        // While it is stopped, the queue the user had is still there to see and to take back.
        let saved = service.queue(&id).await.unwrap();
        assert_eq!(saved.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["also fix the lint"]);

        // The next message sends that queue first, as the user's own message carrying what happened
        // (the cause, the tool call cut short, the task that died), then the new message queued behind it.
        service.send(&id, "go on", crate::types::MessageSender::User).await.unwrap();
        let first = next(&mut peer, "send").await;
        assert_eq!((first["text"].as_str(), first.get("queue")), (Some("also fix the lint"), None), "it starts the turn");
        let note = first["context"].as_str().unwrap();
        for part in ["the Claude Code process running you ended unexpectedly (Claude Code process exited with code 1)", "may not have finished: Bash: make ci-local", "- make ci-local [local_bash]"] {
            assert!(note.contains(part), "missing {part:?} in:\n{note}");
        }
        assert!(!note.contains("also fix the lint"), "the queued message is sent, not retold");
        let then = next(&mut peer, "send").await;
        assert_eq!((then["text"].as_str(), then["queue"].as_bool(), then.get("context").and_then(|c| c.as_str())), (Some("go on"), Some(true), None));
        assert!(NextTurnService::new(&db).queued(&id).unwrap().is_empty(), "each queued message leaves the saved queue once sent");
        assert!(row(&db, &id).stop.unwrap().acknowledged_at.is_some(), "told once");

        // Hibernated at rest is no stop; the app quitting mid-turn is, and resumes on the next pass.
        working(&peer);
        peer.emit(json!({"type": "closed", "sessionId": id, "reason": "idle", "state": "idle", "queue": [], "tasks": [], "pending": []}));
        peer.emit(json!({"type": "closed", "sessionId": id, "reason": "shutdown", "state": "working", "queue": [], "tasks": [], "pending": []}));
        wait_for(|| (cause(&db) == Some(StopCause::AppStopped)).then_some(())).await;
        assert_eq!(row(&db, &id).state, SessionState::Idle);

        // The sidecar itself dies under a working session.
        service.send(&id, "again", crate::types::MessageSender::User).await.unwrap();
        working(&peer);
        wait_for(|| (row(&db, &id).state == SessionState::Working).then_some(())).await;
        peer.emit(json!({"type": SIDECAR_EXITED, "sessionId": ""}));
        wait_for(|| (cause(&db) == Some(StopCause::ProcessLost)).then_some(())).await;
        assert_eq!(row(&db, &id).stop.unwrap().detail.as_deref(), Some("the Claude sidecar exited"));
    }

    #[tokio::test]
    async fn the_start_sweep_stops_what_the_app_left_at_work_and_a_late_answer_resumes_it() {
        let (service, mut peer, dir, db) = service();
        for id in ["asking", "working", "terminal", "resting"] {
            transcript(dir.path(), id);
        }
        put(&db, "asking", SessionOrigin::App, SessionState::Waiting);
        put(&db, "working", SessionOrigin::App, SessionState::Background);
        put(&db, "terminal", SessionOrigin::Terminal, SessionState::Working);
        put(&db, "resting", SessionOrigin::App, SessionState::Idle);
        let inbox = InboxService::new(&db);
        let question = inbox
            .create(NewInboxItem { kind: InboxKind::Question, session_id: Some("asking".into()), work_item_id: None, title: "Which db?".into(), body: String::new(), payload: json!({"source": crate::service::ADAPTER_SOURCE, "request_id": "r1"}) })
            .unwrap();

        assert_eq!(service.sweep_stopped().unwrap(), 2);
        let (asking, working) = (row(&db, "asking").stop.unwrap(), row(&db, "working").stop.unwrap());
        assert_eq!((asking.cause, asking.retry_at.is_some(), working.cause, working.retry_at.is_some()), (StopCause::AppStopped, false, StopCause::AppStopped, true), "the one asking waits for its answer");
        assert!(row(&db, "terminal").stop.is_none() && row(&db, "resting").stop.is_none(), "not this app's, or at rest");
        assert_eq!(inbox.get(&question).unwrap().unwrap().state, InboxState::Open, "the question stays answerable");

        // The retry pass resumes the one that was working, with the note.
        assert_eq!(service.retry_due().await.unwrap(), ["working"]);
        let resumed = next(&mut peer, "send").await;
        assert_eq!((resumed["sessionId"].as_str(), resumed["text"].as_str()), (Some("working"), Some(RESUME_TEXT)));
        assert!(resumed["context"].as_str().unwrap().contains("Agent Workspace quit while you were working"));
        assert!(service.retry_due().await.unwrap().is_empty(), "claimed once");

        // The answer comes after the process that asked is gone: it goes with the turn that resumes the session.
        service.answer_inbox_with_note(&question, &json!({"type": "answers", "answers": {"Which db?": "SQLite"}}), Some("use WAL mode")).await.unwrap();
        let answered = next(&mut peer, "send").await;
        let note = answered["context"].as_str().unwrap();
        assert_eq!(answered["sessionId"], "asking");
        assert!(note.contains("The user answered: Which db? → SQLite. Their note: use WAL mode") && note.contains("quit while you were working"), "{note}");
        assert_eq!(inbox.get(&question).unwrap().unwrap().state, InboxState::Answered);
        assert!(service.retry_now("resting").await.unwrap_err().to_string().contains("no retry pending"));
    }

    #[tokio::test]
    async fn resume_now_on_a_pending_retry_resumes_the_session_once() {
        let (service, mut peer, dir, db) = service();
        transcript(dir.path(), "waiting");
        put(&db, "waiting", SessionOrigin::App, SessionState::Idle);
        SessionLifecycle::new(&db).stop("waiting", &Stop { cause: cockpit_core::types::StopCause::TurnFailed, detail: None, retry: cockpit_core::lifecycle::Retry::Backoff }).unwrap();
        assert!(row(&db, "waiting").stop.unwrap().retry_at.is_some());
        let (a, b) = tokio::join!(service.retry_now("waiting"), service.retry_now("waiting"));
        assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(), 1, "{a:?} {b:?}");
        assert_eq!(next(&mut peer, "send").await["sessionId"], "waiting");
        assert!(peer.requests.try_recv().is_err(), "one resume, not two");
    }

    #[tokio::test]
    async fn resume_now_that_fails_puts_the_retry_back() {
        let (service, _peer, _dir, db) = service();
        // No transcript: the resume cannot be sent.
        put(&db, "nolog", SessionOrigin::App, SessionState::Idle);
        SessionLifecycle::new(&db).stop("nolog", &Stop { cause: cockpit_core::types::StopCause::TurnFailed, detail: None, retry: cockpit_core::lifecycle::Retry::Backoff }).unwrap();
        let before = row(&db, "nolog").stop.unwrap().retry_at;
        assert!(before.is_some());
        assert!(service.retry_now("nolog").await.is_err());
        assert_eq!(row(&db, "nolog").stop.unwrap().retry_at, before);
    }

    #[tokio::test]
    async fn a_parent_hears_when_its_child_finishes_or_stops_and_stopping_it_stops_the_child() {
        let (service, mut peer, dir, db) = service();
        let _bridge = service.spawn_bridge();
        transcript(dir.path(), "parent");
        put(&db, "parent", SessionOrigin::App, SessionState::Idle);
        put(&db, "child-1", SessionOrigin::App, SessionState::Working);
        let children = ChildService::new(&db);
        let child = children.request(&crate::children::types::NewChild { parent_session_id: "parent".into(), task: "review the diff".into(), ..Default::default() }, None, crate::routing::types::ModelSource::Agent).unwrap();
        children.claim(Some(&child.id)).unwrap().unwrap();
        children.started(&child.id, "child-1", &cockpit_core::project::Worktree { workspace_id: "ws".into(), path: "/wt".into(), branch: "child/x".into() }).unwrap();

        // The pull request it opened in that turn is in its transcript, read when the news goes out.
        transcript(dir.path(), "child-1");
        let record = json!({"type": "pr-link", "sessionId": "child-1", "prNumber": 7, "prUrl": "https://github.com/acme/web/pull/7", "prRepository": "acme/web", "timestamp": "2026-12-11T10:00:00Z"});
        let path = dir.path().join("projects").join("-work-app").join("child-1.jsonl");
        std::fs::write(&path, std::fs::read_to_string(&path).unwrap() + &record.to_string() + "\n").unwrap();

        peer.emit(json!({"type": "finished", "sessionId": "child-1", "ok": true, "result": "Two issues found."}));
        let told = next(&mut peer, "send").await;
        assert_eq!((told["sessionId"].as_str(), told["queue"].as_bool()), (Some("parent"), Some(true)));
        assert!(told["context"].as_str().unwrap().contains("Child session \"review the diff\" (child-1) finished its turn. Its last message:\nTwo issues found.\nIts pull requests: https://github.com/acme/web/pull/7"), "{told}");

        peer.emit(json!({"type": "state", "sessionId": "child-1", "state": "working"}));
        peer.emit(json!({"type": "closed", "sessionId": "child-1", "reason": "process_exit", "state": "working", "error": "exit 1", "queue": [], "tasks": [], "pending": []}));
        let told = next(&mut peer, "send").await;
        let context = told["context"].as_str().unwrap();
        assert!(context.contains("(child-1) stopped (process_lost): exit 1.") && context.ends_with("\nIts pull requests: https://github.com/acme/web/pull/7"), "{told}");
        let listed = children.list("parent").unwrap();
        assert_eq!((listed[0].result.as_deref(), listed[0].stop.as_ref().map(|s| s.cause)), (None, Some(StopCause::ProcessLost)), "a failed child's result is its stop, not its last message");

        // Stopping the parent stops the child that is at work.
        put(&db, "child-1", SessionOrigin::App, SessionState::Working);
        assert_eq!(service.interrupt_tree("parent").await.unwrap(), ["parent", "child-1"]);
        assert_eq!((next(&mut peer, "interrupt").await["sessionId"].as_str(), next(&mut peer, "interrupt").await["sessionId"].as_str()), (Some("parent"), Some("child-1")));
    }

    #[tokio::test]
    async fn a_session_watching_checks_is_told_once_how_they_finished() {
        let (service, mut peer, dir, db) = service();
        transcript(dir.path(), "watcher");
        put(&db, "watcher", SessionOrigin::App, SessionState::Idle);
        let watches = CheckWatchService::new(&db);
        let watch = watches.watch("watcher", "https://github.com/acme/app/pull/7").unwrap();
        let outcome = "The checks of https://github.com/acme/app/pull/7 finished: 1 of 2 failed (test).";
        service.settle_check_watch(&watch, outcome).await.unwrap();
        let told = next(&mut peer, "send").await;
        assert_eq!((told["sessionId"].as_str(), told["text"].as_str()), (Some("watcher"), Some(CHECKS_NEWS_TEXT)));
        assert!(told["context"].as_str().unwrap().contains(outcome), "{told}");
        assert!(watches.list().unwrap().is_empty(), "the watch is gone once told");

        // The same watch read again (a later poll) tells nothing more.
        service.settle_check_watch(&watch, outcome).await.unwrap();
        assert!(NextTurnService::new(&db).pending("watcher").unwrap().is_empty());
        assert!(tokio::time::timeout(Duration::from_millis(200), next(&mut peer, "send")).await.is_err(), "one turn, not two");

        // A session that is not open keeps the news for its next turn.
        put(&db, "gone", SessionOrigin::App, SessionState::Done);
        let watch = watches.watch("gone", "https://github.com/acme/app/pull/8").unwrap();
        service.settle_check_watch(&watch, "The checks of https://github.com/acme/app/pull/8 passed.").await.unwrap();
        assert_eq!(NextTurnService::new(&db).pending("gone").unwrap().iter().map(|(_, kind, text)| (*kind, text.as_str())).collect::<Vec<_>>(), [(NoteKind::Notice, "The checks of https://github.com/acme/app/pull/8 passed.")]);
        assert!(watches.list().unwrap().is_empty());
    }
}
