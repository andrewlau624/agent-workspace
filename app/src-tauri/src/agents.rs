//! Tauri commands backed by `cockpit_agents`: parse → service → shape. No logic here.
use crate::commands::{shape, CmdResult};
use crate::types::StartSessionRequest;
use cockpit_agents::claude::owner::SessionOwner;
use anyhow::Context;
use cockpit_agents::claude::transcript::FollowFrom;
use cockpit_agents::claude::transcript::Checkpoint;
use cockpit_agents::compose::{FileSuggestion, PromptEntry};
use cockpit_agents::live::{AccountInfo, CommandList, LiveEvent, LiveState, McpServerDetail, QueuedMessage, RewindOptions, RewindOutcome, RewindPreview, TaskOutput};
use cockpit_agents::types::{AgentEvent, Attachment, Message, SendOutcome, StartOpts, TodoItem};
use cockpit_agents::changes::SessionChanges;
use cockpit_agents::AgentService;
use cockpit_core::attention::record_problem;
use cockpit_core::sessions::{Session, SessionSeen, SessionService};
use cockpit_core::types::{Harness, SessionOrigin, SessionState};
use cockpit_core::Db;
use cockpit_ops::work_items::SessionPlace;
use futures::StreamExt;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::async_runtime::JoinHandle;
use tauri::ipc::Channel;
use tauri::{Manager, State};

pub type Agents = Arc<AgentService>;

/// Live transcript streams, keyed by the id of the channel they feed. Aborting the task drops the
/// stream, which stops the transcript tail behind it.
#[derive(Default)]
pub struct Follows(Mutex<HashMap<u32, JoinHandle<()>>>);

/// Messages go to the UI in batches, so opening a long transcript is a few IPC messages, not thousands.
const FOLLOW_BATCH: usize = 512;
/// A canvas preview shows the last few lines said: the end of the transcript is enough.
const PREVIEW_TAIL_BYTES: u64 = 512 * 1024;
/// How often a session whose transcript file does not exist yet is looked for again.
const TRANSCRIPT_WAIT: Duration = Duration::from_millis(300);
/// Live events that are ready together go to the UI as one IPC message.
const LIVE_BATCH: usize = 64;
const FILE_SUGGEST_LIMIT: usize = 30;
const PROMPT_HISTORY_LIMIT: usize = 100;

/// Runs this crate's migrations, starts the adapters and the event bridge. Called once from `lib.rs` setup.
pub fn init(app: &mut tauri::App, db: &Db) -> anyhow::Result<()> {
    cockpit_agents::init(db)?;
    // Every session's next turn is told what changed in its project (checks, reviews, links).
    let service: Agents = Arc::new(AgentService::discover(db.clone())?.with_session_notes(Arc::new(cockpit_ops::work_items::ProjectNotes::new(db.clone()))));
    // Sessions the last run left at work lost their process when it stopped: recorded as stopped
    // (`app_stopped`), and resumed by the retry pass (`background.rs`).
    if let Err(e) = service.sweep_stopped() {
        db.log_error("app.agents.sweep", &format!("{e:#}"));
    }
    // The bridge spawns onto the current tokio runtime: adapter events → session rows and inbox items,
    // answered inbox items → replies to the waiting agent.
    tauri::async_runtime::block_on(async { service.spawn_bridge() });
    app.manage(service);
    app.manage(Follows::default());
    Ok(())
}

/// Stops the Claude sidecar. Its sessions stay resumable on disk.
pub fn shutdown(app: &tauri::AppHandle) {
    let service = app.state::<Agents>().inner().clone();
    tauri::async_runtime::block_on(async move { service.shutdown().await });
}

#[tauri::command]
pub async fn transcript_messages(agents: State<'_, Agents>, session_id: String) -> CmdResult<Vec<Message>> {
    shape(agents.messages(&session_id).await)
}

/// The latest messages of a session, from the end of its transcript only (`PREVIEW_TAIL_BYTES`).
#[tauri::command]
pub async fn transcript_tail(agents: State<'_, Agents>, session_id: String) -> CmdResult<Vec<Message>> {
    shape(agents.tail_messages(&session_id, PREVIEW_TAIL_BYTES).await)
}

