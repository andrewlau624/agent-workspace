//! Tauri commands backed by `cockpit_agents`: parse → service → shape. No logic here.
use crate::commands::{shape, CmdResult};
use crate::types::StartSessionRequest;
use cockpit_agents::claude::owner::SessionOwner;
use anyhow::Context;
use cockpit_agents::claude::transcript::FollowFrom;
use cockpit_agents::types::{AgentEvent, Message, StartOpts};
use cockpit_agents::AgentService;
use cockpit_core::sessions::{Session, SessionSeen, SessionService};
use cockpit_core::types::{Harness, SessionOrigin, SessionState};
use cockpit_core::Db;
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

/// Runs this crate's migrations, starts the adapters and the event bridge. Called once from `lib.rs` setup.
pub fn init(app: &mut tauri::App, db: &Db) -> anyhow::Result<()> {
    cockpit_agents::init(db)?;
    let service: Agents = Arc::new(AgentService::discover(db.clone())?);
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
            let dir = cockpit_core::paths::home().join("scratch").join(cockpit_core::new_id());
            std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
            dir
        }
    };
    dir.canonicalize().with_context(|| format!("{} is not a folder on this Mac", dir.display()))
}

fn workspace_place(db: &Db, workspace_id: &str) -> anyhow::Result<Option<(Option<String>, Option<String>)>> {
    use rusqlite::OptionalExtension;
    Ok(db.conn()?.query_row("SELECT repo, branch FROM workspaces WHERE id = ?1", [workspace_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

fn session_row(db: &Db, id: &str) -> anyhow::Result<Session> {
    SessionService::new(db).get(id)?.with_context(|| format!("session {id} has no row"))
}

#[tauri::command]
pub async fn session_start(db: State<'_, Db>, agents: State<'_, Agents>, request: StartSessionRequest) -> CmdResult<Session> {
    let mut request = request;
    // A project's session with no folder named starts where the project works.
    if let (Some(item), None, None) = (request.work_item_id.clone(), &request.cwd, &request.workspace_id) {
        let place = crate::ops::project_place_for_session(db.inner().clone(), item).await?;
        request.cwd = place.cwd;
        request.workspace_id = place.workspace_id;
        request.additional_dirs.extend(place.additional_dirs);
    }
    let dir = shape(session_dir(request.cwd.as_deref()))?;
    // A session on a work item's worktree carries the workspace's repo and branch (ops owns the table, read only here).
    let place: Option<(Option<String>, Option<String>)> = match &request.workspace_id {
        Some(workspace) => shape(workspace_place(&db, workspace))?,
        None => None,
    };
    let opts = StartOpts { model: request.model, permission_mode: request.permission_mode, additional_dirs: request.additional_dirs, ..Default::default() };
    let id = shape(agents.start(request.harness, &dir, &request.prompt, opts).await)?;
    let sessions = SessionService::new(&db);
    if request.prompt.trim().is_empty() {
        // Opened without a first message: no turn is running, and no state event will say so.
        let cwd = dir.to_string_lossy();
        shape(sessions.seen(&SessionSeen { id: &id, harness: request.harness, origin: SessionOrigin::App, state: SessionState::Idle, cwd: Some(&cwd), transcript_path: None }))?;
    }
    if let Some(item) = &request.work_item_id {
        shape(sessions.set_field(&id, "work_item_id", Some(item)))?;
    }
    if let Some(workspace) = &request.workspace_id {
        shape(sessions.set_field(&id, "workspace_id", Some(workspace)))?;
    }
    if let Some((repo, branch)) = place {
        for (column, value) in [("repo", repo), ("branch", branch)] {
            if value.is_some() {
                shape(sessions.set_field(&id, column, value.as_deref()))?;
            }
        }
    }
    shape(session_row(&db, &id))
}

#[tauri::command]
pub async fn session_send(agents: State<'_, Agents>, session_id: String, text: String) -> CmdResult<()> {
    shape(agents.send(&session_id, &text).await)
}

/// Reopens a session the sidecar is not hosting (after an app restart, or one that ended in a terminal).
#[tauri::command]
pub async fn session_resume(agents: State<'_, Agents>, session_id: String) -> CmdResult<()> {
    shape(agents.resume(&session_id).await)
}

/// The fork gets its own row, in the same place and on the same work item as the session it came from, which it names as its parent.
#[tauri::command]
pub async fn session_fork(db: State<'_, Db>, agents: State<'_, Agents>, session_id: String) -> CmdResult<Session> {
    let id = shape(agents.fork(&session_id).await)?;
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
