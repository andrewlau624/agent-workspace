//! Tauri commands backed by `cockpit_ops`: parse → service → shape. No logic here.
use chrono::{Local, Utc};
use cockpit_core::Db;
use crate::types::CmdError;
use cockpit_ops::chat_tidy::ChatTidyService;
use cockpit_ops::config::{expand_tilde, Config};
use cockpit_ops::github::{GhCli, GithubService, SyncReport};
use cockpit_ops::scheduler::{DueReason, SchedulerService, WorkflowState};
use cockpit_ops::terminals::{Attached, OpenTerminal, RepoCommands, TerminalCommandService, TerminalEvent, TerminalInfo, TerminalService};
use cockpit_agents::launch::BlockingLauncher;
use cockpit_core::project::SessionPlace;
use cockpit_ops::places::{Place, PlaceService, SessionPullRequests};
use cockpit_ops::project_sources::{LinksReport, ProjectIdentity, ProjectSources, SourceCandidate};
use cockpit_ops::repo_setup::{RepoSetup, RepoSetupService, SetupStep, WorktreeSetup};
use cockpit_ops::repos::{GithubStatus, LinkedRepo, RepoService};
use cockpit_ops::reviews::{Gh, ReviewService};
use cockpit_ops::work_items::{Cleanup, NewProject, ProjectPatch, ProjectResource, ResourceKind, SessionMessenger, StartedWork, WorkIntent, WorkItem, WorkItemService};
use cockpit_ops::workflows::{Automation, AutomationEvent, CliAgentRunner, EnableOptions, Job, Proposal, Workflow, WorkflowRun, WorkflowService};
use cockpit_ops::workspaces::{CreateWorktree, Workspace, WorkspaceService};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Manager, State};

type CmdResult<T> = Result<T, CmdError>;

/// The UI shows the whole error chain, with what to do about it when the error says; nothing is swallowed.
fn shape<T>(r: anyhow::Result<T>) -> CmdResult<T> {
    r.map_err(|e| CmdError::from_anyhow(&e))
}

/// Runs work that waits on git, `gh` or an agent off the async runtime's worker threads.
pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(result) => shape(result),
        Err(e) => Err(format!("background task failed: {e}").into()),
    }
}

/// How often a view's forwarder checks whether the view detached.
const DETACH_POLL: Duration = Duration::from_millis(200);
const DEFAULT_RUNS: u32 = 50;
/// Output a view may have been sent and not yet drawn. `Channel::send` never waits for the web view,
/// so without this a flood (`yes`) is pushed into the page as fast as the PTY produces it and piles
/// up there (measured: +250 MB in the web process for 200 MB of output; docs/audit/memory.md).
/// The view acknowledges what xterm has processed (`terminal_ack`); past this much unacknowledged
/// output the forwarder waits, and the wait reaches the process through the PTY as backpressure.
const VIEW_WINDOW: u64 = 1 << 20;
/// How long the forwarder waits for a view that stopped acknowledging (a covered window: WebKit
/// suspends its page). After that the process is not held up: output is left out for this view (the
/// terminal's scrollback keeps it) and the view is redrawn from the scrollback once it answers again.
#[cfg(not(test))]
const VIEW_STALL: Duration = Duration::from_secs(2);
#[cfg(test)]
const VIEW_STALL: Duration = Duration::from_millis(150);
const VIEW_POLL: Duration = Duration::from_millis(2);
/// xterm "full reset" (RIS): sent before the scrollback when a view that fell behind is redrawn.
const TERMINAL_RESET: &[u8] = b"\x1bc";

/// One view following a terminal's output.
struct Attachment {
    terminal: String,
    detached: Arc<AtomicBool>,
    /// Bytes the view has processed, as it reports them.
    acked: Arc<AtomicU64>,
}

/// Long-lived state: the PTYs outlive the views that show them.
#[derive(Default)]
pub struct OpsState {
    terminals: Arc<TerminalService>,
    attachments: Arc<Mutex<HashMap<u64, Attachment>>>,
    next_attachment: AtomicU64,
}