/// The transcript, then every new message, in batches over `on_messages` until `transcript_unfollow`.
/// Claude Code sessions are read from their transcript file (so terminal sessions are live too);
/// OpenCode sessions from the server's history plus its event stream.
/// `tail_bytes`: start that far before the end of the transcript file instead of at its beginning;
/// the answer is how many bytes of earlier conversation were left out (0 = everything is sent).
#[tauri::command]
pub async fn transcript_follow(agents: State<'_, Agents>, follows: State<'_, Follows>, session_id: String, tail_bytes: Option<u64>, on_messages: Channel<Vec<Message>>) -> CmdResult<u64> {
    let service = agents.inner().clone();
    let harness = shape(service.harness_of(&session_id))?;
    let from = match tail_bytes {
        Some(bytes) if harness == Harness::ClaudeCode => FollowFrom::Tail(bytes),
        _ => FollowFrom::Start,
    };
    let skipped = match from {
        FollowFrom::Tail(bytes) => service.transcript_len(&session_id).saturating_sub(bytes),
        _ => 0,
    };
    let key = on_messages.id();
    let task = tauri::async_runtime::spawn(async move {
        let stream = match harness {
            Harness::ClaudeCode => loop {
                // A session started a moment ago has no transcript file until its first message is written.
                match service.follow(&session_id, from) {
                    Ok(stream) => break stream,
                    Err(_) => tokio::time::sleep(TRANSCRIPT_WAIT).await,
                }
            },
            Harness::Opencode => {
                let live = service.subscribe();
                let history = service.messages(&session_id).await.unwrap_or_default();
                let id = session_id.clone();
                let live = live.filter_map(move |event| {
                    let keep = match event {
                        AgentEvent::Message { session_id, message } if session_id == id => Some(message),
                        _ => None,
                    };
                    async move { keep }
                });
                futures::stream::iter(history).chain(live).boxed()
            }
        };
        let mut batches = stream.ready_chunks(FOLLOW_BATCH);
        while let Some(batch) = batches.next().await {
            if on_messages.send(batch).is_err() {
                return;
            }
        }
    });
    let mut follows = follows.0.lock().unwrap();
    // A follow that ended by itself (its page went away without unfollowing) leaves nothing behind.
    follows.retain(|_, task| !task.inner().is_finished());
    if let Some(old) = follows.insert(key, task) {
        old.abort();
    }
    Ok(skipped)
}

#[tauri::command]
pub async fn transcript_unfollow(follows: State<'_, Follows>, channel_id: u32) -> CmdResult<()> {
    if let Some(task) = follows.0.lock().unwrap().remove(&channel_id) {
        task.abort();
    }
    Ok(())
}

/// The derived name of every session that has one, by session id: Claude Code's own title (its
/// generated one, or the one set with `/rename`), else the first prompt. A title the user set in
/// the app (`Session.title`) wins over it. Reads only the transcripts that changed since the last call.
#[tauri::command]
pub async fn session_prompts(agents: State<'_, Agents>) -> CmdResult<HashMap<String, String>> {
    let service = agents.inner().clone();
    match tauri::async_runtime::spawn_blocking(move || service.refresh_names()).await {
        Ok(names) => shape(names),
        Err(e) => Err(format!("reading session names failed: {e}")),
    }
}

/// Who has the session open: this app, a terminal (with its process id), or nobody. A session
/// open in a terminal cannot be continued here until it ends there; any other is resumed in place.
#[tauri::command]
pub async fn session_owner(agents: State<'_, Agents>, session_id: String) -> CmdResult<SessionOwner> {
    shape(agents.owner(&session_id))
}

/// `~/x` → the home directory; `None` → a fresh scratch folder under the cockpit home.
pub(crate) fn session_dir(cwd: Option<&str>) -> anyhow::Result<PathBuf> {
    let dir = match cwd.map(str::trim).filter(|c| !c.is_empty()) {
        Some(cwd) => match cwd.strip_prefix('~') {
            Some(rest) => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(rest.trim_start_matches('/')),
            None => PathBuf::from(cwd),
        },
        None => {
            let dir = cockpit_core::paths::scratch().join(cockpit_core::new_id());
            std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
            dir
        }
    };
    dir.canonicalize().with_context(|| format!("{} is not a folder on this Mac", dir.display()))
}

/// The worktree a session was asked to run in: its folder, repo and branch (ops owns the table, read only here).
fn workspace_place(db: &Db, workspace_id: &str) -> anyhow::Result<SessionPlace> {
    use rusqlite::OptionalExtension;
    let found = db.conn()?.query_row("SELECT path, repo, branch FROM workspaces WHERE id = ?1", [workspace_id], |r| Ok(SessionPlace { cwd: r.get(0)?, workspace_id: Some(workspace_id.to_owned()), repo: r.get(1)?, branch: r.get(2)?, ..Default::default() })).optional()?;
    found.with_context(|| format!("no workspace {workspace_id}"))
}

