//! Tauri commands backed by `cockpit_insight`: parse → service → shape. No logic here.
use chrono::{NaiveDate, Utc};
use cockpit_core::Db;
use cockpit_insight::brag::types::{BragEdit, BragEntry, BragSource, BragStatus, BragTag, Credited, ExportFormat, NewBragEntry, Period, ProcessOptions};
use cockpit_insight::brag::BragService;
use cockpit_insight::gh::GhCli;
use cockpit_insight::model::ClaudeCli;
use cockpit_insight::telemetry::types::{Invocation, Rating, SkillReport};
use cockpit_insight::telemetry::TelemetryService;
use serde::Deserialize;
use tauri::State;

type CmdResult<T> = Result<T, String>;

/// `cockpit brag process` defaults: sessions per drain, and how long a session must be quiet.
const PROCESS_LIMIT: u32 = 5;
const PROCESS_IDLE_MINUTES: i64 = 10;
/// `cockpit brag collect --since` default.
const COLLECT_DAYS: u32 = 14;
/// `cockpit skills invocations --limit` default.
const INVOCATIONS_LIMIT: u32 = 20;

/// Runs this crate's migrations and registers its managed state. Called once from `lib.rs` setup.
pub fn init(_app: &mut tauri::App, db: &Db) -> anyhow::Result<()> {
    cockpit_insight::init(db)
}

fn telemetry(db: &Db) -> TelemetryService<'_> {
    TelemetryService::new(db, cockpit_insight::claude_home())
}

/// The CLI's "today".
fn today() -> NaiveDate {
    Utc::now().date_naive()
}

/// Every step runs even if an earlier one failed; the failures are returned together.
fn all(steps: Vec<(&str, anyhow::Result<()>)>) -> anyhow::Result<()> {
    let errors: Vec<String> = steps.into_iter().filter_map(|(name, r)| r.err().map(|e| format!("{name}: {e:#}"))).collect();
    anyhow::ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

/// What `cockpit brag digest --apply` does: applies answered (or dismissed) Digest inbox items to the
/// entries. Local and fast; call it after a Digest item is answered.
pub fn apply_digests(db: &Db) -> anyhow::Result<()> {
    BragService::new(db).apply_digests().map(|_| ())
}

/// The local drains, in CLI terms: `brag digest --apply`, `skills ingest` (new transcript lines and
/// the skill inventory the report needs) and `brag process` (calls a model, blocking, may take a
/// minute). The background loop runs it on a blocking thread, one drain at a time.
pub fn process(db: &Db) -> anyhow::Result<()> {
    let brag = BragService::new(db);
    let projects = cockpit_insight::claude_home().join("projects");
    // Before the first Claude Code session there are no transcripts, only an inventory to refresh.
    let ingest = if projects.is_dir() { telemetry(db).ingest(&projects, None).map(|_| ()) } else { telemetry(db).refresh_inventory(&[]).map(|_| ()) };
    let summarized = brag.process(&ClaudeCli::default(), &ProcessOptions { limit: PROCESS_LIMIT, session: None, idle_minutes: PROCESS_IDLE_MINUTES }).and_then(|s| {
        let failed: Vec<String> = s.failed.iter().map(|(session, error)| format!("session {session}: {error}")).collect();
        anyhow::ensure!(failed.is_empty(), "{}", failed.join("\n"));
        Ok(())
    });
    all(vec![("brag digest --apply", apply_digests(db)), ("skills ingest", ingest), ("brag process", summarized)])
}

/// The GitHub drains, in CLI terms: `brag collect` and `skills outcomes`. Both call `gh` (network),
/// so they belong on a slower schedule than `process`. Blocking.
pub fn collect(db: &Db) -> anyhow::Result<()> {
    let listed = |errors: Vec<String>| -> anyhow::Result<()> {
        anyhow::ensure!(errors.is_empty(), "{}", errors.join("\n"));
        Ok(())
    };
    let collected = BragService::new(db).collect(&GhCli, COLLECT_DAYS).and_then(|s| listed(s.errors));
    let outcomes = telemetry(db).outcomes(&GhCli).and_then(|s| listed(s.errors));
    all(vec![("brag collect", collected), ("skills outcomes", outcomes)])
}

/// Runs off the UI thread. The UI shows the whole error chain; nothing is swallowed.
async fn blocking<T: Send + 'static>(db: State<'_, Db>, f: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    let db = db.inner().clone();
    let joined = tauri::async_runtime::spawn_blocking(move || f(&db)).await;
    joined.map_err(|e| format!("insight task: {e}"))?.map_err(|e| format!("{e:#}"))
}

