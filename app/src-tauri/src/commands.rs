//! Tauri commands backed by `cockpit_core`: parse → service → shape. No logic here.
use crate::agents::Agents;
use crate::types::{AppInfo, NewNote};
use cockpit_core::artifacts::{Artifact, ArtifactContent, ArtifactOrigin, ArtifactService, NewArtifact};
use cockpit_core::search::{SearchHit, SearchService};
use cockpit_core::canvas::{Canvas, CanvasNodeKind, CanvasService};
use cockpit_core::inbox::{InboxItem, InboxService};
use cockpit_core::sessions::{Session, SessionService};
use cockpit_core::types::{InboxKind, InboxState, SessionState};
use cockpit_core::Db;
use cockpit_ops::config::Config;
use cockpit_ops::work_items::WorkItemService;
use serde_json::Value;
use tauri::State;

pub type CmdResult<T> = Result<T, String>;

/// The UI shows the whole error chain; nothing is swallowed.
pub fn shape<T>(r: anyhow::Result<T>) -> CmdResult<T> {
    r.map_err(|e| format!("{e:#}"))
}

const DEFAULT_SESSION_LIMIT: u32 = 500;

#[tauri::command]
pub async fn app_info() -> CmdResult<AppInfo> {
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        cockpit_home: cockpit_core::paths::home().display().to_string(),
        db_path: cockpit_core::paths::db_path().display().to_string(),
    })
}

#[tauri::command]
pub async fn sessions_list(db: State<'_, Db>, state: Option<SessionState>, limit: Option<u32>) -> CmdResult<Vec<Session>> {
    shape(SessionService::new(&db).list(state, limit.unwrap_or(DEFAULT_SESSION_LIMIT)))
}

#[tauri::command]
pub async fn sessions_get(db: State<'_, Db>, id: String) -> CmdResult<Option<Session>> {
    shape(SessionService::new(&db).get(&id))
}

#[tauri::command]
pub async fn inbox_list(db: State<'_, Db>, state: Option<InboxState>, kind: Option<InboxKind>) -> CmdResult<Vec<InboxItem>> {
    shape(InboxService::new(&db).list(state, kind))
}

/// Answers an inbox item from anywhere, and returns the session it unblocked as it is now.
/// A pending agent permission or question is forwarded to the waiting agent. `note` is text for
/// the agent: with a denial it is the reason; with an approval or an answer it is sent as the
/// next message. `{"type":"allow","session":true}` allows every similar call for the rest of the session.
#[tauri::command]
pub async fn inbox_answer(agents: State<'_, Agents>, id: String, answer: Value, note: Option<String>) -> CmdResult<Option<Session>> {
    shape(agents.answer_inbox_with_note(&id, &answer, note.as_deref()).await)
}

/// Names a session. `None` (or blank) goes back to the derived name: Claude Code's own title, else the first prompt.
#[tauri::command]
pub async fn session_rename(db: State<'_, Db>, session_id: String, title: Option<String>) -> CmdResult<Session> {
    let sessions = SessionService::new(&db);
    shape(sessions.rename(&session_id, title.as_deref()))?;
    shape(sessions.get(&session_id))?.ok_or_else(|| format!("no session {session_id}"))
}

/// The user opened the session: its unseen dot (`changed_since_seen`) goes.
#[tauri::command]
pub async fn session_mark_seen(db: State<'_, Db>, session_id: String) -> CmdResult<()> {
    shape(SessionService::new(&db).mark_seen(&session_id))
}

/// Puts a session in a project, moves it to another, or (`None`) makes it a chat of its own.
/// Artifacts the session published move with it.
#[tauri::command]
pub async fn session_set_project(db: State<'_, Db>, session_id: String, work_item_id: Option<String>) -> CmdResult<Session> {
    let sessions = SessionService::new(&db);
    shape(sessions.set_work_item(&session_id, work_item_id.as_deref()))?;
    let session = shape(sessions.get(&session_id))?.ok_or_else(|| format!("no session {session_id}"))?;
    if let Some(project) = &session.work_item_id {
        crate::ops::session_joined_in_background(&db, project.clone(), session.id.clone());
    }
    Ok(session)
}

