//! Tauri commands for the attention feed (`cockpit_ops::attention::FeedService`): parse → service → shape.
use crate::ops::blocking;
use crate::types::CmdError;
use cockpit_agents::connectors::ConnectorHealthSource;
use cockpit_agents::timing::HeldCallSource;
use cockpit_core::attention::{AttentionItem, AttentionSource, NotificationLevel, Subject};
use cockpit_core::Db;
use cockpit_ops::attention::FeedService;
use tauri::State;

/// The app's own source: connector health from the list `connectors_list` keeps.
pub fn connector_health() -> ConnectorHealthSource {
    ConnectorHealthSource { cache: crate::connectors::cache_path() }
}

/// The sources the app adds to the feed: connector health, and sessions held on a long foreground command.
pub fn with_app_sources<T>(f: impl FnOnce(&[&dyn AttentionSource]) -> T) -> T {
    let connectors = connector_health();
    f(&[&connectors, &HeldCallSource])
}

/// Everything that needs attention: what needs the user first, then by weight, newest first.
#[tauri::command]
pub async fn attention_list(db: State<'_, Db>) -> Result<Vec<AttentionItem>, CmdError> {
    let db = db.inner().clone();
    blocking(move || with_app_sources(|extra| FeedService::new(&db, extra).list())).await
}

/// The user cleared these items (`AttentionItem.key`) from the feed until they happen again.
#[tauri::command]
pub async fn attention_dismiss(db: State<'_, Db>, keys: Vec<String>) -> Result<(), CmdError> {
    let db = db.inner().clone();
    blocking(move || with_app_sources(|extra| FeedService::new(&db, extra).dismiss(&keys))).await
}

/// Which news gets a macOS banner (Settings → Notifications).
#[tauri::command]
pub async fn notification_level(db: State<'_, Db>) -> Result<NotificationLevel, CmdError> {
    let db = db.inner().clone();
    blocking(move || FeedService::new(&db, &[]).notification_level()).await
}

/// Sets it; the notify loop reads it on its next pass.
#[tauri::command]
pub async fn notification_level_set(db: State<'_, Db>, level: NotificationLevel) -> Result<NotificationLevel, CmdError> {
    let db = db.inner().clone();
    blocking(move || FeedService::new(&db, &[]).set_notification_level(level).map(|()| level)).await
}

/// The user has `subject` open (a session, a project's overview, an automation, a settings section, Home).
#[tauri::command]
pub async fn attention_mark_seen(db: State<'_, Db>, subject: Subject) -> Result<(), CmdError> {
    let db = db.inner().clone();
    blocking(move || with_app_sources(|extra| FeedService::new(&db, extra).mark_seen(&subject))).await
}
