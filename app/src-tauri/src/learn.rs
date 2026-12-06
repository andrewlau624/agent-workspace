//! Tauri commands backed by `cockpit_learn`: parse → service → shape. No logic here.
use cockpit_core::Db;
use cockpit_learn::config::Paths;
use cockpit_learn::distill::ClaudeDistiller;
use cockpit_learn::service::LearnService;
use cockpit_learn::types::Learnings;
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

/// What `cockpit learn process` does (calls a model, blocking, may take a minute): one-rule changes are
/// written as they are made, bigger ones wait on the Learnings page. The background loop runs it on a
/// blocking thread, one drain at a time.
pub fn process(db: &Db) -> anyhow::Result<()> {
    let paths = Paths::from_env()?;
    let distiller = ClaudeDistiller { bin: paths.claude_bin.clone(), model: paths.model.clone() };
    LearnService::new(db, paths).process(&distiller, PROCESS_LIMIT).map(|_| ())
}

/// Applying and undoing write files and run git, so every command runs off the UI thread.
/// The UI shows the whole error chain; nothing is swallowed.
async fn blocking<T: Send + 'static>(db: State<'_, Db>, f: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    let db = db.inner().clone();
    let joined = tauri::async_runtime::spawn_blocking(move || f(&db)).await;
    joined.map_err(|e| format!("learn task: {e}"))?.map_err(|e| format!("{e:#}"))
}

/// The Learnings page: proposals that wait (oldest first) and applied changes (newest first).
#[tauri::command]
pub async fn learn_list(db: State<'_, Db>) -> CmdResult<Learnings> {
    blocking(db, |db| service(db)?.learnings()).await
}

/// Applies a proposal that waits.
#[tauri::command]
pub async fn learn_apply(db: State<'_, Db>, id: String) -> CmdResult<()> {
    blocking(db, move |db| service(db)?.approve(&id, None).map(|_| ())).await
}

/// Drops a proposal that waits; nothing was written for it.
#[tauri::command]
pub async fn learn_dismiss(db: State<'_, Db>, id: String) -> CmdResult<()> {
    blocking(db, move |db| service(db)?.reject(&id).map(|_| ())).await
}

/// Takes an applied change back out of its target.
#[tauri::command]
pub async fn learn_undo(db: State<'_, Db>, id: String) -> CmdResult<()> {
    blocking(db, move |db| service(db)?.undo(&id).map(|_| ())).await
}