fn session_row(db: &Db, id: &str) -> anyhow::Result<Session> {
    SessionService::new(db).get(id)?.with_context(|| format!("session {id} has no row"))
}

/// `errors.origin` of what went wrong setting up a new session's place.
const PLACE_PROBLEM: &str = "session.place";

#[tauri::command]
pub async fn session_start(db: State<'_, Db>, agents: State<'_, Agents>, request: StartSessionRequest) -> CmdResult<Session> {
    let mut request = request;
    request.check_folder()?;
    let workspace = match &request.workspace_id {
        Some(workspace) => Some(shape(workspace_place(&db, workspace))?),
        None => None,
    };
    // A worktree named without a folder: the session runs in it.
    if request.cwd.is_none() {
        request.cwd = workspace.as_ref().and_then(|w| w.cwd.clone());
    }
    // A project's session with no folder named starts where the project works.
    let mut place = workspace.unwrap_or_default();
    if let Some(item) = request.project_to_place().map(str::to_owned) {
        place = crate::ops::project_place_for_session(db.inner().clone(), item).await?;
        request.cwd = place.cwd.clone();
        request.workspace_id = place.workspace_id.clone();
        request.additional_dirs.extend(place.additional_dirs.clone());
    }
    let dir = shape(session_dir(request.cwd.as_deref()))?;
    // The session is told what its project is about: tickets, pull requests, sources, artifacts, and where it runs.
    let brief = match &request.work_item_id {
        Some(item) => {
            let here = SessionPlace { cwd: request.cwd.is_some().then(|| dir.to_string_lossy().into_owned()), additional_dirs: request.additional_dirs.clone(), ..place.clone() };
            Some(crate::ops::project_brief_for_session(db.inner().clone(), item.clone(), here).await?)
        }
        None => None,
    };
    let opening_only = request.prompt.trim().is_empty() && request.attachments.is_empty();
    let (context, env) = brief.map(|b| (Some(b.text), b.env)).unwrap_or_default();
    let opts = StartOpts { model: request.model, permission_mode: request.permission_mode, additional_dirs: request.additional_dirs, attachments: request.attachments, connectors_off: request.connectors_off, policy_project: request.work_item_id.clone(), context, env, ..Default::default() };
    let id = shape(cockpit_agents::profiles::start(&agents, &db, request.profile_id.as_deref(), request.harness, &dir, &request.prompt, opts).await)?;
    let sessions = SessionService::new(&db);
    // What could not be set up (a repo with no linked clone) is the session's problem: the attention feed
    // shows it as a banner in the session, with its remedy. The agent hears it in its brief.
    for warning in &place.warnings {
        shape(record_problem(&db, PLACE_PROBLEM, warning, Some(&id), request.work_item_id.as_deref()))?;
    }
    if opening_only {
        // Opened without a first message: no turn is running, and no state event will say so.
        let cwd = dir.to_string_lossy();
        shape(sessions.seen(&SessionSeen { id: &id, harness: request.harness, origin: SessionOrigin::App, state: SessionState::Idle, cwd: Some(&cwd), transcript_path: None }))?;
    }
    for (column, value) in [("work_item_id", &request.work_item_id), ("workspace_id", &request.workspace_id), ("repo", &place.repo), ("branch", &place.branch)] {
        if let Some(value) = value {
            shape(sessions.set_field(&id, column, Some(value)))?;
        }
    }
    shape(session_row(&db, &id))
}

/// Sends a message from the composer, with images or PDFs. While a turn runs it is queued and
/// sent when the turn ends (`SendOutcome::queued`).
#[tauri::command]
pub async fn session_send(agents: State<'_, Agents>, session_id: String, text: String, attachments: Option<Vec<Attachment>>) -> CmdResult<SendOutcome> {
    shape(agents.send_message(&session_id, &text, &attachments.unwrap_or_default()).await)
}

/// Every live event of the session from now on, in batches over `on_events` until
/// `session_live_unfollow`: streamed text, activity, limits, subagents, the queue.
#[tauri::command]
pub async fn session_live_follow(agents: State<'_, Agents>, follows: State<'_, Follows>, session_id: String, on_events: Channel<Vec<LiveEvent>>) -> CmdResult<()> {
    let mut batches = agents.live_events(&session_id).ready_chunks(LIVE_BATCH);
    let key = on_events.id();
    let task = tauri::async_runtime::spawn(async move {
        while let Some(batch) = batches.next().await {
            if on_events.send(batch).is_err() {
                return;
            }
        }
    });
    if let Some(old) = follows.0.lock().unwrap().insert(key, task) {
        old.abort();
    }
    Ok(())
}