impl OpsState {
    /// Sends the scrollback, then every event, to `channel` until the view detaches or the
    /// process exits. Output crosses as raw bytes (an `ArrayBuffer` in the webview), the exit
    /// as the JSON of `TerminalEvent::Exit`. A terminal has one view: attaching replaces the last.
    fn attach(&self, id: &str, channel: Channel<InvokeResponseBody>) -> anyhow::Result<u64> {
        let Attached { scrollback, events } = self.terminals.attach(id)?;
        let attachment = self.next_attachment.fetch_add(1, Ordering::Relaxed);
        let detached = Arc::new(AtomicBool::new(false));
        let acked = Arc::new(AtomicU64::new(0));
        {
            let mut all = self.attachments.lock().unwrap_or_else(|p| p.into_inner());
            all.retain(|_, a| {
                let stale = a.terminal == id;
                if stale {
                    a.detached.store(true, Ordering::Relaxed);
                }
                !stale
            });
            all.insert(attachment, Attachment { terminal: id.to_owned(), detached: detached.clone(), acked: acked.clone() });
        }
        let attachments = self.attachments.clone();
        let (terminals, terminal) = (self.terminals.clone(), id.to_owned());
        std::thread::Builder::new().name(format!("pty-view-{id}")).spawn(move || {
            let mut events = events;
            let mut sent = scrollback.len() as u64;
            let behind = |sent: u64| sent.saturating_sub(acked.load(Ordering::Relaxed)) > VIEW_WINDOW;
            // The view stopped acknowledging: nothing more is sent to it until it has caught up.
            let mut lagging = false;
            let mut open = channel.send(InvokeResponseBody::Raw(scrollback)).is_ok();
            while open && !detached.load(Ordering::Relaxed) {
                let event = events.recv_timeout(DETACH_POLL);
                if let (Ok(TerminalEvent::Output { .. }), false) = (&event, lagging) {
                    let waiting = std::time::Instant::now();
                    while behind(sent) && !detached.load(Ordering::Relaxed) && waiting.elapsed() < VIEW_STALL {
                        std::thread::sleep(VIEW_POLL);
                    }
                    lagging = behind(sent);
                }
                if lagging && !matches!(event, Ok(TerminalEvent::Exit { .. }) | Err(RecvTimeoutError::Disconnected)) {
                    if !behind(sent) {
                        // It answers again: redraw it from the scrollback, which has everything it missed.
                        match terminals.attach(&terminal) {
                            Ok(fresh) => {
                                events = fresh.events;
                                let redraw = [TERMINAL_RESET, &fresh.scrollback].concat();
                                sent += redraw.len() as u64;
                                lagging = false;
                                open = channel.send(InvokeResponseBody::Raw(redraw)).is_ok();
                            }
                            Err(_) => open = false, // closed meanwhile
                        }
                    }
                    continue;
                }
                open = match event {
                    Ok(TerminalEvent::Output { bytes }) => {
                        sent += bytes.len() as u64;
                        channel.send(InvokeResponseBody::Raw(bytes)).is_ok()
                    }
                    Ok(exit @ TerminalEvent::Exit { .. }) => {
                        let _ = serde_json::to_string(&exit).map(|json| channel.send(InvokeResponseBody::Json(json)));
                        false
                    }
                    Err(RecvTimeoutError::Timeout) => true,
                    Err(RecvTimeoutError::Disconnected) => false,
                };
            }
            // `events` is dropped here, which unsubscribes this view from the terminal.
            attachments.lock().unwrap_or_else(|p| p.into_inner()).remove(&attachment);
        })?;
        Ok(attachment)
    }