/// Projects, sessions, notes and artifacts (titles and bodies), canvas notes, folders and links, archived ones included.
#[tauri::command]
pub async fn search(db: State<'_, Db>, query: String, limit: Option<usize>) -> CmdResult<Vec<SearchHit>> {
    let db = db.inner().clone();
    match tauri::async_runtime::spawn_blocking(move || SearchService::new(&db).search(&query, limit.unwrap_or(cockpit_core::search::DEFAULT_LIMIT))).await {
        Ok(hits) => shape(hits),
        Err(e) => Err(format!("search failed: {e}")),
    }
}

// ───────── notes and artifacts (cockpit_core::artifacts) ─────────

/// Artifacts of a session, of a project (its sessions' included), or with neither: all of them.
#[tauri::command]
pub async fn artifacts_list(db: State<'_, Db>, session_id: Option<String>, work_item_id: Option<String>) -> CmdResult<Vec<Artifact>> {
    shape(ArtifactService::open(&db).list(session_id.as_deref(), work_item_id.as_deref()))
}

#[tauri::command]
pub async fn artifact_read(db: State<'_, Db>, id: String) -> CmdResult<ArtifactContent> {
    shape(ArtifactService::open(&db).read(&id))
}

/// A note of the user's own (origin `user`), stored under the cockpit home like every artifact.
#[tauri::command]
pub async fn artifact_create(db: State<'_, Db>, note: NewNote) -> CmdResult<Artifact> {
    let new = NewArtifact { title: &note.title, markdown: &note.markdown, work_item_id: note.work_item_id.as_deref(), session_id: note.session_id.as_deref(), origin: ArtifactOrigin::User };
    shape(ArtifactService::open(&db).publish(&new))
}

/// Changes the title and/or replaces the body of any artifact, the agent's included.
#[tauri::command]
pub async fn artifact_update(db: State<'_, Db>, id: String, title: Option<String>, markdown: Option<String>) -> CmdResult<Artifact> {
    shape(ArtifactService::open(&db).update(&id, title.as_deref(), markdown.as_deref()))
}

/// Moves an artifact into a project, or (`None`) out of any.
#[tauri::command]
pub async fn artifact_set_project(db: State<'_, Db>, id: String, work_item_id: Option<String>) -> CmdResult<Artifact> {
    shape(ArtifactService::open(&db).set_project(&id, work_item_id.as_deref()))
}

/// Deletes the artifact, its file, and its box on the canvas.
#[tauri::command]
pub async fn artifact_delete(db: State<'_, Db>, id: String) -> CmdResult<()> {
    shape(ArtifactService::open(&db).delete(&id))
}

/// A dismissed item that an agent is waiting on is cancelled for it by the agents bridge.
#[tauri::command]
pub async fn inbox_dismiss(db: State<'_, Db>, id: String) -> CmdResult<()> {
    shape(InboxService::new(&db).dismiss(&id))
}

// ───────── a work item's canvas (cockpit_core::canvas) ─────────

#[tauri::command]
pub async fn canvas_load(db: State<'_, Db>, work_item_id: String) -> CmdResult<Canvas> {
    shape(CanvasService::new(&db).load(&work_item_id))
}

#[tauri::command]
pub async fn canvas_place(db: State<'_, Db>, node_id: String, x: f64, y: f64, w: f64, h: f64) -> CmdResult<()> {
    shape(CanvasService::new(&db).place(&node_id, x, y, w, h))
}

/// Returns the new node's id.
#[tauri::command]
pub async fn canvas_add(db: State<'_, Db>, work_item_id: String, kind: CanvasNodeKind, text: String, x: f64, y: f64) -> CmdResult<String> {
    shape(CanvasService::new(&db).add(&work_item_id, kind, &text, x, y))
}

#[tauri::command]
pub async fn canvas_set_text(db: State<'_, Db>, node_id: String, text: String) -> CmdResult<()> {
    shape(CanvasService::new(&db).set_text(&node_id, &text))
}

#[tauri::command]
pub async fn canvas_remove(db: State<'_, Db>, node_id: String) -> CmdResult<()> {
    shape(CanvasService::new(&db).remove(&node_id))
}

/// Returns the new edge's id.
#[tauri::command]
pub async fn canvas_connect(db: State<'_, Db>, from_node: String, to_node: String) -> CmdResult<String> {
    shape(CanvasService::new(&db).connect(&from_node, &to_node))
}

