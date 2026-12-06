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
/// by `AgentService::answer_inbox`; an answered Learning or Digest item is applied right away.
#[tauri::command]
pub async fn inbox_answer(db: State<'_, Db>, agents: State<'_, Agents>, id: String, answer: Value) -> CmdResult<()> {
    let kind = shape(InboxService::new(&db).get(&id))?.map(|item| item.kind);
    shape(agents.answer_inbox(&id, &answer).await)?;
    // Learning and Digest answers are applied by their own crates (blocking: git, files).
    let apply: fn(&Db) -> anyhow::Result<()> = match kind {
        Some(InboxKind::Learning) => crate::learn::apply_answered,
        Some(InboxKind::Digest) => crate::insight::apply_digests,
        _ => return Ok(()),
    };
    let db = db.inner().clone();
    shape(tauri::async_runtime::spawn_blocking(move || apply(&db)).await.map_err(anyhow::Error::from).and_then(|r| r))
}

/// A dismissed item that an agent is waiting on is cancelled for it by the agents bridge;
/// a dismissed Learning item rejects its proposal.
#[tauri::command]
pub async fn inbox_dismiss(db: State<'_, Db>, id: String) -> CmdResult<()> {
    let inbox = InboxService::new(&db);
    let kind = shape(inbox.get(&id))?.map(|item| item.kind);
    shape(inbox.dismiss(&id))?;
    if kind != Some(InboxKind::Learning) {
        return Ok(());
    }
    let db = db.inner().clone();
    shape(tauri::async_runtime::spawn_blocking(move || crate::learn::apply_answered(&db)).await.map_err(anyhow::Error::from).and_then(|r| r))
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