    /// The view has drawn this many more bytes of what it was sent.
    fn ack(&self, attachment: u64, bytes: u64) {
        if let Some(a) = self.attachments.lock().unwrap_or_else(|p| p.into_inner()).get(&attachment) {
            a.acked.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    fn detach(&self, attachment: u64) {
        if let Some(a) = self.attachments.lock().unwrap_or_else(|p| p.into_inner()).remove(&attachment) {
            a.detached.store(true, Ordering::Relaxed);
        }
    }
}

/// Runs this crate's migrations and registers its managed state. Called once from `lib.rs` setup.
pub fn init(app: &mut tauri::App, db: &Db) -> anyhow::Result<()> {
    cockpit_ops::init(db)?;
    app.manage(OpsState::default());
    Ok(())
}

fn with_workflows<T>(db: &Db, f: impl FnOnce(&WorkflowService) -> anyhow::Result<T>) -> anyhow::Result<T> {
    with_hosted_workflows(db, None, f)
}

/// `with_workflows` for running them: a run whose worktree the user's session holds is handed to
/// that session through `host` (without one, it is skipped and says so).
fn with_hosted_workflows<T>(db: &Db, host: Option<&AppMessenger>, f: impl FnOnce(&WorkflowService) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let runner = CliAgentRunner;
    let svc = WorkflowService::new(db, cockpit_core::paths::workflows_dir(), Config::load()?, &runner);
    match host {
        Some(host) => f(&svc.with_messenger(host)),
        None => f(&svc),
    }
}

// ───────── background loop (called by background.rs) ─────────

/// One scheduler pass for the wall clock as it is now: fails runs a dead process left behind,
/// then starts every due job on its own thread (one thread per automation and issue or pull
/// request, its jobs in order, so one pull request never waits behind another) and returns
/// without waiting for them. A job is a new run or a parked run whose question was answered.
/// Run failures stay on the run (Automations) and in the `errors` table.
pub fn tick(app: &tauri::AppHandle, db: &Db) -> anyhow::Result<()> {
    start_due(db, Some(AppMessenger(app.state::<crate::agents::Agents>().inner().clone())))
}

fn start_due(db: &Db, host: Option<AppMessenger>) -> anyhow::Result<()> {
    let due = with_workflows(db, |svc| {
        svc.recover_stale()?;
        svc.reevaluate_pauses()?;
        let (due, errors) = svc.due(&Local::now())?;
        for error in errors {
            db.log_error("workflow.tick", &error);
        }
        Ok(due)
    })?;
    let mut by_key: BTreeMap<(String, String), Vec<Job>> = BTreeMap::new();
    for job in due {
        by_key.entry(job.key()).or_default().push(job);
    }
    for ((name, _), batch) in by_key {
        let (db, host) = (db.clone(), host.clone());
        std::thread::Builder::new().name(format!("workflow-{name}")).spawn(move || {
            for job in batch {
                if let Err(e) = with_hosted_workflows(&db, host.as_ref(), |svc| svc.run_job(&job)) {
                    db.log_error("workflow.run", &format!("{name}: {e:#}"));
                }
            }
        })?;
    }
    Ok(())
}

/// One GitHub sync of the linked repos (none linked: does nothing). Waits on `gh`.
pub fn github_poll(db: &Db) -> anyhow::Result<SyncReport> {
    // A repo that failed is on the Repositories screen (github_status); the loop goes on.
    GithubService::new(db, &GhCli, &Config::load()?).sync(Utc::now())
}

/// Archives the finished chats the tidy rules cover (`ChatTidyService::sweep`). Run after a GitHub sync, so the pull
/// request states it reads are fresh.
pub fn chat_tidy(db: &Db) -> anyhow::Result<()> {
    ChatTidyService::new(db, cockpit_core::paths::scratch()).sweep(Utc::now()).map(drop)
}

/// Days a chat may sit finished before it is archived on its own (`chats.archive_after_days`); 0 = never.
#[tauri::command]
pub async fn chat_archive_after_days(db: State<'_, Db>) -> CmdResult<u32> {
    let db = db.inner().clone();
    blocking(move || ChatTidyService::new(&db, cockpit_core::paths::scratch()).archive_after_days()).await
}

#[tauri::command]
pub async fn chat_archive_after_days_set(db: State<'_, Db>, days: u32) -> CmdResult<u32> {
    let db = db.inner().clone();
    blocking(move || ChatTidyService::new(&db, cockpit_core::paths::scratch()).set_archive_after_days(days)).await
}

/// Runs the worktree setups queued since the last pass (`RepoSetupService::run_pending`). `first`: the app just
/// started, so a setup still marked running was cut off when it quit, and is failed first.
pub fn setup_pass(db: &Db, first: bool) -> anyhow::Result<()> {
    let workspaces = WorkspaceService::new(db, Config::load()?.worktree_root());
    let setups = RepoSetupService::new(db);
    if first {
        setups.fail_interrupted(&workspaces)?;
    }
    setups.run_pending(&workspaces).map(drop)
}

// ───────── terminals ─────────

/// Where a terminal starts: the given folder, or the home directory for a session without one.
fn terminal_cwd(cwd: Option<String>) -> anyhow::Result<PathBuf> {
    match cwd {
        Some(cwd) => Ok(expand_tilde(&cwd)),
        None => std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("HOME is not set")),
    }
}

#[tauri::command]
pub async fn terminal_open(state: State<'_, OpsState>, cwd: Option<String>, cols: u16, rows: u16) -> CmdResult<TerminalInfo> {
    let open = || -> anyhow::Result<TerminalInfo> {
        let id = state.terminals.open(OpenTerminal { cols, rows, ..OpenTerminal::shell(terminal_cwd(cwd)?) })?;
        state.terminals.list().into_iter().find(|t| t.id == id).ok_or_else(|| anyhow::anyhow!("terminal {id} closed while opening"))
    };
    shape(open())
}

/// "Run…": a terminal in `cwd` with `command` typed into its shell; `command` becomes the one offered next time in `repo`.
#[tauri::command]
pub async fn terminal_run(state: State<'_, OpsState>, db: State<'_, Db>, cwd: String, repo: String, command: String, cols: u16, rows: u16) -> CmdResult<TerminalInfo> {
    let run = || -> anyhow::Result<TerminalInfo> {
        TerminalCommandService::new(db.inner()).remember(&repo, &command)?;
        let id = state.terminals.run(OpenTerminal { cols, rows, ..OpenTerminal::shell(terminal_cwd(Some(cwd))?) }, &command)?;
        state.terminals.list().into_iter().find(|t| t.id == id).ok_or_else(|| anyhow::anyhow!("terminal {id} closed while opening"))
    };
    shape(run())
}

/// What "Run…" offers in the folder `path` of `repo`: the command last run in that repo, and the folder's
/// `package.json` scripts and Makefile targets.
#[tauri::command]
pub async fn terminal_commands(db: State<'_, Db>, repo: String, path: String) -> CmdResult<RepoCommands> {
    let db = db.inner().clone();
    blocking(move || TerminalCommandService::new(&db).commands(&repo, &expand_tilde(&path))).await
}

/// The terminals started in `cwd` (home when absent), oldest first.
#[tauri::command]
pub async fn terminals_list(state: State<'_, OpsState>, cwd: Option<String>) -> CmdResult<Vec<TerminalInfo>> {
    let cwd = shape(terminal_cwd(cwd))?.to_string_lossy().into_owned();
    Ok(state.terminals.list().into_iter().filter(|t| t.cwd == cwd).collect())
}

#[tauri::command]
pub async fn terminal_write(state: State<'_, OpsState>, id: String, data: String) -> CmdResult<()> {
    shape(state.terminals.write(&id, data.as_bytes()))
}

#[tauri::command]
pub async fn terminal_resize(state: State<'_, OpsState>, id: String, cols: u16, rows: u16) -> CmdResult<()> {
    shape(state.terminals.resize(&id, cols, rows))
}

#[tauri::command]
pub async fn terminal_close(state: State<'_, OpsState>, id: String) -> CmdResult<()> {
    shape(state.terminals.close(&id))
}

/// Returns the attachment id to pass to `terminal_detach`. The first channel message is the scrollback.
#[tauri::command]
pub async fn terminal_attach(state: State<'_, OpsState>, id: String, on_event: Channel<InvokeResponseBody>) -> CmdResult<u64> {
    shape(state.attach(&id, on_event))
}

/// Flow control: the view reports how many bytes of output xterm has processed since its last report.
#[tauri::command]
pub async fn terminal_ack(state: State<'_, OpsState>, attachment: u64, bytes: u64) -> CmdResult<()> {
    state.ack(attachment, bytes);
    Ok(())
}

#[tauri::command]
pub async fn terminal_detach(state: State<'_, OpsState>, attachment: u64) -> CmdResult<()> {
    state.detach(attachment);
    Ok(())
}

// ───────── workflows ─────────

/// One file in the workflows directory: the parsed workflow, or why it is invalid.
#[derive(Debug, Clone, Serialize)]
pub struct WorkflowEntry {
    pub path: String,
    pub workflow: Option<Workflow>,
    pub error: Option<String>,
    /// Scheduler state; absent until the first tick saw the workflow.
    pub state: Option<WorkflowState>,
    pub last_run: Option<WorkflowRun>,
}

fn workflow_entries(db: &Db, with_history: bool) -> anyhow::Result<Vec<WorkflowEntry>> {
    with_workflows(db, |svc| {
        let mut states: HashMap<String, WorkflowState> = SchedulerService::new(db).states()?.into_iter().map(|s| (s.name.clone(), s)).collect();
        svc.load_all()?
            .into_iter()
            .map(|(path, loaded)| {
                let path = path.to_string_lossy().into_owned();
                Ok(match loaded {
                    Ok(workflow) => {
                        let last_run = if with_history { svc.runs(Some(&workflow.name), 1)?.pop() } else { None };
                        WorkflowEntry { path, state: states.remove(&workflow.name), last_run, workflow: Some(workflow), error: None }
                    }
                    Err(e) => WorkflowEntry { path, workflow: None, error: Some(format!("{e:#}")), state: None, last_run: None },
                })
            })
            .collect()
    })
}

#[tauri::command]
pub async fn workflows_list(db: State<'_, Db>) -> CmdResult<Vec<WorkflowEntry>> {
    shape(workflow_entries(&db, true))
}

/// Re-reads every workflow file; invalid ones carry their error.
#[tauri::command]
pub async fn workflows_validate(db: State<'_, Db>) -> CmdResult<Vec<WorkflowEntry>> {
    shape(workflow_entries(&db, false))
}

/// "Run now": resolves when the run has finished. The run row exists (status `running`) from the start.
/// With `work_item_id` the workflow runs on that project, issue or pull request: what a
/// GitHub-triggered workflow needs when no new event is there to start it.
#[tauri::command]
pub async fn workflow_run(db: State<'_, Db>, agents: State<'_, crate::agents::Agents>, name: String, work_item_id: Option<String>) -> CmdResult<WorkflowRun> {
    let (db, host) = (db.inner().clone(), AppMessenger(agents.inner().clone()));
    blocking(move || {
        with_hosted_workflows(&db, Some(&host), |svc| {
            svc.recover_stale()?;
            let workflow = svc.load(&name)?;
            match &work_item_id {
                Some(item) => svc.run_on_item(&workflow, item, &[]),
                None => svc.run(&workflow, DueReason::Manual, &[]),
            }
        })
    })
    .await
}

/// Newest first. With `work_item_id`: that project's runs (its Activity rows), skipped ones aside.
#[tauri::command]
pub async fn workflow_runs(db: State<'_, Db>, name: Option<String>, work_item_id: Option<String>, limit: Option<u32>) -> CmdResult<Vec<WorkflowRun>> {
    shape(with_workflows(&db, |svc| match &work_item_id {
        Some(item) => svc.runs_of_item(item, limit.unwrap_or(DEFAULT_RUNS)),
        None => svc.runs(name.as_deref(), limit.unwrap_or(DEFAULT_RUNS)),
    }))
}

// ───────── automations (the library over the workflow files) ─────────

/// The library that ships with the app (installed or not), then the user's own files.
#[tauri::command]
pub async fn automations_list(db: State<'_, Db>) -> CmdResult<Vec<Automation>> {
    shape(with_workflows(&db, |svc| svc.automations()))
}

/// The switch and the scope chooser: writes the library file on first use, sets `enabled`, and
/// applies `options` (repos, projects, time of day, folder) to the file. Returns the list again.
#[tauri::command]
pub async fn automation_enable(db: State<'_, Db>, name: String, on: bool, options: Option<EnableOptions>) -> CmdResult<Vec<Automation>> {
    shape(with_workflows(&db, |svc| {
        svc.enable(&name, on, &options.unwrap_or_default())?;
        svc.automations()
    }))
}

/// One-click resume of an automation that paused itself after failing.
#[tauri::command]
pub async fn automation_resume(db: State<'_, Db>, name: String) -> CmdResult<Vec<Automation>> {
    shape(with_workflows(&db, |svc| {
        svc.resume_automation(&name)?;
        svc.automations()
    }))
}

/// The automation's Events tab: every event it saw and what became of it, newest first.
#[tauri::command]
pub async fn automation_events(db: State<'_, Db>, name: String, limit: Option<u32>) -> CmdResult<Vec<AutomationEvent>> {
    shape(with_workflows(&db, |svc| svc.events(&name, limit.unwrap_or(DEFAULT_RUNS))))
}

/// Plain-words setup: a cheap model call turns the sentence into a definition; the answer is a
/// decision card in the inbox. The automation is created only when that card is answered "Add"
/// (the next scheduler pass applies it).
#[tauri::command]
pub async fn automation_propose(db: State<'_, Db>, description: String) -> CmdResult<Proposal> {
    let db = db.inner().clone();
    blocking(move || with_workflows(&db, |svc| svc.propose(&description, None))).await
}

// ───────── GitHub ─────────

#[tauri::command]
pub async fn github_sync(db: State<'_, Db>) -> CmdResult<SyncReport> {
    let db = db.inner().clone();
    blocking(move || {
        let config = Config::load().inspect_err(|e| {
            // A config.toml that cannot be read stops every sync: say so where the Repositories screen looks.
            if let Err(recorded) = RepoService::new(&db).record_run(&cockpit_core::now(), None, Some(&format!("{e:#}"))) {
                db.log_error("app.github_sync", &format!("could not record that the config failed ({e:#}): {recorded:#}"));
            }
        })?;
        GithubService::new(&db, &GhCli, &config).sync(Utc::now())
    })
    .await
}

/// Links the repository cloned at `folder`: it is polled from now on, and worktrees are cut from that clone.
#[tauri::command]
pub async fn repo_add(db: State<'_, Db>, folder: String) -> CmdResult<LinkedRepo> {
    let db = db.inner().clone();
    blocking(move || RepoService::new(&db).add(&expand_tilde(&folder))).await
}

/// The repo's setup recipe (Settings → Repositories).
#[tauri::command]
pub async fn repo_setup_get(db: State<'_, Db>, repo: String) -> CmdResult<RepoSetup> {
    shape(RepoSetupService::new(&db).get(&repo))
}

#[tauri::command]
pub async fn repo_setup_set(db: State<'_, Db>, repo: String, steps: Vec<SetupStep>) -> CmdResult<RepoSetup> {
    shape(RepoSetupService::new(&db).set(&repo, &steps))
}

/// How the setup went in each worktree of a project.
#[tauri::command]
pub async fn worktree_setups(db: State<'_, Db>, work_item_id: String) -> CmdResult<Vec<WorktreeSetup>> {
    shape(RepoSetupService::new(&db).of_work_item(&work_item_id))
}

/// Queues a worktree's setup again; the background loop runs it within seconds.
#[tauri::command]
pub async fn worktree_setup_retry(db: State<'_, Db>, workspace_id: String) -> CmdResult<WorktreeSetup> {
    shape(RepoSetupService::new(&db).retry(&workspace_id))
}

#[tauri::command]
pub async fn repo_list(db: State<'_, Db>) -> CmdResult<Vec<LinkedRepo>> {
    shape(repos(&db).and_then(|r| r.list()))
}

/// Stops polling `owner/name`. Projects, sessions and worktrees made from it stay.
#[tauri::command]
pub async fn repo_remove(db: State<'_, Db>, repo: String) -> CmdResult<()> {
    shape(RepoService::new(&db).remove(&repo))
}

/// Linked repos with their last sync and its error, and the state of the last sync as a whole.
#[tauri::command]
pub async fn github_status(db: State<'_, Db>) -> CmdResult<GithubStatus> {
    shape(repos(&db).and_then(|r| r.status()))
}

/// The repo list, with the repos config.toml names (the older way of linking) read in.
fn repos(db: &Db) -> anyhow::Result<RepoService<'_>> {
    let repos = RepoService::new(db);
    // A config.toml that cannot be read is reported by sync; the list still shows what is linked.
    if let Ok(config) = Config::load() {
        repos.import_config(&config)?;
    }
    Ok(repos)
}

