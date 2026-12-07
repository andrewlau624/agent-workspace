//! Tauri commands for reviews, recordings (verify runs) and the wiki, backed by `cockpit_ops`:
//! parse → service → shape. No logic here. Contract: app/WIRING.md, "Reviews, recordings, wiki".
use crate::agents::Agents;
use crate::commands::{shape, CmdResult};
use cockpit_core::Db;
use cockpit_ops::config::Config;
use cockpit_ops::recordings::{ClaudePlaywright, Recording, RecordingProgress, RecordingService, RecordingSettings, VerifyRequest, VerifySettings};
use cockpit_ops::reviews::{AddressRequest, Finding, Gh, PostOutcome, PrDetails, Review, ReviewFilter, ReviewRequest, ReviewService};
use cockpit_ops::wiki::{WikiAnswer, WikiHit, WikiNode, WikiPage, WikiProgress, WikiReport, WikiRequest, WikiService, WikiState};
use cockpit_ops::workflows::CliAgentRunner;
use std::sync::mpsc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

/// A review run ended (payload: the `Review`).
pub const REVIEW_FINISHED: &str = "cockpit://review-finished";
/// A verify run moved (payload: `RecordingProgress`).
pub const RECORDING_PROGRESS: &str = "cockpit://recording-progress";
/// A wiki run moved (payload: `WikiProgress`).
pub const WIKI_PROGRESS: &str = "cockpit://wiki-progress";

/// How often the app looks for verify runs to start by itself (the setting decides whether any is).
const AUTO_EVERY: Duration = Duration::from_secs(300);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(result) => shape(result),
        Err(e) => Err(format!("background task failed: {e}")),
    }
}

fn with_reviews<T>(db: &Db, f: impl FnOnce(&ReviewService) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let runner = CliAgentRunner;
    f(&ReviewService::new(db, &runner, Gh::default(), Config::load()?))
}

fn with_recordings<T>(db: &Db, f: impl FnOnce(&RecordingService) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let (runner, launcher) = (CliAgentRunner, ClaudePlaywright);
    f(&RecordingService::new(db, &runner, &launcher, Config::load()?))
}

fn with_wiki<T>(db: &Db, f: impl FnOnce(&WikiService) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let runner = CliAgentRunner;
    f(&WikiService::new(db, &runner))
}

/// Starts the verify runs that are due by the setting (default: a pull request opened on a
/// project that has a run command), one after the other, on a thread of its own.
pub fn init(app: &mut tauri::App, db: &Db) -> anyhow::Result<()> {
    let (app, db) = (app.handle().clone(), db.clone());
    std::thread::Builder::new().name("bg-verify-auto".into()).spawn(move || loop {
        std::thread::sleep(AUTO_EVERY);
        let pass = with_recordings(&db, |svc| {
            for request in svc.auto_due()? {
                if RecordingService::active().is_some() {
                    break;
                }
                svc.run(&request, &|p| drop(app.emit(RECORDING_PROGRESS, p)))?;
            }
            Ok(())
        });
        if let Err(e) = pass {
            db.log_error("app.background.verify-auto", &format!("{e:#}"));
        }
    })?;
    Ok(())
}

// ───────── reviews ─────────

/// Runs a two-pass review to its end (minutes) and returns it; `cockpit://review-finished`
/// carries the same `Review`. Never posts to GitHub.
#[tauri::command]
pub async fn review_run(app: AppHandle, db: State<'_, Db>, request: ReviewRequest) -> CmdResult<Review> {
    let db = db.inner().clone();
    blocking(move || {
        let review = with_reviews(&db, |svc| svc.run(&request))?;
        let _ = app.emit(REVIEW_FINISHED, &review);
        Ok(review)
    })
    .await
}

#[tauri::command]
pub async fn reviews_list(db: State<'_, Db>, filter: Option<ReviewFilter>) -> CmdResult<Vec<Review>> {
    shape(with_reviews(&db, |svc| svc.list(&filter.unwrap_or_default())))
}

#[tauri::command]
pub async fn review_findings(db: State<'_, Db>, review_id: String, whole_target: Option<bool>) -> CmdResult<Vec<Finding>> {
    shape(with_reviews(&db, |svc| svc.findings(&review_id, whole_target.unwrap_or(false))))
}

#[tauri::command]
pub async fn review_dismiss(db: State<'_, Db>, finding_ids: Vec<String>) -> CmdResult<Vec<Finding>> {
    shape(with_reviews(&db, |svc| svc.dismiss(&finding_ids)))
}

#[tauri::command]
pub async fn review_reopen(db: State<'_, Db>, finding_ids: Vec<String>) -> CmdResult<Vec<Finding>> {
    shape(with_reviews(&db, |svc| svc.reopen(&finding_ids)))
}

/// "Have the agent address these": sends the findings into the owning session (or `session_id`)
/// as one message, then marks them `sent_to_agent`.
#[tauri::command]
pub async fn review_send_to_agent(db: State<'_, Db>, agents: State<'_, Agents>, finding_ids: Vec<String>, session_id: Option<String>) -> CmdResult<AddressRequest> {
    let request = shape(with_reviews(&db, |svc| svc.address_request(&finding_ids, session_id.as_deref())))?;
    shape(agents.send_message(&request.session_id, &request.text, &[]).await)?;
    shape(with_reviews(&db, |svc| svc.mark_sent(&finding_ids, &request.session_id)))?;
    Ok(request)
}