// ---- skills ---------------------------------------------------------------------------------

#[tauri::command]
pub async fn skills_report(db: State<'_, Db>) -> CmdResult<SkillReport> {
    blocking(db, |db| telemetry(db).report()).await
}

/// Recent invocations (newest first), the things a rating is given to.
#[tauri::command]
pub async fn skills_invocations(db: State<'_, Db>, skill: Option<String>, limit: Option<u32>) -> CmdResult<Vec<Invocation>> {
    blocking(db, move |db| telemetry(db).invocations(skill.as_deref(), limit.unwrap_or(INVOCATIONS_LIMIT))).await
}

/// Thumbs up or down on one invocation. Returns the invocation id.
#[tauri::command]
pub async fn skills_rate(db: State<'_, Db>, invocation: String, rating: Rating) -> CmdResult<String> {
    blocking(db, move |db| telemetry(db).rate(&invocation, rating)).await
}

// ---- brag -----------------------------------------------------------------------------------

/// What `cockpit brag add` takes.
#[derive(Debug, Deserialize)]
pub struct BragAdd {
    pub title: String,
    #[serde(default)]
    pub problem: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub tags: Vec<BragTag>,
    #[serde(default)]
    pub repo: Option<String>,
    /// `YYYY-MM-DD`; today when absent.
    #[serde(default)]
    pub date: Option<String>,
}

#[tauri::command]
pub async fn brag_entries(db: State<'_, Db>, status: Option<BragStatus>) -> CmdResult<Vec<BragEntry>> {
    blocking(db, move |db| BragService::new(db).list(status, None, None)).await
}

/// Approve, hide, or put back to candidate.
#[tauri::command]
pub async fn brag_set_status(db: State<'_, Db>, id: String, status: BragStatus) -> CmdResult<()> {
    blocking(db, move |db| BragService::new(db).set_status(&[id], status).map(|_| ())).await
}

#[tauri::command]
pub async fn brag_edit(db: State<'_, Db>, id: String, edit: BragEdit) -> CmdResult<BragEntry> {
    blocking(db, move |db| BragService::new(db).edit(&id, &edit)).await
}

/// A manual entry: the user's own words, approved as written (as `cockpit brag add`).
#[tauri::command]
pub async fn brag_add(db: State<'_, Db>, entry: BragAdd) -> CmdResult<BragEntry> {
    blocking(db, move |db| {
        BragService::new(db).add(NewBragEntry {
            source_ref: String::new(),
            source: BragSource::Manual,
            date: entry.date.unwrap_or_else(|| today().to_string()),
            title: entry.title,
            problem: entry.problem,
            action: entry.action,
            result: entry.result,
            links: entry.links,
            tags: entry.tags,
            repo: entry.repo,
            confidence: 1.0,
            credited: Credited::Own,
            status: BragStatus::Approved,
            session_id: None,
        })
    })
    .await
}

/// Puts this week's entries in the inbox as one digest. Returns the inbox item id, or `None` when
/// the week has no entries.
#[tauri::command]
pub async fn brag_digest_week(db: State<'_, Db>) -> CmdResult<Option<String>> {
    blocking(db, |db| BragService::new(db).digest_week(today())).await
}

/// The brag document (markdown) for the period containing today. Approved entries only, unless
/// candidates are asked for.
#[tauri::command]
pub async fn brag_export(db: State<'_, Db>, period: Period, include_candidates: Option<bool>) -> CmdResult<String> {
    blocking(db, move |db| BragService::new(db).export(period, ExportFormat::Md, today(), include_candidates.unwrap_or(false), today())).await
}
