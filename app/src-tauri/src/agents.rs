//! Tauri commands backed by `cockpit_agents`: parse → service → shape. No logic here.
use crate::commands::{shape, CmdResult};
use crate::types::{Artifact, ArtifactContent, StartSessionRequest};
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

/// First prompts already read from transcripts, by session id. A session's first prompt never changes.
#[derive(Default)]
pub struct FirstPrompts(Mutex<HashMap<String, String>>);

/// Messages go to the UI in batches, so opening a long transcript is a few IPC messages, not thousands.
const FOLLOW_BATCH: usize = 512;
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
    app.manage(FirstPrompts::default());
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

/// The whole transcript, then every new message, in batches over `on_messages` until `transcript_unfollow`.
/// Claude Code sessions are read from their transcript file (so terminal sessions are live too);
/// OpenCode sessions from the server's history plus its event stream.
#[tauri::command]
pub async fn transcript_follow(agents: State<'_, Agents>, follows: State<'_, Follows>, session_id: String, on_messages: Channel<Vec<Message>>) -> CmdResult<()> {
    let service = agents.inner().clone();
    let harness = shape(service.harness_of(&session_id))?;
    let key = on_messages.id();
    let task = tauri::async_runtime::spawn(async move {
        let stream = match harness {
            Harness::ClaudeCode => loop {
                // A session started a moment ago has no transcript file until its first message is written.
                match service.follow(&session_id, FollowFrom::Start) {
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
    if let Some(old) = follows.0.lock().unwrap().insert(key, task) {
        old.abort();
    }
    Ok(())
}

#[tauri::command]
pub async fn transcript_unfollow(follows: State<'_, Follows>, channel_id: u32) -> CmdResult<()> {
    if let Some(task) = follows.0.lock().unwrap().remove(&channel_id) {
        task.abort();
    }
    Ok(())
}

/// What each session without a usable title was first asked, by session id: the name the UI shows for it.
#[tauri::command]
pub async fn session_prompts(db: State<'_, Db>, agents: State<'_, Agents>, known: State<'_, FirstPrompts>) -> CmdResult<HashMap<String, String>> {
    let untitled: Vec<String> = shape(SessionService::new(&db).list(None, u32::MAX))?.into_iter().filter(|s| s.title.as_deref().is_none_or(|t| t.starts_with("workflow:"))).map(|s| s.id).collect();
    let mut known = known.0.lock().unwrap();
    for id in &untitled {
        if !known.contains_key(id) {
            // A transcript that cannot be read leaves the session unnamed; it is tried again on the next call.
            if let Ok(Some(prompt)) = agents.first_prompt(id) {
                known.insert(id.clone(), prompt);
            }
        }
    }
    Ok(untitled.into_iter().filter_map(|id| known.get(&id).map(|p| (id, p.clone()))).collect())
}

/// `~/x` → the home directory; `None` → a fresh scratch folder under the cockpit home.
fn session_dir(cwd: Option<&str>) -> anyhow::Result<PathBuf> {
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
    let dir = shape(session_dir(request.cwd.as_deref()))?;
    // A session on a work item's worktree carries the workspace's repo and branch (ops owns the table, read only here).
    let place: Option<(Option<String>, Option<String>)> = match &request.workspace_id {
        Some(workspace) => shape(workspace_place(&db, workspace))?,
        None => None,
    };
    let opts = StartOpts { model: request.model, permission_mode: request.permission_mode, ..Default::default() };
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

const ARTIFACT_COLS: &str = "id, work_item_id, session_id, title, kind, path, created_at";

fn artifact_from_row(r: &rusqlite::Row) -> rusqlite::Result<Artifact> {
    Ok(Artifact { id: r.get(0)?, work_item_id: r.get(1)?, session_id: r.get(2)?, title: r.get(3)?, kind: r.get(4)?, path: r.get(5)?, created_at: r.get(6)? })
}

/// Rows of core's `artifacts` table (written by the MCP `publish_artifact` tool; no crate has a reader for it).
/// A work item's artifacts include the ones its sessions published.
fn artifact_rows(db: &Db, session_id: Option<&str>, work_item_id: Option<&str>, id: Option<&str>) -> anyhow::Result<Vec<Artifact>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {ARTIFACT_COLS} FROM artifacts WHERE (?3 IS NOT NULL AND id = ?3) OR (?3 IS NULL AND (session_id = ?1 OR work_item_id = ?2 OR session_id IN (SELECT id FROM sessions WHERE work_item_id = ?2))) ORDER BY created_at DESC, id"
    ))?;
    let rows = stmt.query_map(rusqlite::params![session_id, work_item_id, id], artifact_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[tauri::command]
pub async fn artifacts_list(db: State<'_, Db>, session_id: Option<String>, work_item_id: Option<String>) -> CmdResult<Vec<Artifact>> {
    shape(artifact_rows(&db, session_id.as_deref(), work_item_id.as_deref(), None))
}

#[tauri::command]
pub async fn artifact_read(db: State<'_, Db>, id: String) -> CmdResult<ArtifactContent> {
    let artifact = shape(artifact_rows(&db, None, None, Some(&id)).and_then(|mut rows| rows.pop().with_context(|| format!("no artifact {id}"))))?;
    let content = shape(std::fs::read_to_string(&artifact.path).with_context(|| format!("read {}", artifact.path)))?;
    Ok(ArtifactContent { artifact, content })
}