// ───────── workspaces ─────────

/// `cockpit_ops::workspaces::CreateWorktree` as the UI sends it.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateWorktreeRequest {
    /// Any path inside the local clone.
    pub repo_path: String,
    pub work_item_id: Option<String>,
    pub branch: Option<String>,
    pub base: Option<String>,
    pub fetch: bool,
}

#[tauri::command]
pub async fn workspaces_list(db: State<'_, Db>, work_item_id: Option<String>) -> CmdResult<Vec<Workspace>> {
    shape(Config::load().and_then(|config| WorkspaceService::new(&db, config.worktree_root()).list(work_item_id.as_deref())))
}

#[tauri::command]
pub async fn workspace_create(db: State<'_, Db>, request: CreateWorktreeRequest) -> CmdResult<Workspace> {
    let db = db.inner().clone();
    blocking(move || {
        let CreateWorktreeRequest { repo_path, work_item_id, branch, base, fetch } = request;
        WorkspaceService::new(&db, Config::load()?.worktree_root()).create(&CreateWorktree { repo_path: expand_tilde(&repo_path), work_item_id, branch, base, fetch, fetch_pull: None })
    })
    .await
}

/// Refuses a worktree with uncommitted work unless `force`.
#[tauri::command]
pub async fn workspace_remove(db: State<'_, Db>, id_or_path: String, force: bool) -> CmdResult<Workspace> {
    let db = db.inner().clone();
    blocking(move || WorkspaceService::new(&db, Config::load()?.worktree_root()).remove(&id_or_path, force)).await
}