#[tauri::command]
pub async fn session_live_unfollow(follows: State<'_, Follows>, channel_id: u32) -> CmdResult<()> {
    transcript_unfollow(follows, channel_id).await
}

/// What a view that opens in the middle of a turn missed: the text being streamed, the queue, running tasks.
#[tauri::command]
pub async fn session_live_state(agents: State<'_, Agents>, session_id: String) -> CmdResult<LiveState> {
    shape(agents.live_state(&session_id).await)
}

#[tauri::command]
pub async fn session_queue(agents: State<'_, Agents>, session_id: String) -> CmdResult<Vec<QueuedMessage>> {
    shape(agents.queue(&session_id).await)
}

#[tauri::command]
pub async fn session_queue_remove(agents: State<'_, Agents>, session_id: String, queue_id: String) -> CmdResult<bool> {
    shape(agents.queue_remove(&session_id, &queue_id).await)
}

#[tauri::command]
pub async fn session_queue_send_now(agents: State<'_, Agents>, session_id: String, queue_id: String) -> CmdResult<Option<String>> {
    shape(agents.queue_send_now(&session_id, &queue_id).await)
}

/// The slash menu: commands, skills and agents of a session, or of a folder before one exists.
#[tauri::command]
pub async fn session_commands(agents: State<'_, Agents>, session_id: Option<String>, cwd: Option<String>) -> CmdResult<CommandList> {
    let dir = match cwd.as_deref() {
        Some(cwd) => Some(shape(session_dir(Some(cwd)))?),
        None => None,
    };
    shape(agents.commands(session_id.as_deref(), dir.as_deref()).await)
}

#[tauri::command]
pub async fn session_account(agents: State<'_, Agents>, session_id: Option<String>) -> CmdResult<AccountInfo> {
    shape(agents.account(session_id.as_deref()).await)
}

#[tauri::command]
pub async fn session_mcp_servers(agents: State<'_, Agents>, session_id: String) -> CmdResult<Option<Vec<McpServerDetail>>> {
    shape(agents.mcp_servers(&session_id).await)
}

#[tauri::command]
pub async fn session_plan_usage(agents: State<'_, Agents>, session_id: String) -> CmdResult<serde_json::Value> {
    shape(agents.plan_usage(&session_id).await)
}

#[tauri::command]
pub async fn session_stop_task(agents: State<'_, Agents>, session_id: String, task_id: String) -> CmdResult<bool> {
    shape(agents.stop_task(&session_id, &task_id).await)
}

/// The end of what a background shell or Monitor of the session wrote, by its task id.
#[tauri::command]
pub async fn session_task_output(agents: State<'_, Agents>, session_id: String, task_id: String) -> CmdResult<TaskOutput> {
    shape(agents.task_output(&session_id, &task_id).await)
}

#[tauri::command]
pub async fn session_background_task(agents: State<'_, Agents>, session_id: String, tool_use_id: Option<String>) -> CmdResult<bool> {
    shape(agents.background_task(&session_id, tool_use_id.as_deref()).await)
}

#[tauri::command]
pub async fn session_compact(agents: State<'_, Agents>, session_id: String, instructions: Option<String>) -> CmdResult<SendOutcome> {
    shape(agents.compact(&session_id, instructions.as_deref()).await)
}

#[tauri::command]
pub async fn session_checklist(agents: State<'_, Agents>, session_id: String) -> CmdResult<Vec<TodoItem>> {
    shape(agents.checklist(&session_id).await)
}

#[tauri::command]
pub async fn session_subagent_messages(agents: State<'_, Agents>, session_id: String, tool_use_id: String) -> CmdResult<Vec<Message>> {
    shape(agents.subagent_messages(&session_id, &tool_use_id).await)
}

#[tauri::command]
pub async fn session_checkpoints(agents: State<'_, Agents>, session_id: String) -> CmdResult<Vec<Checkpoint>> {
    let service = agents.inner().clone();
    match tauri::async_runtime::spawn_blocking(move || service.checkpoints(&session_id)).await {
        Ok(checkpoints) => shape(checkpoints),
        Err(e) => Err(format!("reading checkpoints failed: {e}")),
    }
}

#[tauri::command]
pub async fn session_rewind_preview(agents: State<'_, Agents>, session_id: String, message_id: String) -> CmdResult<RewindPreview> {
    shape(agents.rewind_preview(&session_id, &message_id).await)
}

