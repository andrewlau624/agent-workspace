//! Tauri commands: parse → service → shape. No logic here.
use crate::types::{AppInfo, NotifyRequest};
use cockpit_core::inbox::{InboxItem, InboxService};
use cockpit_core::sessions::{Session, SessionService};
use cockpit_core::types::{InboxKind, InboxState, SessionState};
use cockpit_core::Db;
use serde_json::Value;
use tauri::State;

type CmdResult<T> = Result<T, String>;

/// The UI shows the whole error chain; nothing is swallowed.
fn shape<T>(r: anyhow::Result<T>) -> CmdResult<T> {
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

#[tauri::command]
pub async fn inbox_answer(db: State<'_, Db>, id: String, answer: Value) -> CmdResult<()> {
    shape(InboxService::new(&db).answer(&id, &answer))
}

#[tauri::command]
pub async fn inbox_dismiss(db: State<'_, Db>, id: String) -> CmdResult<()> {
    shape(InboxService::new(&db).dismiss(&id))
}

/// STUB (phase 1): logs instead of posting a macOS notification, then marks the item
/// notified so it is not announced twice. Phase 2 replaces the body with the ops
/// notification sender (UNUserNotificationCenter needs a bundled .app, spec §3.5).
#[tauri::command]
pub async fn notify(db: State<'_, Db>, request: NotifyRequest) -> CmdResult<()> {
    eprintln!("[notify stub] {} — {}", request.title, request.body);
    match request.item_id {
        Some(id) => shape(InboxService::new(&db).mark_notified(&id)),
        None => Ok(()),
    }
}
