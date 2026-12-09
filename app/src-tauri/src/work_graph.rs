//! How Home groups: each tracked pull request's and issue's home row (`cockpit_ops::work_graph`), for `buildEntries`.
use crate::types::CmdError;
use cockpit_core::Db;
use cockpit_ops::work_graph::{WorkGraphService, WorkRows};
use tauri::State;

/// Every live tracked pull request's and issue's home row, the other chats that touched it, and the rows' tickets.
#[tauri::command]
pub async fn work_rows(db: State<'_, Db>) -> Result<WorkRows, CmdError> {
    let db = db.inner().clone();
    crate::ops::blocking(move || WorkGraphService::new(&db, cockpit_core::paths::scratch()).rows()).await
}
