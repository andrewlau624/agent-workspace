//! Tauri commands for the wiki, backed by `cockpit_ops`:
//! parse → service → shape. No logic here. Contract: app/WIRING.md, "Reviews, wiki".
use crate::commands::{shape, CmdResult};
use cockpit_core::Db;
use cockpit_ops::wiki::{WikiAnswer, WikiHit, WikiNode, WikiPage, WikiProgress, WikiReport, WikiRequest, WikiService, WikiState};
use cockpit_ops::workflows::CliAgentRunner;
use tauri::{AppHandle, Emitter, State};

/// A wiki run moved (payload: `WikiProgress`).
pub const WIKI_PROGRESS: &str = "cockpit://wiki-progress";

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(result) => shape(result),
        Err(e) => Err(format!("background task failed: {e}")),
    }
}

fn with_wiki<T>(db: &Db, f: impl FnOnce(&WikiService) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let runner = CliAgentRunner;
    f(&WikiService::new(db, &runner))
}

// ───────── wiki ─────────

/// Generates or refreshes the project's wiki and returns the report (minutes on a first run;
/// no model call when nothing is stale). Progress arrives on `cockpit://wiki-progress`.
#[tauri::command]
pub async fn wiki_generate(app: AppHandle, db: State<'_, Db>, request: WikiRequest) -> CmdResult<WikiReport> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.generate(&request, &|p: WikiProgress| drop(app.emit(WIKI_PROGRESS, p))))).await
}

#[tauri::command]
pub async fn wiki_status(db: State<'_, Db>, work_item_id: String) -> CmdResult<WikiState> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.status(&work_item_id))).await
}

#[tauri::command]
pub async fn wiki_list(db: State<'_, Db>) -> CmdResult<Vec<WikiState>> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.list())).await
}

#[tauri::command]
pub async fn wiki_tree(db: State<'_, Db>, work_item_id: String) -> CmdResult<Vec<WikiNode>> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.tree(&work_item_id))).await
}

#[tauri::command]
pub async fn wiki_page(db: State<'_, Db>, work_item_id: String, slug: String) -> CmdResult<WikiPage> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.page(&work_item_id, &slug))).await
}

#[tauri::command]
pub async fn wiki_search(db: State<'_, Db>, work_item_id: String, query: String, limit: Option<usize>) -> CmdResult<Vec<WikiHit>> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.search(&work_item_id, &query, limit.unwrap_or(5)))).await
}

/// One cheap model call over the best-matching pages; the answer cites pages and files.
#[tauri::command]
pub async fn wiki_ask(db: State<'_, Db>, work_item_id: String, question: String) -> CmdResult<WikiAnswer> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.ask(&work_item_id, &question, None))).await
}

/// Removes the project's wiki (pages and their artifacts).
#[tauri::command]
pub async fn wiki_delete(db: State<'_, Db>, work_item_id: String) -> CmdResult<()> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.delete(&work_item_id))).await
}