// ───────── work items ─────────

#[derive(Debug, Clone, Deserialize)]
pub struct PromoteRequest {
    pub session_id: String,
    /// The name of the new project. Ignored with `work_item_id`.
    #[serde(default)]
    pub title: String,
    /// An existing project to put the session in.
    #[serde(default)]
    pub work_item_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemWorktreeRequest {
    pub work_item_id: String,
    /// A path inside the clone; absent: the clone config.toml maps the item's repo to.
    pub repo_path: Option<String>,
    /// Absent: a pull request's head branch, else a branch named after the item.
    pub branch: Option<String>,
}

#[tauri::command]
pub async fn work_items_list(db: State<'_, Db>) -> CmdResult<Vec<WorkItem>> {
    shape(WorkItemService::new(&db).list())
}

#[tauri::command]
pub async fn session_promote(db: State<'_, Db>, request: PromoteRequest) -> CmdResult<WorkItem> {
    let project = shape(WorkItemService::new(&db).promote(&request.session_id, &request.title, request.work_item_id.as_deref()))?;
    session_joined_in_background(&db, project.id.clone(), request.session_id.clone(), Joined::Later);
    Ok(project)
}

#[tauri::command]
pub async fn archived_work_items(db: State<'_, Db>) -> CmdResult<Vec<WorkItem>> {
    shape(WorkItemService::new(&db).list_archived())
}

/// Creates the item's worktree, or returns the one it already has.
#[tauri::command]
pub async fn work_item_create_worktree(db: State<'_, Db>, request: ItemWorktreeRequest) -> CmdResult<Workspace> {
    let db = db.inner().clone();
    blocking(move || WorkItemService::new(&db).create_worktree(&Config::load()?, &request.work_item_id, request.repo_path.as_deref().map(expand_tilde), request.branch)).await
}

// ───────── projects ─────────

/// A new project: a title, optionally the folder its sessions start in, optionally an issue or
/// pull request URL (the project is then that issue or pull request).
#[tauri::command]
pub async fn project_create(db: State<'_, Db>, project: NewProject) -> CmdResult<WorkItem> {
    shape(WorkItemService::new(&db).create_project(&project))
}

/// Renames, describes, pins, or marks done / reopens a project. Absent fields stay as they are.
#[tauri::command]
pub async fn project_update(db: State<'_, Db>, work_item_id: String, patch: ProjectPatch) -> CmdResult<WorkItem> {
    shape(WorkItemService::new(&db).update(&work_item_id, &patch))
}

/// Deletes the project with its resources and artifacts. Its sessions stay, as chats.
#[tauri::command]
pub async fn project_delete(db: State<'_, Db>, work_item_id: String) -> CmdResult<()> {
    shape(WorkItemService::new(&db).remove(&work_item_id))
}

#[tauri::command]
pub async fn project_resources(db: State<'_, Db>, work_item_id: String) -> CmdResult<Vec<ProjectResource>> {
    shape(WorkItemService::new(&db).resources(&work_item_id))
}

/// Adds a folder, file, url, or github (issue / pull request URL) resource; `repo` takes the clone's folder.
#[tauri::command]
pub async fn project_resource_add(db: State<'_, Db>, work_item_id: String, kind: ResourceKind, value: String, label: Option<String>, primary: Option<bool>) -> CmdResult<ProjectResource> {
    let db = db.inner().clone();
    blocking(move || {
        let projects = WorkItemService::new(&db);
        match kind {
            ResourceKind::Repo => projects.add_repo(&Config::load()?, &work_item_id, &expand_tilde(&value)),
            _ => projects.add_resource(&work_item_id, kind, &value, label.as_deref(), primary.unwrap_or(false)),
        }
    })
    .await
}

#[tauri::command]
pub async fn project_resource_remove(db: State<'_, Db>, resource_id: String) -> CmdResult<()> {
    shape(WorkItemService::new(&db).remove_resource(&resource_id))
}

/// Makes a folder or repository the place the project's sessions start.
#[tauri::command]
pub async fn project_resource_set_primary(db: State<'_, Db>, resource_id: String) -> CmdResult<()> {
    shape(WorkItemService::new(&db).set_primary_resource(&resource_id))
}

/// Adds a repository (its clone) the project also works in: it gets a worktree on the project's branch.
#[tauri::command]
pub async fn project_add_repo(db: State<'_, Db>, work_item_id: String, folder: String) -> CmdResult<ProjectResource> {
    let db = db.inner().clone();
    blocking(move || WorkItemService::new(&db).add_repo(&Config::load()?, &work_item_id, &expand_tilde(&folder))).await
}

// ───────── connected sources and Generate (cockpit_ops::project_sources) ─────────

fn with_sources<T>(db: &Db, f: impl FnOnce(&ProjectSources) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let runner = CliAgentRunner;
    f(&ProjectSources::new(db, &runner, Gh::default(), &crate::connectors::CachedLinear(db)))
}

/// When a session came into its project.
pub(crate) enum Joined {
    /// It started there: its first message carried the project brief.
    AtStart,
    /// It was moved or promoted into the project while it ran: the brief goes with its next turn.
    Later,
}

/// After a session joins a project: links its GitHub repos and attaches the project's missing pull requests and Linear
/// issues (`ProjectSources::session_joined`, no model-written summaries, so it stays cheap), then, for a session that
/// joined `Later`, queues the project brief as its next-turn note (`WorkItemService::brief_joined_session`), so it
/// names what was just attached. Not awaited; the project's resources list picks the rows up from the `changes` table.
pub(crate) fn session_joined_in_background(db: &Db, project_id: String, session_id: String, joined: Joined) {
    let db = db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = with_sources(&db, |s| s.session_joined(&project_id, &session_id)) {
            db.log_error("project_generate_links", &format!("linking project {project_id} after session {session_id} joined it: {e:#}"));
        }
        match joined {
            Joined::AtStart => {}
            Joined::Later => {
                if let Err(e) = WorkItemService::new(&db).brief_joined_session(&project_id, &session_id) {
                    db.log_error("project_brief", &format!("telling session {session_id} about project {project_id} it joined: {e:#}"));
                }
            }
        }
    });
}

