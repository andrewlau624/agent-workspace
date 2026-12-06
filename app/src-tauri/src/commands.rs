//! Tauri commands backed by `cockpit_core`: parse → service → shape. No logic here.
use crate::agents::Agents;
use crate::types::AppInfo;
use cockpit_core::canvas::{Canvas, CanvasNodeKind, CanvasService};
use cockpit_core::inbox::{InboxItem, InboxService};
use cockpit_core::sessions::{Session, SessionService};
use cockpit_core::types::{InboxKind, InboxState, SessionState};
use cockpit_core::Db;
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

/// Answers an inbox item. A pending agent permission/question is forwarded to the waiting agent
/// by `AgentService::answer_inbox`.
#[tauri::command]
pub async fn inbox_answer(agents: State<'_, Agents>, id: String, answer: Value) -> CmdResult<()> {
    shape(agents.answer_inbox(&id, &answer).await)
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

/// Archives or restores a session (`kind` = "session") or a work item ("item").
#[tauri::command]
pub async fn archive_set(db: State<'_, Db>, kind: String, id: String, archived: bool) -> CmdResult<()> {
    use cockpit_core::archive::{Archivable, ArchiveService};
    let kind = match kind.as_str() {
        "session" => Archivable::Session,
        "item" => Archivable::WorkItem,
        other => return Err(format!("cannot archive a {other}")),
    };
    let svc = ArchiveService::new(&db);
    shape(if archived { svc.archive(kind, &id) } else { svc.unarchive(kind, &id) })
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
