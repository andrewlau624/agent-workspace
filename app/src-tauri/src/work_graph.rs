//! How Home groups: each tracked pull request's and issue's home row (`cockpit_ops::work_graph`), for `buildEntries`.
use crate::types::CmdError;
use cockpit_core::Db;
use cockpit_ops::work_graph::{WorkGraphService, WorkRows};
use tauri::State;

/// Every live tracked pull request's and issue's home row, the other chats that touched it, and the rows' tickets.
#[tauri::command]
pub async fn work_rows(db: State<'_, Db>) -> Result<WorkRows, CmdError> {
    let db = db.inner().clone();
    let read = db.clone();
    crate::ops::logged(&db, "app.work_rows", crate::ops::blocking(move || WorkGraphService::new(&read, cockpit_core::paths::scratch()).rows()).await)
}

/// Reads the rows once so the git answers they need (each chat's own branch, cached for the process by
/// `PlaceService::own_feature_branch`) are there before Home first asks: a cold read takes seconds with hundreds of chats.
pub(crate) fn warm(db: &Db) -> anyhow::Result<()> {
    WorkGraphService::new(db, cockpit_core::paths::scratch()).rows().map(|_| ())
}