/// The user's open items to link: `github` (pull requests and issues they are involved in, via
/// `gh search`) or `linear` (issues assigned to them, via the Linear connector; cached six hours
/// unless `refresh`). Read only.
#[tauri::command]
pub async fn source_candidates(db: State<'_, Db>, service: String, refresh: Option<bool>) -> CmdResult<Vec<SourceCandidate>> {
    let db = db.inner().clone();
    blocking(move || with_sources(&db, |s| s.candidates(&service, refresh.unwrap_or(false)))).await
}

/// Links a pasted or picked URL: a GitHub pull request or issue, a Linear issue, or any web page.
#[tauri::command]
pub async fn project_source_add(db: State<'_, Db>, work_item_id: String, url: String, title: Option<String>, state: Option<String>) -> CmdResult<ProjectResource> {
    let db = db.inner().clone();
    blocking(move || with_sources(&db, |s| s.add(&work_item_id, &url, title.as_deref(), state.as_deref()))).await
}

/// Reads a Linear source's title and state (one cheap model run unless cached).
#[tauri::command]
pub async fn project_source_resolve(db: State<'_, Db>, work_item_id: String, resource_id: String) -> CmdResult<ProjectResource> {
    let db = db.inner().clone();
    blocking(move || with_sources(&db, |s| s.resolve(&work_item_id, &resource_id))).await
}

/// Generate › Name and description: a proposal, not applied (the app applies it with an undo).
#[tauri::command]
pub async fn project_generate_identity(db: State<'_, Db>, work_item_id: String) -> CmdResult<ProjectIdentity> {
    let db = db.inner().clone();
    blocking(move || with_sources(&db, |s| s.generate_identity(&work_item_id))).await
}

