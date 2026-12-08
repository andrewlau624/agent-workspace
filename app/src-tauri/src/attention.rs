//! Tauri commands for the attention feed (`cockpit_ops::attention::FeedService`): parse → service → shape.
use crate::ops::blocking;
use crate::types::CmdError;
use cockpit_agents::connectors::ConnectorHealthSource;
use cockpit_core::attention::{AttentionItem, Subject};
use cockpit_core::Db;
use cockpit_ops::attention::FeedService;
use tauri::State;

/// The app's own source: connector health from the list `connectors_list` keeps.
pub fn connector_health() -> ConnectorHealthSource {
    ConnectorHealthSource { cache: crate::connectors::cache_path() }
}

/// Everything that needs attention: what needs the user first, then by weight, newest first.
#[tauri::command]
pub async fn attention_list(db: State<'_, Db>) -> Result<Vec<AttentionItem>, CmdError> {
    let db = db.inner().clone();
    blocking(move || FeedService::new(&db, &[&connector_health()]).list()).await
}

/// The user has `subject` open (a session, a project's overview, an automation, a settings section, Home).
#[tauri::command]
pub async fn attention_mark_seen(db: State<'_, Db>, subject: Subject) -> Result<(), CmdError> {
    let db = db.inner().clone();
    blocking(move || FeedService::new(&db, &[&connector_health()]).mark_seen(&subject)).await
}