#[tauri::command]
pub async fn session_rewind(agents: State<'_, Agents>, session_id: String, message_id: String, options: RewindOptions) -> CmdResult<RewindOutcome> {
    shape(agents.rewind(&session_id, &message_id, options).await)
}

/// Files and folders under `cwd` that match `query`, for `@` mentions.
#[tauri::command]
pub async fn file_suggest(agents: State<'_, Agents>, cwd: String, query: String, limit: Option<usize>) -> CmdResult<Vec<FileSuggestion>> {
    let dir = shape(session_dir(Some(&cwd)))?;
    shape(agents.file_suggest(&dir, &query, limit.unwrap_or(FILE_SUGGEST_LIMIT)).await)
}

/// The prompts sent from the app in `cwd`, newest first.
#[tauri::command]
pub async fn prompt_history(agents: State<'_, Agents>, cwd: String, query: Option<String>, limit: Option<usize>) -> CmdResult<Vec<PromptEntry>> {
    let dir = shape(session_dir(Some(&cwd)))?;
    shape(agents.prompt_history(&dir.to_string_lossy(), query.as_deref(), limit.unwrap_or(PROMPT_HISTORY_LIMIT)))
}

/// Reopens a session the sidecar is not hosting (after an app restart, or one that ended in a terminal).
#[tauri::command]
pub async fn session_resume(agents: State<'_, Agents>, session_id: String) -> CmdResult<()> {
    shape(agents.resume(&session_id).await)
}

/// What the session's working folder has changed, from git. No folder or no repository is an empty answer.
#[tauri::command]
pub async fn session_changes(db: State<'_, Db>, session_id: String) -> CmdResult<SessionChanges> {
    let Some(cwd) = shape(SessionService::new(&db).get(&session_id))?.and_then(|s| s.cwd) else { return Ok(SessionChanges::default()) };
    match tauri::async_runtime::spawn_blocking(move || cockpit_agents::changes::session_changes(std::path::Path::new(&cwd))).await {
        Ok(changes) => shape(changes),
        Err(e) => Err(format!("reading changes failed: {e}")),
    }
}

/// The fork gets its own row, in the same place and on the same work item as the session it came from, which it names as its parent.
/// With `up_to_message_id` (Claude Code) the fork ends at that message: "branch from here".
#[tauri::command]
pub async fn session_fork(db: State<'_, Db>, agents: State<'_, Agents>, session_id: String, up_to_message_id: Option<String>) -> CmdResult<Session> {
    let id = match up_to_message_id.as_deref() {
        Some(up_to) => shape(agents.fork_at(&session_id, Some(up_to)).await)?,
        None => shape(agents.fork(&session_id).await)?,
    };
    let sessions = SessionService::new(&db);
    let parent = shape(sessions.get(&session_id))?;
    let harness = shape(agents.harness_of(&session_id))?;
    let cwd = parent.as_ref().and_then(|p| p.cwd.as_deref());
    shape(sessions.seen(&SessionSeen { id: &id, harness, origin: SessionOrigin::App, state: SessionState::Idle, cwd, transcript_path: None }))?;
    shape(sessions.set_field(&id, "parent_session_id", Some(&session_id)))?;
    if let Some(parent) = &parent {
        for (column, value) in [("work_item_id", &parent.work_item_id), ("workspace_id", &parent.workspace_id), ("repo", &parent.repo), ("branch", &parent.branch), ("model", &parent.model)] {
            if value.is_some() {
                shape(sessions.set_field(&id, column, value.as_deref()))?;
            }
        }
        let title = parent.title.as_deref().map(|t| format!("{t} (fork)"));
        if title.is_some() {
            shape(sessions.set_field(&id, "title", title.as_deref()))?;
        }
    }
    shape(session_row(&db, &id))
}

#[tauri::command]
pub async fn session_interrupt(agents: State<'_, Agents>, session_id: String) -> CmdResult<()> {
    shape(agents.interrupt(&session_id).await)
}

/// "Resume now" on a session whose retry is pending: resumed at once, with the note on what stopped it.
#[tauri::command]
pub async fn session_retry_now(agents: State<'_, Agents>, session_id: String) -> CmdResult<Session> {
    shape(agents.retry_now(&session_id).await)
}

/// One retry pass (`background.rs`): resumes the sessions whose retry is due.
pub fn retry_due(app: &tauri::AppHandle) -> anyhow::Result<()> {
    let service = app.state::<Agents>().inner().clone();
    tauri::async_runtime::block_on(async move { service.retry_due().await }).map(drop)
}