/// Generate › Links and artifacts: attaches missing pull requests, issues and Linear issues and
/// writes a summary artifact for each open pull request that has none.
#[tauri::command]
pub async fn project_generate_links(db: State<'_, Db>, work_item_id: String) -> CmdResult<LinksReport> {
    let db = db.inner().clone();
    blocking(move || {
        let runner = CliAgentRunner;
        let reviews = ReviewService::new(&db, &runner, Gh::default(), Config::load()?);
        ProjectSources::new(&db, &runner, Gh::default(), &crate::connectors::CachedLinear(&db)).generate_links(&work_item_id, Some(&reviews))
    })
    .await
}

/// Where a new session of the project would run, without creating anything.
#[tauri::command]
pub async fn project_place(db: State<'_, Db>, work_item_id: String) -> CmdResult<SessionPlace> {
    let db = db.inner().clone();
    blocking(move || WorkItemService::new(&db).place(&Config::load()?, &work_item_id, false)).await
}

/// Every folder a new session of the project can run in: its worktrees, folders and repos, the
/// folders its sessions use, and every worktree git lists for those repos.
#[tauri::command]
pub async fn project_places(db: State<'_, Db>, work_item_id: String) -> CmdResult<Vec<Place>> {
    let db = db.inner().clone();
    blocking(move || PlaceService::new(&db, cockpit_core::paths::scratch()).for_project(&work_item_id)).await
}

/// The session's own places (`PlaceService::for_session`): its own folder first, then its project's, the folders of
/// the sessions it started, and their repos' main checkouts; not the other worktrees git lists for those repos.
#[tauri::command]
pub async fn session_places(db: State<'_, Db>, session_id: String) -> CmdResult<Vec<Place>> {
    let db = db.inner().clone();
    blocking(move || PlaceService::new(&db, cockpit_core::paths::scratch()).for_session(&session_id)).await
}

/// Where a terminal of the session can open: `session_places` plus its pull requests' clones and the worktree on each
/// one's head branch, marked with it; its own folder first, then its pull requests' places.
#[tauri::command]
pub async fn session_terminal_places(db: State<'_, Db>, session_id: String) -> CmdResult<Vec<Place>> {
    let db = db.inner().clone();
    blocking(move || PlaceService::new(&db, cockpit_core::paths::scratch()).for_terminal(&session_id)).await
}

/// The session's pull requests: the ones on the branches of its places, and its project's.
#[tauri::command]
pub async fn session_pull_requests(db: State<'_, Db>, session_id: String) -> CmdResult<Vec<WorkItem>> {
    let db = db.inner().clone();
    blocking(move || PlaceService::new(&db, cockpit_core::paths::scratch()).pull_requests(&session_id)).await
}

/// `session_pull_requests` of many sessions at once, by id: what lists of sessions mark their rows with.
#[tauri::command]
pub async fn sessions_pull_requests(db: State<'_, Db>, session_ids: Vec<String>) -> CmdResult<Vec<SessionPullRequests>> {
    let db = db.inner().clone();
    let read = db.clone();
    logged(&db, "app.sessions_pull_requests", blocking(move || PlaceService::new(&read, cockpit_core::paths::scratch()).pull_requests_by_session(&session_ids)).await)
}

/// A read the app makes in the background on every change (not on the user's click): its failure is a diagnostic in
/// `errors`, not a toast. The views keep what they last showed and the next change reads again.
pub(crate) fn logged<T>(db: &Db, origin: &str, result: CmdResult<T>) -> CmdResult<T> {
    if let Err(e) = &result {
        db.log_error(origin, &e.message);
    }
    result
}

/// Sends work (`work_item_start`'s intent, a workflow run handed to a session) to a session that exists, the way the composer does (queued
/// behind a running turn). New sessions are started by the agents crate's launcher.
#[derive(Clone)]
struct AppMessenger(crate::agents::Agents);

impl SessionMessenger for AppMessenger {
    fn send(&self, session_id: &str, text: &str) -> anyhow::Result<()> {
        tauri::async_runtime::block_on(self.0.send_message(session_id, text, &[])).map(drop)
    }
}

/// Picks a project (or one of its pull requests) up: worktrees for its repos (a pull request's on
/// its head branch), then a session there whose first prompt explains the ticket. Calling it again
/// returns the session that exists. With `intent`, its prompt (fix the failing checks, address
/// the review, ...) goes to the project's session on the pull request's branch, or starts one.
#[tauri::command]
pub async fn work_item_start(db: State<'_, Db>, agents: State<'_, crate::agents::Agents>, work_item_id: String, intent: Option<WorkIntent>) -> CmdResult<StartedWork> {
    let db = db.inner().clone();
    // The session is started by the agents crate's launcher, like every other.
    let starter = BlockingLauncher { agents: agents.inner().clone(), runtime: tokio::runtime::Handle::current() };
    let messenger = AppMessenger(agents.inner().clone());
    blocking(move || {
        let items = WorkItemService::new(&db);
        match intent {
            Some(intent) => items.start_with(&Config::load()?, &work_item_id, intent, &starter, &messenger),
            None => items.start(&Config::load()?, &work_item_id, &starter),
        }
    })
    .await
}

/// The user looked at the project: what was said on it so far stops asking for attention.
#[tauri::command]
pub async fn work_item_mark_seen(db: State<'_, Db>, work_item_id: String) -> CmdResult<()> {
    shape(WorkItemService::new(&db).mark_seen(&work_item_id))
}