#[tauri::command]
pub async fn canvas_disconnect(db: State<'_, Db>, edge_id: String) -> CmdResult<()> {
    shape(CanvasService::new(&db).disconnect(&edge_id))
}

/// Dev self-test only (src/dev/selftest.ts): prints a line into the `tauri dev` output.
#[tauri::command]
pub async fn dev_log(line: String) -> CmdResult<()> {
    eprintln!("[selftest] {line}");
    Ok(())
}

/// Measurement harness only (src/dev/memtest.ts, docs/audit/memory.md): hands over the script waiting in
/// `<cockpit home>/dev-control.js`, once. Answers nothing unless the app runs with `COCKPIT_DEV_CONTROL=1`.
#[tauri::command]
pub async fn dev_control() -> CmdResult<Option<String>> {
    if std::env::var_os("COCKPIT_DEV_CONTROL").is_none_or(|v| v != "1") {
        return Ok(None);
    }
    let path = cockpit_core::paths::home().join("dev-control.js");
    let Ok(script) = std::fs::read_to_string(&path) else { return Ok(None) };
    let _ = std::fs::remove_file(&path);
    Ok(Some(script))
}

/// The folders of a project's OpenCode sessions.
fn opencode_folders_of(db: &Db, item: &str) -> anyhow::Result<Vec<String>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT DISTINCT cwd FROM sessions WHERE work_item_id = ?1 AND harness = ?2 AND cwd IS NOT NULL")?;
    let rows = stmt.query_map(rusqlite::params![item, cockpit_core::types::Harness::Opencode.to_string()], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Archives or restores a session (`kind` = "session") or a work item ("item"). Archiving a work
/// item finishes it: its worktrees are removed, except ones with uncommitted work or a session
/// working in them, which are kept and reported as an inbox notice.
#[tauri::command]
pub async fn archive_set(db: State<'_, Db>, kind: String, id: String, archived: bool) -> CmdResult<()> {
    use cockpit_core::archive::{Archivable, ArchiveService};
    let kind = match kind.as_str() {
        "session" => Archivable::Session,
        "item" => Archivable::WorkItem,
        other => return Err(format!("cannot archive a {other}")),
    };
    if kind == Archivable::WorkItem && archived {
        // A project put away is finished: its worktrees go too (kept ones are reported in the inbox).
        let (db, id) = (db.inner().clone(), id.clone());
        match tauri::async_runtime::spawn_blocking(move || WorkItemService::new(&db).finish(&Config::load()?, &id)).await {
            Ok(finished) => drop(shape(finished)?),
            Err(e) => return Err(format!("archiving failed: {e}")),
        }
    } else {
        let svc = ArchiveService::new(&db);
        shape(if archived { svc.archive(kind, &id) } else { svc.unarchive(kind, &id) })?;
    }
    // An archived OpenCode session no longer needs the cockpit MCP process OpenCode keeps for its
    // folder (it is added back if the session is sent to again).
    // A project's OpenCode folders likewise; each is kept while a live session still works in it.
    if archived {
        let cwds: Vec<String> = match kind {
            Archivable::Session => cockpit_core::sessions::SessionService::new(&db).get(&id).ok().flatten().filter(|s| s.harness == cockpit_core::types::Harness::Opencode).and_then(|s| s.cwd).into_iter().collect(),
            Archivable::WorkItem => opencode_folders_of(&db, &id).unwrap_or_default(),
        };
        for cwd in cwds {
            if let Err(e) = cockpit_agents::service::release_opencode_mcp(&db, std::path::Path::new(&cwd), None).await {
                db.log_error("archive.release_mcp", &format!("{id}: {e:#}"));
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn archived_sessions(db: State<'_, Db>) -> CmdResult<Vec<Session>> {
    shape(SessionService::new(&db).list_archived())
}

/// Rows hidden from "Recent": key → when it was hidden.
#[tauri::command]
pub async fn recents_hidden(db: State<'_, Db>) -> CmdResult<std::collections::BTreeMap<String, String>> {
    shape(cockpit_core::archive::ArchiveService::new(&db).hidden_recents())
}

#[tauri::command]
pub async fn recent_hide(db: State<'_, Db>, key: String) -> CmdResult<()> {
    shape(cockpit_core::archive::ArchiveService::new(&db).hide_recent(&key))
}
