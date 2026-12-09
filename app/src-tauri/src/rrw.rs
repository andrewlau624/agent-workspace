//! Tauri commands for reviews and the wiki, backed by `cockpit_ops`:
//! parse → service → shape. No logic here. Contract: app/WIRING.md, "Reviews, wiki".
use crate::agents::Agents;
use crate::commands::{shape, CmdResult};
use cockpit_core::patch::FileChange;
use cockpit_core::Db;
use cockpit_ops::config::Config;
use cockpit_ops::reviews::{AddressRequest, Finding, Gh, GhError, MergeMethod, PostOutcome, PrChange, PrDetails, Review, ReviewEvent, ReviewFilter, ReviewRequest, ReviewService};
use cockpit_ops::wiki::{WikiAnswer, WikiHit, WikiNode, WikiPage, WikiProgress, WikiReport, WikiRequest, WikiService, WikiState};
use cockpit_ops::workflows::CliAgentRunner;
use tauri::{AppHandle, Emitter, State};

/// A review run ended (payload: the `Review`).
pub const REVIEW_FINISHED: &str = "cockpit://review-finished";
/// A wiki run moved (payload: `WikiProgress`).
pub const WIKI_PROGRESS: &str = "cockpit://wiki-progress";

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

/// A GitHub call's failure also goes to the `errors` log (gh's own words included), so it can be found after the UI showed it.
fn logged<T>(db: &Db, origin: &str, r: anyhow::Result<T>) -> anyhow::Result<T> {
    if let Err(e) = &r {
        db.log_error(origin, &e.downcast_ref::<GhError>().map_or_else(|| format!("{e:#}"), GhError::log_line));
    }
    r
}

fn with_wiki<T>(db: &Db, f: impl FnOnce(&WikiService) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let runner = CliAgentRunner;
    f(&WikiService::new(db, &runner))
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
    blocking(move || logged(&db, "rrw.review_post", with_reviews(&db, |svc| svc.post(&finding_ids)))).await
}

/// Pull request details through `gh`, with the analysis cached for its head commit;
/// `analyze: true` generates a missing one (one cheap model call).
#[tauri::command]
pub async fn pr_details(db: State<'_, Db>, repo: String, number: i64, analyze: Option<bool>) -> CmdResult<PrDetails> {
    let db = db.inner().clone();
    blocking(move || logged(&db, "rrw.pr_details", with_reviews(&db, |svc| svc.pr_details(&repo, number, analyze.unwrap_or(false))))).await
}

/// The pull request's diff through `gh pr diff`, split into files with hunks.
#[tauri::command]
pub async fn pr_diff(db: State<'_, Db>, repo: String, number: i64) -> CmdResult<Vec<FileChange>> {
    let db = db.inner().clone();
    blocking(move || logged(&db, "rrw.pr_diff", with_reviews(&db, |svc| svc.pr_diff(&repo, number)))).await
}

/// Submits the user's review (comment, approve, request changes) through `gh pr review`. Writes to GitHub: the UI
/// calls it only after a confirmation naming the pull request.
#[tauri::command]
pub async fn pr_review(db: State<'_, Db>, repo: String, number: i64, event: ReviewEvent, body: String) -> CmdResult<()> {
    let db = db.inner().clone();
    blocking(move || logged(&db, "rrw.pr_review", with_reviews(&db, |svc| svc.submit_review(&repo, number, event, &body)))).await
}

/// Re-runs the failed jobs of the failed workflow runs on the pull request's head commit (`gh run rerun --failed`);
/// returns how many runs. Called only after a confirmation.
#[tauri::command]
pub async fn pr_rerun_failed(db: State<'_, Db>, repo: String, number: i64) -> CmdResult<usize> {
    let db = db.inner().clone();
    blocking(move || logged(&db, "rrw.pr_rerun_failed", with_reviews(&db, |svc| svc.rerun_failed_checks(&repo, number)))).await
}

/// Merges the pull request (or turns on auto-merge with `auto`) as of the head the user saw. Writes to GitHub: called
/// only after a confirmation naming the pull request.
#[tauri::command]
pub async fn pr_merge(db: State<'_, Db>, repo: String, number: i64, method: MergeMethod, auto: bool, head_sha: String) -> CmdResult<()> {
    let db = db.inner().clone();
    blocking(move || logged(&db, "rrw.pr_merge", with_reviews(&db, |svc| svc.merge(&repo, number, method, auto, &head_sha)))).await
}

/// Updates the pull request's branch, marks it ready for review, closes or reopens it. Writes to GitHub: called only after a confirmation.
#[tauri::command]
pub async fn pr_change(db: State<'_, Db>, repo: String, number: i64, change: PrChange) -> CmdResult<()> {
    let db = db.inner().clone();
    blocking(move || logged(&db, "rrw.pr_change", with_reviews(&db, |svc| svc.change(&repo, number, change)))).await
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