/// Removes every worktree of the project. One with uncommitted work is kept and reported, unless `force`.
#[tauri::command]
pub async fn work_item_cleanup(db: State<'_, Db>, work_item_id: String, force: bool) -> CmdResult<Cleanup> {
    let db = db.inner().clone();
    blocking(move || WorkItemService::new(&db).cleanup(&Config::load()?, &work_item_id, force)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_ops::workflows::RunStatus;
    use std::time::Instant;

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn temp_home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cockpit-app-{name}-{}", cockpit_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_view_gets_scrollback_then_output_and_detaching_unsubscribes() {
        let dir = temp_home("term");
        let state = OpsState::default();
        let id = state.terminals.open(OpenTerminal::command(&dir, &["sh", "-c", "echo first; read line; echo second-$line; read line"])).unwrap();
        let view = || {
            let seen = Arc::new(Mutex::new((Vec::<u8>::new(), Vec::<String>::new())));
            let sink = seen.clone();
            let channel = Channel::new(move |body| {
                let mut seen = sink.lock().unwrap();
                match body {
                    InvokeResponseBody::Raw(bytes) => seen.0.extend(bytes),
                    InvokeResponseBody::Json(json) => seen.1.push(json),
                }
                Ok(())
            });
            (seen, channel)
        };
        let text = |seen: &Arc<Mutex<(Vec<u8>, Vec<String>)>>| String::from_utf8_lossy(&seen.lock().unwrap().0).into_owned();

        let (first, channel) = view();
        let attachment = state.attach(&id, channel).unwrap();
        wait_for("first output", || text(&first).contains("first"));
        state.detach(attachment);
        wait_for("the forwarder to stop", || Arc::strong_count(&state.attachments) == 1);
        state.terminals.write(&id, b"x\n").unwrap();

        // The second view replays what the first one missed, then follows; it replaces nothing live.
        let (second, channel) = view();
        state.attach(&id, channel).unwrap();
        wait_for("replayed and new output", || text(&second).contains("first") && text(&second).contains("second-x"));
        assert!(!text(&first).contains("second-x"));
        state.terminals.close(&id).unwrap();
        wait_for("the exit event", || second.lock().unwrap().1.iter().any(|json| json.contains("\"type\":\"exit\"")));
        wait_for("the forwarder to stop", || state.attachments.lock().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_view_that_stops_acknowledging_is_not_flooded_and_is_redrawn_when_it_answers() {
        let dir = temp_home("term-flow");
        let state = OpsState::default();
        // 8 MB of output once a line is typed, then a marker.
        let id = state.terminals.open(OpenTerminal::command(&dir, &["sh", "-c", "read go; yes 0123456789abcdef | head -c 8000000; echo; echo END-OF-FLOOD; read line"])).unwrap();
        let seen = Arc::new(Mutex::new(Vec::<u8>::new()));
        let sink = seen.clone();
        let channel = Channel::new(move |body| {
            if let InvokeResponseBody::Raw(bytes) = body {
                sink.lock().unwrap().extend(bytes);
            }
            Ok(())
        });
        let attachment = state.attach(&id, channel).unwrap();
        state.terminals.write(&id, b"go\n").unwrap();

        // The process is not held up by the silent view: the whole flood reaches the terminal's scrollback...
        wait_for("the flood to end", || String::from_utf8_lossy(&state.terminals.attach(&id).unwrap().scrollback).contains("END-OF-FLOOD"));
        // ...while the view was sent about one window of it, not 8 MB.
        let got = seen.lock().unwrap().len() as u64;
        assert!(got < 3 * VIEW_WINDOW, "the silent view was sent {got} bytes");
        assert!(!String::from_utf8_lossy(&seen.lock().unwrap()).contains("END-OF-FLOOD"));

        // It answers again: it is reset and redrawn from the scrollback, and follows from there.
        state.ack(attachment, got);
        wait_for("the redraw", || {
            let seen = seen.lock().unwrap();
            seen[got as usize..].starts_with(TERMINAL_RESET) && String::from_utf8_lossy(&seen).contains("END-OF-FLOOD")
        });
        state.ack(attachment, seen.lock().unwrap().len() as u64 - got);
        state.terminals.write(&id, b"echo after\n").unwrap();
        state.terminals.close(&id).unwrap();
        wait_for("the forwarder to stop", || state.attachments.lock().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_tick_starts_due_runs_without_waiting_and_an_empty_config_polls_nothing() {
        let home = temp_home("tick");
        std::env::set_var("COCKPIT_HOME", &home);
        let db = Db::open_default().unwrap();
        cockpit_ops::init(&db).unwrap();
        std::fs::create_dir_all(cockpit_core::paths::workflows_dir()).unwrap();
        std::fs::write(cockpit_core::paths::workflows_dir().join("beat.yaml"), "name: beat\ntrigger: { every: 6h }\nrun: sleep 1; echo beat-ran\n").unwrap();

        // A long interval: with a short one the wall clock can cross the next grid point during the
        // test (the run itself takes a second), making the last tick legitimately due again.
        github_poll(&db).unwrap();
        // The first tick only schedules a new workflow; once its time has passed, the next one runs it.
        start_due(&db, None).unwrap();
        assert!(workflow_entries(&db, true).unwrap()[0].state.as_ref().unwrap().next_run.is_some());
        db.conn().unwrap().execute("UPDATE workflow_state SET next_run = '2020-01-01T00:00:00Z' WHERE name = 'beat'", []).unwrap();
        let started = Instant::now();
        start_due(&db, None).unwrap();
        assert!(started.elapsed() < Duration::from_millis(900), "tick waited for the run");
        let last = || workflow_entries(&db, true).unwrap().remove(0).last_run;
        wait_for("the run to finish", || last().is_some_and(|r| r.status == RunStatus::Succeeded && r.output_tail.contains("beat-ran")));
        // A tick while nothing is due starts nothing.
        start_due(&db, None).unwrap();
        assert_eq!(with_workflows(&db, |svc| svc.runs(Some("beat"), 10)).unwrap().len(), 1);
        std::fs::remove_dir_all(home).unwrap();
    }
}
