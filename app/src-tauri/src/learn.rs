//! Tauri commands backed by `cockpit_learn`: parse → service → shape. No logic here.
use cockpit_core::Db;
use cockpit_learn::config::Paths;
use cockpit_learn::distill::ClaudeDistiller;
use cockpit_learn::service::LearnService;
use cockpit_learn::types::{Proposal, ProposalState};
use tauri::State;

type CmdResult<T> = Result<T, String>;

/// `cockpit learn process --limit` default.
const PROCESS_LIMIT: usize = 20;

/// Runs this crate's migrations and registers its managed state. Called once from `lib.rs` setup.
pub fn init(_app: &mut tauri::App, db: &Db) -> anyhow::Result<()> {
    cockpit_learn::init(db)
}

/// The service as the CLI builds it: paths from the environment on every call.
fn service(db: &Db) -> anyhow::Result<LearnService<'_>> {
    Ok(LearnService::new(db, Paths::from_env()?))
}

/// What `cockpit learn apply-answered` does: applies every Learning inbox item that has been answered.
/// Blocking; `commands::inbox_answer` calls it after answering a Learning item.
pub fn apply_answered(db: &Db) -> anyhow::Result<()> {
    service(db)?.apply_answered().map(|_| ())
}

/// What `cockpit learn process` does (calls a model, blocking, may take a minute). The background loop
/// runs it on a blocking thread, one drain at a time.
pub fn process(db: &Db) -> anyhow::Result<()> {
    let paths = Paths::from_env()?;
    let distiller = ClaudeDistiller { bin: paths.claude_bin.clone(), model: paths.model.clone() };
    LearnService::new(db, paths).process(&distiller, PROCESS_LIMIT).map(|_| ())
}

/// Approving writes files and commits with git, so every command runs off the UI thread.
/// The UI shows the whole error chain; nothing is swallowed.
async fn blocking<T: Send + 'static>(db: State<'_, Db>, f: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    let db = db.inner().clone();
    let joined = tauri::async_runtime::spawn_blocking(move || f(&db)).await;
    joined.map_err(|e| format!("learn task: {e}"))?.map_err(|e| format!("{e:#}"))
}

/// Pending proposals, or every proposal with `all`.
#[tauri::command]
pub async fn learn_proposals(db: State<'_, Db>, all: Option<bool>) -> CmdResult<Vec<Proposal>> {
    let state = (!all.unwrap_or(false)).then_some(ProposalState::Pending);
    blocking(db, move |db| service(db)?.store().proposals(state)).await
}

#[tauri::command]
pub async fn learn_proposal(db: State<'_, Db>, id: String) -> CmdResult<Proposal> {
    blocking(db, move |db| service(db)?.store().proposal(&id)).await
}

/// Approves and applies. `text` replaces the proposed rule line (approve with edit).
#[tauri::command]
pub async fn learn_approve(db: State<'_, Db>, id: String, text: Option<String>) -> CmdResult<Proposal> {
    blocking(db, move |db| service(db)?.approve(&id, text.as_deref())).await
}

#[tauri::command]
pub async fn learn_reject(db: State<'_, Db>, id: String) -> CmdResult<Proposal> {
    blocking(db, move |db| service(db)?.reject(&id)).await
}