/// Posts the selected findings to their pull request as one review. The only command here that
/// writes to GitHub; nothing calls it but the user's explicit action.
#[tauri::command]
pub async fn review_post(db: State<'_, Db>, finding_ids: Vec<String>) -> CmdResult<PostOutcome> {
    let db = db.inner().clone();
    blocking(move || with_reviews(&db, |svc| svc.post(&finding_ids))).await
}

/// Pull request details through `gh`, with the analysis cached for its head commit;
/// `analyze: true` generates a missing one (one cheap model call).
#[tauri::command]
pub async fn pr_details(db: State<'_, Db>, repo: String, number: i64, analyze: Option<bool>) -> CmdResult<PrDetails> {
    let db = db.inner().clone();
    blocking(move || with_reviews(&db, |svc| svc.pr_details(&repo, number, analyze.unwrap_or(false)))).await
}

// ───────── recordings ─────────

/// Starts a verify run in the background and returns its recording as soon as it exists
/// (status `running`). Progress arrives on `cockpit://recording-progress`. Fails at once when
/// another run is in progress or there is nothing to test against.
#[tauri::command]
pub async fn verify_start(app: AppHandle, db: State<'_, Db>, request: VerifyRequest) -> CmdResult<Recording> {
    let db = db.inner().clone();
    blocking(move || {
        let (tx, rx) = mpsc::channel::<anyhow::Result<String>>();
        let thread_db = db.clone();
        std::thread::Builder::new().name("verify-run".into()).spawn(move || {
            let first = std::sync::Mutex::new(Some(tx.clone()));
            let result = with_recordings(&thread_db, |svc| {
                svc.run(&request, &|p: RecordingProgress| {
                    if let Some(tx) = first.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = tx.send(Ok(p.recording_id.clone()));
                    }
                    let _ = app.emit(RECORDING_PROGRESS, p);
                })
            });
            if let Err(e) = result {
                // Before the first progress event this is the command's own error; after it, the run's.
                if tx.send(Err(anyhow::anyhow!("{e:#}"))).is_err() {
                    thread_db.log_error("app.verify", &format!("{e:#}"));
                }
            }
        })?;
        let id = rx.recv().map_err(|_| anyhow::anyhow!("the verify run ended before it started"))??;
        with_recordings(&db, |svc| svc.get(&id))
    })
    .await
}

/// Stops the run; it ends as `stopped` with every process it started killed.
#[tauri::command]
pub async fn verify_stop(recording_id: String) -> CmdResult<bool> {
    Ok(RecordingService::stop(&recording_id))
}

/// The id of the verify run in progress, if any (one at a time, app-wide).
#[tauri::command]
pub async fn verify_active() -> CmdResult<Option<String>> {
    Ok(RecordingService::active())
}

#[tauri::command]
pub async fn recordings_list(db: State<'_, Db>, work_item_id: Option<String>, session_id: Option<String>, limit: Option<u32>) -> CmdResult<Vec<Recording>> {
    shape(with_recordings(&db, |svc| svc.list(work_item_id.as_deref(), session_id.as_deref(), limit)))
}

#[tauri::command]
pub async fn recording_get(db: State<'_, Db>, id: String) -> CmdResult<Recording> {
    shape(with_recordings(&db, |svc| svc.get(&id)))
}

#[tauri::command]
pub async fn recording_step_image_path(db: State<'_, Db>, id: String, index: i64) -> CmdResult<String> {
    shape(with_recordings(&db, |svc| svc.step_image(&id, index)))
}

/// The screenshot's bytes (an `ArrayBuffer` in the webview), for an `<img>` through a blob URL.
#[tauri::command]
pub async fn recording_step_image(db: State<'_, Db>, id: String, index: i64) -> CmdResult<tauri::ipc::Response> {
    let path = shape(with_recordings(&db, |svc| svc.step_image(&id, index)))?;
    std::fs::read(&path).map(tauri::ipc::Response::new).map_err(|e| format!("read {path}: {e}"))
}

#[tauri::command]
pub async fn recording_delete(db: State<'_, Db>, id: String) -> CmdResult<()> {
    shape(with_recordings(&db, |svc| svc.delete(&id)))
}

#[tauri::command]
pub async fn verify_settings_get(db: State<'_, Db>, work_item_id: String) -> CmdResult<VerifySettings> {
    shape(with_recordings(&db, |svc| svc.verify_settings(&work_item_id)))
}

#[tauri::command]
pub async fn verify_settings_set(db: State<'_, Db>, settings: VerifySettings) -> CmdResult<VerifySettings> {
    shape(with_recordings(&db, |svc| svc.set_verify_settings(&settings)))
}

#[tauri::command]
pub async fn recording_settings_get(db: State<'_, Db>) -> CmdResult<RecordingSettings> {
    shape(with_recordings(&db, |svc| svc.settings()))
}

#[tauri::command]
pub async fn recording_settings_set(db: State<'_, Db>, settings: RecordingSettings) -> CmdResult<RecordingSettings> {
    shape(with_recordings(&db, |svc| svc.set_settings(&settings)))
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

/// Puts a written page on the project's canvas; returns the canvas node id.
#[tauri::command]
pub async fn wiki_place(db: State<'_, Db>, work_item_id: String, slug: String, x: f64, y: f64) -> CmdResult<String> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.place_on_canvas(&work_item_id, &slug, x, y))).await
}

/// Removes the project's wiki (pages, their artifacts and canvas boxes).
#[tauri::command]
pub async fn wiki_delete(db: State<'_, Db>, work_item_id: String) -> CmdResult<()> {
    let db = db.inner().clone();
    blocking(move || with_wiki(&db, |svc| svc.delete(&work_item_id))).await
}
