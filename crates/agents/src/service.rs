//! `AgentService`: the facade the Tauri app (and the CLI) calls. It routes each call to the right
//! adapter, and its bridge turns adapter events into session state and inbox items, and answered
//! inbox items back into replies.
use crate::adapter::{AgentAdapter, Capabilities};
use crate::claude::owner::{self, OwnerKind, Processes, SessionOwner, SystemProcesses};
use crate::claude::transcript::FollowFrom;
use crate::claude::ClaudeAdapter;
use crate::codex::CodexAdapter;
use crate::inspect::types::{Applied, Effort, InspectUpdate, ModelInfo, ModelsSource, SessionInspection, SettingChange};
use crate::inspect::{store as settings, transcript, InspectService, LiveData};
use crate::opencode::OpenCodeAdapter;
use crate::routing::windows::RateLimitReport;
use crate::routing::{ModelFactsService, UsageWindowService};
use crate::timing::types::TurnTiming;
use crate::timing::TurnTimingService;
use crate::types::{AgentEvent, Message, MessageSender, Role, PermissionKind, PermissionMode, PermissionRequest, QuestionRequest, Reply, RequestId, SessionId, SessionSummary, StartOpts, UsageKind};
use anyhow::{Context, Result};
use cockpit_core::inbox::{InboxService, NewInboxItem};
use cockpit_core::lifecycle::{SessionLifecycle, StopRecord};
use cockpit_core::next_turn::{NextTurnService, NoteKind, SessionNotes};
use cockpit_core::project::ProjectContext;
use cockpit_core::sessions::{Derived, Session, SessionSeen, SessionService};
use cockpit_core::types::{Harness, InboxKind, InboxState, SessionOrigin, SessionState};
use cockpit_core::Db;
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod lifecycle;
mod live;

/// `payload.source` of inbox items created from adapter events.
pub const ADAPTER_SOURCE: &str = "adapter";
const ANSWER_POLL: Duration = Duration::from_millis(400);
/// `errors` origin for a session started or reopened without the cockpit MCP server.
pub(crate) const COCKPIT_MCP_ORIGIN: &str = "agents.cockpit_mcp";

/// A permission/question an adapter is holding open, keyed by its inbox item.
#[derive(Debug, Clone)]
struct PendingRequest {
    harness: Harness,
    request_id: RequestId,
    session_id: String,
}

pub struct AgentService {
    db: Db,
    adapters: HashMap<Harness, Arc<dyn AgentAdapter>>,
    /// Kept besides `adapters` for the transcript tail, which only Claude Code has.
    claude: Option<Arc<ClaudeAdapter>>,
    /// Kept besides `adapters` for its model list and next-turn settings, which only Codex has.
    codex: Option<Arc<CodexAdapter>>,
    /// inbox item id → the adapter request it answers.
    pending: Mutex<HashMap<String, PendingRequest>>,
    /// Sessions whose names were read from their transcript, with the `updated_at` they had then.
    named: Mutex<HashMap<String, String>>,
    /// Session id → the uuid of the last assistant message of its running turn, from the live stream: what the transcript must
    /// have reached before it is read for the turn's last reply.
    last_assistant: Mutex<HashMap<String, String>>,
    /// (session id, task id) → the output file the session reported when that task ended
    /// (`task_notification`). `task_output` reads only these files.
    task_files: Mutex<HashMap<(String, String), std::path::PathBuf>>,
    processes: Box<dyn Processes + Send + Sync>,
    /// News about a session's project, told with its next turn (`next_turn`); the app and the CLI hand in ops' reader.
    notes: Option<Arc<dyn SessionNotes>>,
    /// The project side of a session start (ops' `ProjectHost`, handed in by the app or the CLI).
    project: Arc<dyn ProjectContext>,
}

/// The `mcpServers` entry that gives a session the cockpit tools (`publish_artifact`, `notify`,
/// `request_decision`, `learn`), bound to this cockpit home. The binary is `cockpit_core::env::cockpit_bin`;
/// when there is none this is an error, which callers log (an `errors` row the attention feed shows)
/// before starting the session without the server.
pub fn cockpit_mcp_servers() -> Result<Value> {
    let bin = cockpit_core::env::cockpit_bin()?;
    Ok(json!({ "cockpit": { "command": bin.to_string_lossy(), "args": ["mcp"], "env": { "COCKPIT_HOME": cockpit_core::paths::home().to_string_lossy() } } }))
}

/// Makes the cockpit server find its session by working directory instead of a fixed id: an
/// OpenCode directory runs one MCP process for every session in it, so a fixed id would credit
/// one session with another's calls. Every id variable the server reads (`SESSION_ENV`) is
/// blanked: the empty `COCKPIT_SESSION_ID` keeps the adapter from adding one, and the others would
/// otherwise come from the OpenCode server's own environment, which holds the ids of whatever
/// Claude Code session started it. `CLAUDE_PROJECT_DIR` is the cwd the server matches
/// (the folder as the session row has it).
fn find_session_by_cwd(servers: &mut Value, dir: &Path) {
    if let Some(env) = servers.pointer_mut("/cockpit/env").and_then(Value::as_object_mut) {
        for key in crate::mcp::server::SESSION_ENV {
            env.insert((*key).into(), json!(""));
        }
        env.insert("CLAUDE_PROJECT_DIR".into(), json!(dir.to_string_lossy()));
    }
}

/// Whether an OpenCode session other than `except` that is neither ended nor archived works in
/// `dir`. OpenCode runs one MCP process per folder for all of them.
fn opencode_folder_in_use(db: &Db, dir: &Path, except: Option<&str>) -> Result<bool> {
    let count: i64 = db.conn()?.query_row(
        "SELECT COUNT(*) FROM sessions WHERE harness = ?1 AND cwd = ?2 AND state NOT IN (?3, ?4) AND archived_at IS NULL AND id <> ?5",
        rusqlite::params![Harness::Opencode, dir.to_string_lossy(), SessionState::Done, SessionState::Failed, except.unwrap_or_default()],
        |r| r.get(0),
    )?;
    Ok(count > 0)
}

/// Stops the cockpit MCP server OpenCode runs for `dir` once no live OpenCode session other than
/// `except` works there (call it after a session there is archived or its worktree removed). Talks
/// to the OpenCode server directly, so callers without an `AgentService` can use it. `true` when a
/// server was removed.
pub async fn release_opencode_mcp(db: &Db, dir: &Path, except: Option<&str>) -> Result<bool> {
    if opencode_folder_in_use(db, dir, except)? {
        return Ok(false);
    }
    let client = crate::opencode::client::OpenCodeClient::new(crate::opencode::client::OpenCodeConfig::discover())?;
    client.remove_mcp(dir, "cockpit").await
}

/// How often `inspect_follow` looks at the transcript file for changes.
const INSPECT_POLL: Duration = Duration::from_millis(1500);

impl AgentService {
    pub fn new(db: Db, project: Arc<dyn ProjectContext>, claude: Option<Arc<ClaudeAdapter>>, others: Vec<Arc<dyn AgentAdapter>>) -> Self {
        let mut adapters: HashMap<Harness, Arc<dyn AgentAdapter>> = others.into_iter().map(|a| (a.harness(), a)).collect();
        if let Some(c) = &claude {
            adapters.insert(Harness::ClaudeCode, c.clone());
        }
        AgentService { db, adapters, claude, codex: None, pending: Mutex::default(), named: Mutex::default(), last_assistant: Mutex::default(), task_files: Mutex::default(), processes: Box::new(SystemProcesses), notes: None, project }
    }

    /// Gives every session's next turn the news about its project that `notes` reads.
    pub fn with_session_notes(mut self, notes: Arc<dyn SessionNotes>) -> Self {
        self.notes = Some(notes);
        self
    }

    /// Claude Code (`~/.claude/projects` + the sidecar, started on first drive call), the shared
    /// OpenCode server and Codex (an app-server process started on first use).
    pub fn discover(db: Db, project: Arc<dyn ProjectContext>) -> Result<Self> {
        let opencode: Arc<dyn AgentAdapter> = Arc::new(OpenCodeAdapter::discover()?);
        // A session the sidecar reopens is started from its launch record again: what its
        // transcript does not carry over (folders, environment, profile, connectors, mode).
        let (reopen_db, reopen_project) = (db.clone(), project.clone());
        let claude = ClaudeAdapter::discover().with_sessions(db.clone()).with_reopen_params(Arc::new(move |id| crate::launch::reopen_params(&reopen_db, reopen_project.as_ref(), id)));
        let (reopen_db, reopen_project) = (db.clone(), project.clone());
        let codex = Arc::new(CodexAdapter::discover().with_reopen_opts(Arc::new(move |id| crate::launch::reopen_opts(&reopen_db, reopen_project.as_ref(), id))));
        Ok(Self::new(db, project, Some(Arc::new(claude)), vec![opencode]).with_codex(codex))
    }

    /// Adds the Codex adapter (it is also kept typed, for `codex_models` and next-turn settings).
    pub fn with_codex(mut self, codex: Arc<CodexAdapter>) -> Self {
        self.adapters.insert(Harness::Codex, codex.clone());
        self.codex = Some(codex);
        self
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn project_handle(&self) -> Arc<dyn ProjectContext> {
        self.project.clone()
    }

    /// What the harness can honour of a session's options.
    pub fn capabilities(&self, harness: Harness) -> Result<Capabilities> {
        Ok(self.adapter(harness)?.capabilities())
    }

    /// Replaces the process table `owner` reads (tests).
    pub fn with_processes(mut self, processes: Box<dyn Processes + Send + Sync>) -> Self {
        self.processes = processes;
        self
    }

    fn adapter(&self, harness: Harness) -> Result<&Arc<dyn AgentAdapter>> {
        self.adapters.get(&harness).with_context(|| format!("no adapter for {harness}"))
    }

    /// The harness a session belongs to: its row if there is one, else by id shape (OpenCode ids are
    /// `ses_...`). Codex thread ids are UUIDs like Claude Code's, so a Codex session always has a row
    /// (the launcher and the session sync write one).
    pub fn harness_of(&self, id: &str) -> Result<Harness> {
        if let Some(session) = SessionService::new(&self.db).get(id)? {
            return Ok(session.harness);
        }
        Ok(if id.starts_with("ses_") { Harness::Opencode } else { Harness::ClaudeCode })
    }

    /// Sessions of one harness, or of all of them, most recently updated first.
    /// With `harness = None` an unreachable harness (OpenCode server not running) is left out.
    pub async fn list_sessions(&self, harness: Option<Harness>, dir: Option<&Path>) -> Result<Vec<SessionSummary>> {
        let mut all = Vec::new();
        match harness {
            Some(h) => all = self.adapter(h)?.list_sessions(dir).await?,
            None => {
                for adapter in self.adapters.values() {
                    if let Ok(sessions) = adapter.list_sessions(dir).await {
                        all.extend(sessions);
                    }
                }
            }
        }
        all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        Ok(all)
    }

    pub async fn messages(&self, id: &str) -> Result<Vec<Message>> {
        match self.harness_of(id)? {
            Harness::ClaudeCode => self.claude_messages(id).await,
            harness => self.adapter(harness)?.messages(&id.to_owned()).await,
        }
    }

    /// New messages of a Claude Code session as its transcript grows, including sessions running in a terminal.
    pub fn follow(&self, id: &str, from: FollowFrom) -> Result<BoxStream<'static, Message>> {
        anyhow::ensure!(self.harness_of(id)? == Harness::ClaudeCode, "follow reads Claude Code transcripts; use subscribe() for OpenCode");
        self.claude_follow(id, from)
    }

    /// Bytes in a Claude Code session's transcript file (0: none yet, or another harness).
    pub fn transcript_len(&self, id: &str) -> u64 {
        match (&self.claude, self.harness_of(id)) {
            (Some(claude), Ok(Harness::ClaudeCode)) => claude.transcript_len(id),
            _ => 0,
        }
    }

    /// The latest messages of a session, read from the last `max_bytes` of a Claude Code transcript
    /// (the whole history for other harnesses). For previews: never reads a long transcript whole.
    pub async fn tail_messages(&self, id: &str, max_bytes: u64) -> Result<Vec<Message>> {
        match (&self.claude, self.harness_of(id)?) {
            (Some(_), Harness::ClaudeCode) if self.transcript_pending(id) => Ok(Vec::new()),
            (Some(claude), Harness::ClaudeCode) => claude.tail_messages(id, max_bytes),
            _ => self.messages(id).await,
        }
    }

    /// A Claude Code session this app has (a row, or open in the sidecar) whose transcript file is
    /// not written yet. Claude Code writes it with the session's first record, seconds after the
    /// start returns (or never, for a session opened without a message): until then it has an
    /// empty conversation, not a missing one. An id the app does not know still fails to read.
    pub(crate) fn transcript_pending(&self, id: &str) -> bool {
        let Some(claude) = &self.claude else { return false };
        matches!(crate::claude::transcript::locate_transcript(&self.db, claude.projects_root(), id), Ok(None))
            && (claude.is_live(id) || SessionService::new(&self.db).get(id).ok().flatten().is_some())
    }

    /// What the user first asked a Claude Code session, for naming one that has no title. `None` for other harnesses.
    pub fn first_prompt(&self, id: &str) -> Result<Option<String>> {
        match (&self.claude, self.harness_of(id)?) {
            (Some(claude), Harness::ClaudeCode) => claude.first_prompt(id),
            _ => Ok(None),
        }
    }

    /// Live events from every adapter. Must be called inside a tokio runtime.
    pub fn subscribe(&self) -> BoxStream<'static, AgentEvent> {
        futures::stream::select_all(self.adapters.values().map(|a| a.subscribe())).boxed()
    }

    /// Reads the harness's own names for sessions (Claude Code's generated or `/rename`d title, the
    /// first prompt, the last reply) into the session rows, for sessions that changed since they were
    /// last read, and returns the name of every session that has one. The user's own title
    /// (`sessions.title`) is not touched and wins wherever names are shown.
    pub fn refresh_names(&self) -> Result<HashMap<String, String>> {
        let sessions = SessionService::new(&self.db);
        if let Some(claude) = &self.claude {
            let rows: Vec<(String, String)> = {
                let conn = self.db.conn()?;
                let mut stmt = conn.prepare("SELECT id, updated_at FROM sessions WHERE harness = ?1")?;
                let rows = stmt.query_map([Harness::ClaudeCode], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
                rows
            };
            for (id, updated_at) in rows {
                if self.named.lock().unwrap().get(&id) == Some(&updated_at) {
                    continue;
                }
                // A transcript that cannot be read leaves the names as they are; it is tried again when the session changes.
                if let Ok(names) = claude.names(&id) {
                    sessions.set_derived(&id, &Derived { first_prompt: names.first_prompt, harness_title: names.title, summary: names.last_reply })?;
                }
                self.named.lock().unwrap().insert(id, updated_at);
            }
        }
        sessions.derived_names()
    }

    /// Who has the session open right now. Sending to a session nobody has open resumes it in place.
    pub fn owner(&self, id: &str) -> Result<SessionOwner> {
        if self.claude.as_ref().is_some_and(|c| c.is_live(id)) {
            return Ok(SessionOwner::of(OwnerKind::App));
        }
        let Some(session) = SessionService::new(&self.db).get(id)? else { return Ok(SessionOwner::of(OwnerKind::None)) };
        // A session that ended (its `SessionEnd` hook ran) belongs to nobody, whatever else runs in its folder.
        if session.harness != Harness::ClaudeCode || matches!(session.state, SessionState::Done | SessionState::Failed) {
            return Ok(SessionOwner::of(OwnerKind::None));
        }
        let terminal = session.origin == SessionOrigin::Terminal;
        let newer: usize = match (&session.cwd, terminal) {
            (Some(cwd), true) => self.db.conn()?.query_row(
                "SELECT COUNT(*) FROM sessions WHERE cwd = ?1 AND origin = ?2 AND state NOT IN (?3, ?4) AND id <> ?5 AND (updated_at > ?6 OR (updated_at = ?6 AND id > ?5))",
                rusqlite::params![cwd, SessionOrigin::Terminal, SessionState::Done, SessionState::Failed, id, session.updated_at],
                |r| r.get::<_, i64>(0),
            )? as usize,
            _ => 0,
        };
        Ok(match owner::terminal_owner(self.processes.as_ref(), id, session.cwd.as_deref(), terminal, newer)? {
            Some(pid) => SessionOwner { owner: OwnerKind::Terminal, pid: Some(pid) },
            None => SessionOwner::of(OwnerKind::None),
        })
    }

    /// Fails with a message the UI can show when a terminal has the session open.
    fn ensure_not_in_terminal(&self, id: &str) -> Result<()> {
        if let SessionOwner { owner: OwnerKind::Terminal, pid } = self.owner(id)? {
            anyhow::bail!("session {id} is running in your terminal (process {}); continue it there, or end it there first to continue it here", pid.unwrap_or_default());
        }
        Ok(())
    }

    /// Starts the harness's session. Only the launcher calls it (`launch::SessionLauncher`), which
    /// resolves `opts` and writes the session's row and launch record afterwards.
    pub(crate) async fn start(&self, harness: Harness, dir: &Path, prompt: &str, mut opts: StartOpts) -> Result<SessionId> {
        let adapter = self.adapter(harness)?;
        adapter.capabilities().refuse(harness, &opts)?;
        if opts.mcp_servers.is_none() {
            opts.mcp_servers = self.cockpit_servers("a new session");
        }
        if harness == Harness::Opencode {
            if let Some(servers) = opts.mcp_servers.as_mut().filter(|s| s.get("cockpit").is_some()) {
                if opencode_folder_in_use(&self.db, dir, None)? {
                    find_session_by_cwd(servers, dir);
                }
            }
        }
        let id = adapter.start(dir, prompt, opts).await?;
        crate::compose::store::add_prompt(&self.db, &dir.to_string_lossy(), Some(&id), prompt)?;
        Ok(id)
    }

    /// `cockpit_mcp_servers`, with a missing binary logged for `session` instead of passed on.
    fn cockpit_servers(&self, session: &str) -> Option<Value> {
        cockpit_mcp_servers().map_err(|e| self.db.log_error(COCKPIT_MCP_ORIGIN, &format!("{session}: {e:#}"))).ok()
    }

    /// Gives an OpenCode session (in `dir`) `servers` (the cockpit server) again: its folder loses it when the
    /// OpenCode server restarts or the last session there is archived. Without `replace` a connected
    /// one is kept. Best effort: a failure is logged, never in the way of the message.
    async fn attach_opencode_mcp(&self, id: &str, dir: &Path, servers: Option<Value>, replace: bool) {
        let attach = async {
            let Some(mut servers) = servers else { return Ok(()) };
            let (own_off, _) = crate::connectors::policy::of_session(&self.db, id)?;
            if crate::connectors::policy::with_paused(&self.db, &own_off)?.iter().any(|s| s == "cockpit") {
                return Ok(());
            }
            if opencode_folder_in_use(&self.db, dir, Some(id))? {
                find_session_by_cwd(&mut servers, dir);
            }
            self.adapter(Harness::Opencode)?.attach_mcp(&id.to_owned(), dir, &servers, replace).await
        };
        if let Err(e) = attach.await {
            self.db.log_error("agents.opencode_mcp", &format!("{id}: {e:#}"));
        }
    }

    /// The folder of an OpenCode session, for `attach_opencode_mcp`; `None` for other harnesses.
    fn opencode_cwd(&self, id: &str) -> Result<Option<std::path::PathBuf>> {
        Ok(SessionService::new(&self.db).get(id)?.filter(|s| s.harness == Harness::Opencode).and_then(|s| s.cwd).map(Into::into))
    }

    fn claude_for(&self, id: &str, what: &str) -> Result<&Arc<ClaudeAdapter>> {
        let harness = self.harness_of(id)?;
        anyhow::ensure!(harness == Harness::ClaudeCode, "{what} is not supported for {} sessions", harness.label());
        self.claude.as_ref().context("no Claude Code adapter")
    }

    /// The Codex adapter when `id` is a Codex session.
    fn codex_for(&self, id: &str) -> Result<Option<&Arc<CodexAdapter>>> {
        if self.harness_of(id)? != Harness::Codex {
            return Ok(None);
        }
        self.codex.as_ref().context("no Codex adapter").map(Some)
    }

    /// The models Codex offers this account (`model/list` of the running app-server, started if needed).
    pub async fn codex_models(&self) -> Result<Vec<ModelInfo>> {
        self.codex.as_ref().context("no Codex adapter")?.models().await
    }

    /// The models Claude Code offers this account. The list only exists inside a Claude Code
    /// process: it comes from a live session, else from the sidecar's cache of the last answer, else
    /// from a short-lived process opened to ask (no model call). `ModelInfo::source` says which.
    pub async fn models(&self) -> Result<Vec<ModelInfo>> {
        let answer = self.claude.as_ref().context("no Claude Code adapter")?.models().await?;
        let source = answer.get("source").and_then(Value::as_str).and_then(|s| s.parse::<ModelsSource>().ok()).context("sidecar models answer names no source")?;
        let models = answer.get("models").and_then(Value::as_array).context("sidecar models answer has no models")?;
        let models: Vec<ModelInfo> = models
            .iter()
            .filter_map(|m| {
                let text = |k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned);
                Some(ModelInfo {
                    value: text("value")?,
                    display_name: text("displayName").unwrap_or_default(),
                    description: text("description").unwrap_or_default(),
                    resolved_model: text("resolvedModel"),
                    supports_effort: m.get("supportsEffort").and_then(Value::as_bool).unwrap_or(false),
                    effort_levels: m.get("supportedEffortLevels").and_then(Value::as_array).map(|l| l.iter().filter_map(|e| e.as_str()?.parse().ok()).collect()).unwrap_or_default(),
                    source,
                })
            })
            .collect();
        // What each name resolves to, so facts measured under a model id are found by the alias a profile pins.
        let aliases: Vec<(String, String)> = models.iter().filter_map(|m| Some((m.value.clone(), m.resolved_model.clone()?))).collect();
        ModelFactsService::new(&self.db).record_aliases(Harness::ClaudeCode, &aliases)?;
        Ok(models)
    }

    /// Changes a session's model: from its next response on when it is open here (also in the middle
    /// Caps how many Claude Code sessions keep a process at once (0 = no cap); see `ClaudeAdapter::set_max_live`.
    pub async fn set_max_live(&self, max_live: u32) -> Result<()> {
        match &self.claude {
            Some(claude) => claude.set_max_live(max_live).await,
            None => Ok(()),
        }
    }

    /// Sessions that have a Claude Code process right now. `None`: the sidecar is not running.
    pub async fn live_count(&self) -> Option<u32> {
        self.claude.as_ref()?.live_count().await
    }

    /// How many sessions this app's processes host are at work (working, or running background tasks): what
    /// quitting the app now would cut short. Hosted are the Claude sidecar's live sessions and the threads the
    /// Codex app-server has loaded; OpenCode sessions run in the OpenCode server, which outlives the app. A session
    /// waiting on the user is not counted: closing it releases its question without withdrawing it (sidecar
    /// `closeSession`), and the answer resumes it later (`answer_inbox_with_note`, late answer).
    pub fn busy_hosted_count(&self) -> Result<u32> {
        let mut hosted = self.claude.as_ref().map(|c| c.live_sessions()).unwrap_or_default();
        hosted.extend(self.codex.as_ref().map(|c| c.loaded_threads()).unwrap_or_default());
        busy_among(&self.db, &hosted)
    }

    /// The Claude Code sessions the sidecar hosts now (what `mcp_live` can reach).
    pub fn live_claude_sessions(&self) -> Vec<SessionId> {
        self.claude.as_ref().map(|c| c.live_sessions()).unwrap_or_default()
    }

    /// of a turn), and in any case stored on its row, which is what a reopen starts it with.
    pub async fn set_model(&self, id: &str, model: &str) -> Result<SettingChange> {
        let model = model.trim();
        anyhow::ensure!(!model.is_empty(), "the model must not be empty");
        if let Some(codex) = self.codex_for(id)? {
            codex.set_next_turn(id, Some(model), None);
            SessionService::new(&self.db).set_field(id, "model", Some(model))?;
            return Ok(SettingChange { applied: Applied::NextResume, value: model.to_owned() });
        }
        let live = self.claude_for(id, "changing the model")?.set_model_live(id, model).await?;
        SessionService::new(&self.db).set_field(id, "model", Some(model))?;
        settings::clear_context_window(&self.db, id)?;
        Ok(SettingChange { applied: if live { Applied::Live } else { Applied::NextResume }, value: model.to_owned() })
    }

    /// Changes a session's permission mode: now when it is open here, and stored for its next reopen.
    /// `value` is the mode in effect, which Claude Code may set differently from the one asked for.
    pub async fn set_permission_mode(&self, id: &str, mode: PermissionMode) -> Result<SettingChange> {
        let live = self.claude_for(id, "changing the permission mode")?.set_permission_mode_live(id, mode).await?;
        anyhow::ensure!(SessionService::new(&self.db).get(id)?.is_some(), "no session {id}");
        let effective = live.unwrap_or(mode);
        settings::set_permission_mode(&self.db, id, effective)?;
        Ok(SettingChange { applied: if live.is_some() { Applied::Live } else { Applied::NextResume }, value: effective.to_string() })
    }

    /// Changes a session's effort level: now when it is open here, and stored for its next reopen.
    pub async fn set_effort(&self, id: &str, effort: Effort) -> Result<SettingChange> {
        if let Some(codex) = self.codex_for(id)? {
            codex.set_next_turn(id, None, Some(effort));
            settings::set_effort(&self.db, id, effort)?;
            return Ok(SettingChange { applied: Applied::NextResume, value: effort.to_string() });
        }
        let live = self.claude_for(id, "changing the effort")?.set_effort_live(id, &effort.to_string()).await?;
        anyhow::ensure!(SessionService::new(&self.db).get(id)?.is_some(), "no session {id}");
        settings::set_effort(&self.db, id, effort)?;
        Ok(SettingChange { applied: if live { Applied::Live } else { Applied::NextResume }, value: effort.to_string() })
    }

    /// What the session loaded, what fills its context window, what it spent and which tools it
    /// ran. Reads the transcript and the database, and asks the running Claude Code process when
    /// the session is open here; fields only that process knows are listed as unavailable otherwise.
    pub async fn inspect(&self, id: &str) -> Result<SessionInspection> {
        self.inspect_reading(id, Arc::default()).await
    }

    /// `inspect`, reading the transcript through `reader`, which keeps what it read for the next call.
    async fn inspect_reading(&self, id: &str, reader: Arc<std::sync::Mutex<transcript::Reader>>) -> Result<SessionInspection> {
        let claude = self.claude_for(id, "the session inspector")?.clone();
        let live = match claude.inspect_live(id).await {
            Ok(Some(answer)) => LiveData::Live(answer),
            Ok(None) => LiveData::NotLive { reason: "the session is not open in Agent Cockpit right now (it runs in a terminal, or has not been resumed here), so the running Claude Code process cannot be asked".into() },
            Err(e) => LiveData::NotLive { reason: format!("the Claude sidecar did not answer: {e:#}") },
        };
        let (db, id) = (self.db.clone(), id.to_owned());
        tokio::task::spawn_blocking(move || InspectService::new(&db, claude.projects_root()).inspect_with(&id, live, &mut reader.lock().unwrap())).await?
    }

    /// The inspection now, again whenever the transcript file changed or a turn ended, and in
    /// between the usage / init / compaction events of a session the app is driving. Ends when the
    /// stream is dropped. Terminal sessions move too: their transcript is what is watched.
    pub fn inspect_follow(self: &Arc<Self>, id: &str) -> Result<BoxStream<'static, InspectUpdate>> {
        let claude = self.claude_for(id, "the session inspector")?.clone();
        let (service, id) = (Arc::downgrade(self), id.to_owned());
        let mut events = AgentAdapter::subscribe(claude.as_ref());
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move {
            let signature = |claude: &ClaudeAdapter, id: &str| claude.transcript_path(id).ok().and_then(|p| std::fs::metadata(p).ok()).map(|m| (m.len(), m.modified().ok()));
            let mut tick = tokio::time::interval(INSPECT_POLL);
            let (mut seen, mut dirty) = (None, true);
            // Kept across snapshots: a changed transcript is read from where the last snapshot stopped.
            let reader = Arc::default();
            loop {
                tokio::select! {
                    event = events.next() => {
                        let Some(event) = event else { return };
                        if event.session_id() != id {
                            continue;
                        }
                        match event {
                            AgentEvent::Usage(_) | AgentEvent::Init(_) | AgentEvent::Compacted { .. } => {
                                if tx.send(InspectUpdate::Event { event }).await.is_err() {
                                    return;
                                }
                            }
                            // A turn ended or the session opened/closed: the SDK sections changed.
                            AgentEvent::Finished { .. } | AgentEvent::StateChanged { .. } => dirty = true,
                            _ => {}
                        }
                    }
                    _ = tick.tick() => {
                        let now = signature(&claude, &id);
                        if !dirty && now == seen {
                            continue;
                        }
                        (seen, dirty) = (now, false);
                        let Some(service) = service.upgrade() else { return };
                        // A session that cannot be inspected yet (no row, no transcript) is tried again on the next change.
                        if let Ok(inspection) = service.inspect_reading(&id, Arc::clone(&reader)).await {
                            if tx.send(InspectUpdate::Snapshot { inspection: Box::new(inspection) }).await.is_err() {
                                return;
                            }
                        }
                    }
                    _ = tx.closed() => return,
                }
            }
        });
        Ok(tokio_stream::wrappers::ReceiverStream::new(rx).boxed())
    }

    /// Sends a message to the session, whoever started it and however long ago: a session this
    /// process is not hosting is resumed under its own id first. There is one session and one row;
    /// nothing here forks. Refused only while a terminal has the session open. Only a message `from` the user is
    /// stamped as the user writing to the chat.
    pub async fn send(&self, id: &str, text: &str, from: MessageSender) -> Result<()> {
        self.ensure_not_in_terminal(id)?;
        if let Some(dir) = self.opencode_cwd(id)? {
            self.attach_opencode_mcp(id, &dir, self.cockpit_servers(id), false).await;
        }
        self.send_turn(id, text, &[], false).await?;
        match from {
            MessageSender::User => SessionService::new(&self.db).user_sent(id),
            MessageSender::Agent => Ok(()),
        }
    }

    pub async fn resume(&self, id: &str) -> Result<()> {
        self.ensure_not_in_terminal(id)?;
        if let Some(dir) = self.opencode_cwd(id)? {
            self.attach_opencode_mcp(id, &dir, self.cockpit_servers(id), false).await;
        }
        self.adapter(self.harness_of(id)?)?.resume(&id.to_owned()).await
    }

    /// The harness's copy of the session; `launch::SessionLauncher::fork` gives it its row and record.
    pub(crate) async fn fork(&self, id: &str) -> Result<SessionId> {
        let fork = self.adapter(self.harness_of(id)?)?.fork(&id.to_owned()).await?;
        // The fork works in the same folder as its source, so the folder's server now serves two
        // sessions and has to find its caller by folder.
        if let Some(dir) = self.opencode_cwd(id)? {
            self.attach_opencode_mcp(&fork, &dir, self.cockpit_servers(&fork), true).await;
        }
        Ok(fork)
    }

    /// Stops the session's turn, and the turns of the children it started (`interrupt_tree`).
    pub async fn interrupt(&self, id: &str) -> Result<()> {
        self.interrupt_tree(id).await.map(drop)
    }

    /// Answers a pending permission/question directly (the inbox path is `answer_inbox`).
    pub async fn reply(&self, harness: Harness, request_id: &str, reply: Reply) -> Result<()> {
        self.adapter(harness)?.reply(&request_id.to_owned(), reply).await
    }

    /// Answers an inbox item and, when it stands for a pending adapter request, forwards the reply now.
    pub async fn answer_inbox(&self, item_id: &str, answer: &Value) -> Result<()> {
        self.answer_inbox_with_note(item_id, answer, None).await.map(|_| ())
    }

    /// `answer_inbox`, plus an optional note to the agent, and the session as it is afterwards (so
    /// the caller can show it continuing). The note rides on the reply where the reply has room for
    /// text (a denial's message); otherwise it is sent to the session as the next message, which
    /// the agent reads as soon as the allowed tool call has run. A question or permission whose
    /// asking process is gone (the app quit, the process died) is answered late: the answer goes to
    /// the session as a next-turn note, and the session is resumed with it.
    pub async fn answer_inbox_with_note(&self, item_id: &str, answer: &Value, note: Option<&str>) -> Result<Option<Session>> {
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        let inbox = InboxService::new(&self.db);
        let item = inbox.get(item_id)?.with_context(|| format!("no inbox item {item_id}"))?;
        let waiting = self.pending.lock().unwrap().contains_key(item_id);
        let mut answer = answer.clone();
        let mut follow_up = None;
        if waiting {
            // Reject a malformed answer before it closes the item.
            match (Reply::from_answer(&answer)?, note) {
                (Reply::Deny { message, .. }, Some(note)) => {
                    answer["message"] = json!(match message.filter(|m| !m.trim().is_empty()) {
                        Some(message) => format!("{message}\n\n{note}"),
                        None => note.to_owned(),
                    });
                }
                (Reply::Allow { .. } | Reply::Answers { .. }, Some(note)) => follow_up = Some(note.to_owned()),
                _ => {}
            }
        } else if item.payload["source"] == ADAPTER_SOURCE {
            Reply::from_answer(&answer)?;
        } else if let Some(note) = note {
            // A decision an MCP tool is waiting on: the note travels inside the answer the agent reads.
            if let Some(fields) = answer.as_object_mut() {
                fields.insert("note".into(), json!(note));
            }
        }
        inbox.answer(item_id, &answer)?;
        self.deliver(item_id).await?;
        let sessions = SessionService::new(&self.db);
        let Some(session_id) = item.session_id else { return Ok(None) };
        if let (true, Some(note)) = (waiting, &follow_up) {
            self.send_turn(&session_id, note, &[], false).await?;
            sessions.user_sent(&session_id)?;
        }
        if !waiting && item.payload["source"] == ADAPTER_SOURCE {
            NextTurnService::new(&self.db).add(&session_id, NoteKind::LateAnswer, &late_answer(&item.title, &answer, note))?;
            // Documented fail-open: the answer is kept as a note and goes with the session's next message.
            if let Err(e) = self.resume_turn(&session_id).await {
                self.db.log_error("agents.late_answer", &format!("{session_id}: {e:#}"));
            }
        }
        let Some(mut session) = sessions.get(&session_id)? else { return Ok(None) };
        // The agent got its answer and is running again; its own state event says so a moment later.
        if waiting && session.state == SessionState::Waiting {
            sessions.seen(&SessionSeen { id: &session_id, harness: session.harness, origin: session.origin, state: SessionState::Working, cwd: None, transcript_path: None })?;
            session.state = SessionState::Working;
        }
        Ok(Some(session))
    }

    /// Applies one adapter event to the database. Public so the app can drive it from its own event loop.
    pub fn apply(&self, event: &AgentEvent) -> Result<()> {
        self.apply_event(event).map(drop)
    }

    /// `apply`, returning the stop the event recorded, if any.
    fn apply_event(&self, event: &AgentEvent) -> Result<Option<StopRecord>> {
        let lifecycle = SessionLifecycle::new(&self.db);
        match event {
            AgentEvent::Finished { session_id, ok: false, failure, error, decode_errors, .. } => {
                self.log_decode_errors(session_id, decode_errors);
                return self.record_turn_failure(session_id, failure.as_ref(), error.as_deref());
            }
            AgentEvent::Closed { session_id, reason, state, error, queue, tasks, decode_errors, .. } => {
                self.log_decode_errors(session_id, decode_errors);
                // What could not be read is not what the session held: the queue and tasks saved from its events stay.
                let held = (reason.reports_held() && decode_errors.is_empty()).then_some((queue.as_slice(), tasks.as_slice()));
                return self.record_close(session_id, *reason, *state, error.as_deref(), held);
            }
            AgentEvent::Finished { session_id, ok: true, .. } if SessionService::new(&self.db).get(session_id)?.is_some() => lifecycle.turn_succeeded(session_id)?,
            _ => {}
        }
        self.apply_rest(event).map(|_| None)
    }

    /// A payload the adapter could not decode is logged, not dropped.
    fn log_decode_errors(&self, session_id: &str, errors: &[String]) {
        for e in errors {
            self.db.log_error("agents.event.decode", &format!("session {session_id}: {e}"));
        }
    }

    fn apply_rest(&self, event: &AgentEvent) -> Result<()> {
        match event {
            AgentEvent::StateChanged { session_id, harness, state } => {
                // `seen` never overwrites the origin of a session that already has a row.
                SessionService::new(&self.db).seen(&SessionSeen { id: session_id, harness: *harness, origin: SessionOrigin::App, state: *state, cwd: None, transcript_path: None })
            }
            AgentEvent::PermissionRequested(p) => self.permission_item(p),
            AgentEvent::QuestionAsked(q) => self.question_item(q),
            // What still runs in the session, and what the user queued: both outlive the process.
            AgentEvent::Live { session_id, event: crate::live::LiveEvent::TasksRunning { tasks } } => SessionLifecycle::new(&self.db).set_tasks(session_id, tasks),
            AgentEvent::Live { session_id, event: crate::live::LiveEvent::QueueChanged { items, .. } } => self.mirror_queue(session_id, items),
            // The call the turn waits on, for the session's line and the attention feed (`timing::HeldCallSource`).
            AgentEvent::Live { session_id, event: crate::live::LiveEvent::ToolRunning { call } } => TurnTimingService::new(&self.db).set_running(session_id, call.as_ref()),
            AgentEvent::RequestCancelled { request_id, .. } => {
                let item = self.pending.lock().unwrap().iter().find(|(_, p)| &p.request_id == request_id).map(|(id, _)| id.clone());
                if let Some(item_id) = item {
                    self.pending.lock().unwrap().remove(&item_id);
                    let _ = InboxService::new(&self.db).dismiss(&item_id); // already answered: fine
                }
                Ok(())
            }
            // What the agent ended the turn with, for "what happened while I was away".
            AgentEvent::Finished { session_id, harness, result: Some(result), .. } if !result.trim().is_empty() => {
                // A Claude turn's last reply is read from its transcript, by the one rule `refresh_names` uses (the SDK stream has no
                // typed Stop-hook block, and its `result` is the reply to the hook, not the answer). Only once the transcript holds the
                // turn's last assistant message (by uuid): before that it still ends with the previous turn. Otherwise the turn's own
                // result is the summary, as for the other harnesses.
                let reached = self.last_assistant.lock().unwrap().remove(session_id);
                let from_transcript = match (&self.claude, harness) {
                    (Some(claude), Harness::ClaudeCode) => match claude.names(session_id) {
                        Ok(names) if names.last_assistant.is_some() && names.last_assistant == reached => names.last_reply,
                        Ok(_) => None,
                        // Fail-open: the turn's result still becomes the summary.
                        Err(e) => {
                            self.db.log_error("agents.summary", &format!("{session_id}: {e:#}"));
                            None
                        }
                    },
                    _ => None,
                };
                let line = from_transcript.unwrap_or_else(|| crate::claude::transcript::truncate(&result.split_whitespace().collect::<Vec<_>>().join(" "), 280));
                SessionService::new(&self.db).set_derived(session_id, &Derived { summary: Some(line), ..Default::default() })
            }
            // The session's cost and context window as of this turn, for when it is no longer live.
            // Each model's share of the turn, for what models cost and how fast they write (`routing::facts`).
            AgentEvent::Usage(usage) if usage.kind == Some(UsageKind::Turn) => {
                settings::set_reported(&self.db, &usage.session_id, usage.cost_usd, usage.context_window)?;
                // A payload the adapter could not decode is logged, not dropped (`UsageEvent::decode_errors`).
                for e in &usage.decode_errors {
                    self.db.log_error("agents.usage.decode", &format!("session {}: {e}", usage.session_id));
                }
                // Both are recorded even if one fails: a failure in one does not lose the other.
                let models = self.record_model_turns(usage);
                let timing = self.record_turn_timing(usage);
                models.and(timing)
            }
            // The plan's usage windows, app-wide (`routing::windows`).
            AgentEvent::Live { event: crate::live::LiveEvent::RateLimit { status, rate_limit_type, resets_at, utilization, is_using_overage, .. }, .. } => {
                let report = RateLimitReport { status, rate_limit_type: rate_limit_type.as_deref(), resets_at: *resets_at, utilization: *utilization, is_using_overage: *is_using_overage };
                UsageWindowService::new(&self.db).record_event(&report)
            }
            // The mode changed inside Claude Code (a plan was approved, a rule switched it): a reopen starts in it.
            AgentEvent::Live { session_id, event: crate::live::LiveEvent::Status { permission_mode: Some(mode), .. } } => settings::set_permission_mode(&self.db, session_id, *mode),
            // Where an ended shell or Monitor left its output, for `task_output`.
            AgentEvent::Live { session_id, event: crate::live::LiveEvent::TaskNotification { task_id, output_file, .. } } if !output_file.is_empty() => {
                self.task_files.lock().unwrap().insert((session_id.clone(), task_id.clone()), output_file.into());
                Ok(())
            }
            // Connector calls are counted as their messages arrive (`connectors::usage`).
            AgentEvent::Message { session_id, message } => {
                if let (Role::Assistant, Some(uuid)) = (message.role, &message.id) {
                    self.last_assistant.lock().unwrap().insert(session_id.clone(), uuid.clone());
                }
                crate::connectors::usage::record_message(&self.db, message)
            }
            // A connector that failed to connect is news once per connector (`ConnectorHealthSource`), not per session.
            AgentEvent::Init(_) | AgentEvent::Finished { .. } | AgentEvent::Closed { .. } | AgentEvent::Usage(_) | AgentEvent::Compacted { .. } | AgentEvent::Live { .. } => Ok(()),
        }
    }

    fn record_model_turns(&self, usage: &crate::types::UsageEvent) -> Result<()> {
        if usage.models.is_empty() {
            return Ok(());
        }
        let session = SessionService::new(&self.db).get(&usage.session_id)?.with_context(|| format!("a turn of session {} that has no row", usage.session_id))?;
        let facts = ModelFactsService::new(&self.db);
        usage.models.iter().try_for_each(|turn| facts.record(&usage.session_id, session.harness, turn))
    }

    /// Where the turn's time went (`timing`); a harness that reports no duration has nothing to split.
    fn record_turn_timing(&self, usage: &crate::types::UsageEvent) -> Result<()> {
        let Some(duration_ms) = usage.duration_ms else { return Ok(()) };
        let session = SessionService::new(&self.db).get(&usage.session_id)?.with_context(|| format!("a turn of session {} that has no row", usage.session_id))?;
        let turn = TurnTiming { duration_ms, api_ms: usage.duration_api_ms, model_calls: usage.num_turns, interrupted: usage.interrupted, tools: usage.tools.clone() };
        TurnTimingService::new(&self.db).record(&usage.session_id, session.harness, &turn)
    }

    fn permission_item(&self, p: &PermissionRequest) -> Result<()> {
        let summary = crate::claude::transcript::summarize_input(&p.tool_name, &p.input);
        let id = InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Permission,
            session_id: Some(p.session_id.clone()),
            work_item_id: None,
            title: p.title.clone().unwrap_or_else(|| if p.kind == PermissionKind::Plan { "Review the plan".to_owned() } else { format!("Allow {}?", p.tool_name) }),
            body: p.description.clone().filter(|d| !d.is_empty()).unwrap_or(summary),
            // Everything the request carries, for the card: `request_kind: "plan"` with `plan` is a
            // plan to approve; `suggestions` are the rules an "always allow" would save.
            payload: json!({
                "source": ADAPTER_SOURCE, "harness": p.harness, "request_id": p.request_id, "tool_name": p.tool_name,
                "input": p.input, "can_always_allow": p.can_always_allow, "answerable": true,
                "request_kind": p.kind, "plan": p.plan, "plan_file_path": p.plan_file_path, "tool_use_id": p.tool_use_id,
                "display_name": p.display_name, "decision_reason": p.decision_reason, "blocked_path": p.blocked_path,
                "suggestions": p.suggestions, "agent_id": p.agent_id, "mcp_server": p.mcp_server, "default_to_no": p.default_to_no,
            }),
        })?;
        self.pending.lock().unwrap().insert(id, PendingRequest { harness: p.harness, request_id: p.request_id.clone(), session_id: p.session_id.clone() });
        Ok(())
    }

    fn question_item(&self, q: &QuestionRequest) -> Result<()> {
        let first = q.questions.first().map(|x| x.question.clone());
        let id = InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Question,
            session_id: Some(q.session_id.clone()),
            work_item_id: None,
            title: q.title.clone().or(first).unwrap_or_else(|| "The agent has a question".into()),
            body: q.questions.iter().map(|x| x.question.as_str()).collect::<Vec<_>>().join("\n"),
            // The schema superset (spec Risks): normalized `questions` plus the harness's `raw` shape.
            payload: json!({ "source": ADAPTER_SOURCE, "harness": q.harness, "request_id": q.request_id, "questions": q.questions, "raw": q.raw, "answerable": true }),
        })?;
        self.pending.lock().unwrap().insert(id, PendingRequest { harness: q.harness, request_id: q.request_id.clone(), session_id: q.session_id.clone() });
        Ok(())
    }

    /// If the inbox item behind a pending request was closed, sends the matching reply to its adapter.
    async fn deliver(&self, item_id: &str) -> Result<()> {
        let Some(request) = self.pending.lock().unwrap().get(item_id).cloned() else { return Ok(()) };
        let reply = match InboxService::new(&self.db).get(item_id)? {
            Some(item) if item.state == InboxState::Open => return Ok(()),
            Some(item) if item.state == InboxState::Answered => match Reply::from_answer(item.answer.as_ref().unwrap_or(&Value::Null)) {
                Ok(reply) => reply,
                // An answer written by another process in a shape we cannot use must not leave the agent hanging.
                Err(e) => {
                    self.db.log_error("agents.inbox_answer", &format!("{e:#}"));
                    Reply::Deny { message: Some(format!("The answer from Agent Cockpit could not be read: {e}")), interrupt: false }
                }
            },
            _ => Reply::Cancel, // dismissed or deleted
        };
        self.pending.lock().unwrap().remove(item_id);
        self.adapter(request.harness)?.reply(&request.request_id, reply).await
    }

    /// Runs until the service is dropped: adapter events → session rows and inbox items, and inbox
    /// items answered anywhere (app, CLI, notification action) → replies to the waiting agent.
    pub fn spawn_bridge(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let mut events = self.subscribe();
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(ANSWER_POLL);
            loop {
                tokio::select! {
                    event = events.next() => {
                        let (Some(event), Some(service)) = (event, weak.upgrade()) else { return };
                        match service.apply_event(&event) {
                            Ok(stop) => {
                                if let Err(e) = service.follow_up(&event, stop.as_ref()).await {
                                    service.db.log_error("agents.bridge.follow_up", &format!("{e:#}"));
                                }
                            }
                            Err(e) => service.db.log_error("agents.bridge.apply", &format!("{e:#}")),
                        }
                    }
                    _ = tick.tick() => {
                        let Some(service) = weak.upgrade() else { return };
                        let waiting: Vec<String> = service.pending.lock().unwrap().keys().cloned().collect();
                        for item_id in waiting {
                            if let Err(e) = service.deliver(&item_id).await {
                                service.db.log_error("agents.bridge.reply", &format!("{e:#}"));
                            }
                        }
                    }
                }
            }
        })
    }

    /// Stops the sidecar. The sessions it hosts that were at work go through the stop transition
    /// first (`app_stopped`), here rather than from the sidecar's `closed` events, which the app may
    /// not read before it exits.
    pub async fn shutdown(&self) {
        if let Some(claude) = &self.claude {
            for id in claude.live_sessions() {
                if let Err(e) = self.record_close(&id, crate::lifecycle::CloseReason::Shutdown, None, None, None).map(drop) {
                    self.db.log_error("agents.shutdown", &format!("{id}: {e:#}"));
                }
            }
            claude.shutdown().await;
        }
    }
}

/// How many of the `hosted` sessions are at work. One with no row yet was just started, and is starting its turn.
fn busy_among(db: &Db, hosted: &[String]) -> Result<u32> {
    let sessions = SessionService::new(db);
    let mut busy = 0;
    for id in hosted {
        let at_work = match sessions.get(id)? {
            Some(row) => matches!(row.state, SessionState::Working | SessionState::Background),
            None => true,
        };
        busy += u32::from(at_work);
    }
    Ok(busy)
}

/// What a late answer tells the agent: its question and what the user answered once it was gone.
fn late_answer(title: &str, answer: &Value, note: Option<&str>) -> String {
    let said = match Reply::from_answer(answer) {
        Ok(Reply::Answers { answers }) => format!("answered: {}", answers.iter().map(|(q, a)| format!("{q} → {}", a.as_str().map(str::to_owned).unwrap_or_else(|| a.to_string()))).collect::<Vec<_>>().join("; ")),
        Ok(Reply::Allow { .. }) => "allowed it".to_owned(),
        Ok(Reply::Deny { message, .. }) => format!("denied it{}", message.map(|m| format!(": {m}")).unwrap_or_default()),
        Ok(Reply::Cancel) | Err(_) => "dismissed it".to_owned(),
    };
    let note = note.map(|n| format!(" Their note: {n}")).unwrap_or_default();
    format!("You asked the user \"{title}\" and stopped before the answer came. The user {said}.{note}")
}

#[cfg(test)]
mod tests {
    use crate::launch::{LaunchFolder, LaunchSpec, SessionLauncher};
    use super::*;
    use crate::claude::sidecar::testing::{fake_sidecar, FakePeer};

    pub(super) fn service() -> (Arc<AgentService>, FakePeer, tempfile::TempDir, Db) {
        let (sidecar, peer) = fake_sidecar(|method, _| match method {
            "start" => Ok(json!({ "sessionId": "sess-1" })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let claude = Arc::new(ClaudeAdapter::new(dir.path().join("projects"), sidecar));
        (Arc::new(AgentService::new(db.clone(), Arc::new(crate::launch::testing::FixedProjects::default()), Some(claude), vec![])), peer, dir, db)
    }

    /// A turn's per-model usage and a rate-limit event reach the model facts and the usage windows, app-wide.
    #[tokio::test]
    async fn turns_are_measured_per_model_and_rate_limits_kept_per_window() {
        use crate::routing::types::{ModelRef, ModelTurn, UsageWindowKind};
        let (service, _peer, _dir, db) = service();
        SessionService::new(&db).seen(&SessionSeen { id: "s1", harness: Harness::Opencode, origin: SessionOrigin::App, state: SessionState::Working, cwd: None, transcript_path: None }).unwrap();
        let share = ModelTurn { model: "opencode-go/deepseek-v4.1".into(), output_tokens: 1000, cost_usd: Some(0.001), timed_output_tokens: 1000, generation_ms: Some(50_000), ..Default::default() };
        service.apply(&AgentEvent::Usage(crate::types::UsageEvent { session_id: "s1".into(), kind: Some(UsageKind::Turn), models: vec![share], ..Default::default() })).unwrap();
        let facts = ModelFactsService::new(&db).facts(&ModelRef { harness: Harness::Opencode, model: "opencode-go/deepseek-v4.1".into() }).unwrap();
        assert_eq!(facts.speed(), Some(20.0));
        let limit = crate::live::LiveEvent::RateLimit { status: "rejected".into(), rate_limit_type: Some("seven_day".into()), resets_at: Some(4_102_444_800), utilization: Some(1.0), overage_status: None, is_using_overage: Some(false), raw: Value::Null };
        service.apply(&AgentEvent::Live { session_id: "s1".into(), event: limit }).unwrap();
        let windows = UsageWindowService::new(&db).current(chrono::Utc::now()).unwrap();
        assert_eq!(windows.iter().map(|w| (w.kind, w.used_percent)).collect::<Vec<_>>(), [(UsageWindowKind::SevenDay, Some(100.0))]);
    }

    #[tokio::test]
    async fn opencode_sessions_get_the_cockpit_server_with_their_id_unless_they_share_a_folder() {
        use crate::opencode::adapter::tests::{fixture_server, mcp_puts};
        let (config, seen) = fixture_server(vec![]).await;
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&home.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let service = AgentService::new(db.clone(), Arc::new(crate::launch::testing::FixedProjects::default()), None, vec![Arc::new(OpenCodeAdapter::new(config).unwrap())]);
        let cockpit = || StartOpts { mcp_servers: Some(json!({ "cockpit": { "command": "cockpit", "args": ["mcp"], "env": { "COCKPIT_HOME": "/h" } } })), ..Default::default() };
        let (alone, shared) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());

        let id = service.start(Harness::Opencode, alone.path(), "hi", cockpit()).await.unwrap();
        assert_eq!(mcp_puts(&seen)[0].1["config"]["environment"], json!({ "COCKPIT_HOME": "/h", "COCKPIT_SESSION_ID": id }), "alone in its folder: the server is told the session");

        let other_cwd = shared.path().to_string_lossy();
        SessionService::new(&db).seen(&SessionSeen { id: "ses_other", harness: Harness::Opencode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: Some(&other_cwd), transcript_path: None }).unwrap();
        service.start(Harness::Opencode, shared.path(), "hi", cockpit()).await.unwrap();
        assert_eq!(
            mcp_puts(&seen)[1].1["config"]["environment"],
            json!({ "COCKPIT_HOME": "/h", "COCKPIT_SESSION_ID": "", "CLAUDE_SESSION_ID": "", "CLAUDE_CODE_SESSION_ID": "", "CLAUDE_PROJECT_DIR": other_cwd }),
            "another session works there: the shared server finds the caller by folder"
        );
    }

    #[tokio::test]
    async fn an_opencode_session_gets_the_cockpit_server_back_and_an_unused_folder_lets_it_go() {
        use crate::opencode::adapter::tests::{fixture_server, mcp_puts};
        let (config, seen) = fixture_server(vec![]).await;
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&home.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let service = AgentService::new(db.clone(), Arc::new(crate::launch::testing::FixedProjects::default()), None, vec![Arc::new(OpenCodeAdapter::new(config).unwrap())]);
        let servers = || Some(json!({ "cockpit": { "command": "cockpit", "args": ["mcp"], "env": {} } }));
        let seen_in = |id: &str, cwd: &str| SessionService::new(&db).seen(&SessionSeen { id, harness: Harness::Opencode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: Some(cwd), transcript_path: None }).unwrap();

        // The fixture's folders hold a dead server (the OpenCode server restarted): it is added again, with the session's id.
        seen_in("ses_a", "/work/restarted");
        service.attach_opencode_mcp("ses_a", Path::new("/work/restarted"), servers(), false).await;
        assert_eq!(mcp_puts(&seen)[0].1["config"]["environment"], json!({ "COCKPIT_SESSION_ID": "ses_a" }));
        // Still connected: left alone.
        seen_in("ses_c", "/work/connected");
        service.attach_opencode_mcp("ses_c", Path::new("/work/connected"), servers(), false).await;
        assert_eq!(mcp_puts(&seen).len(), 1);
        // A second live session in the folder (a fork): found by folder from now on.
        service.attach_opencode_mcp("ses_fork", Path::new("/work/restarted"), servers(), true).await;
        assert_eq!(mcp_puts(&seen)[1].1["config"]["environment"]["COCKPIT_SESSION_ID"], json!(""));
        assert_eq!(service.opencode_cwd("ses_a").unwrap(), Some("/work/restarted".into()));
        assert_eq!(service.opencode_cwd("sess-claude").unwrap(), None);

        // The folder is in use while a live session other than the one leaving works there.
        let dir = Path::new("/work/restarted");
        assert!(opencode_folder_in_use(&db, dir, None).unwrap());
        assert!(!opencode_folder_in_use(&db, dir, Some("ses_a")).unwrap(), "only ses_a works there");
        cockpit_core::archive::ArchiveService::new(&db).archive(cockpit_core::archive::Archivable::Session, "ses_a", cockpit_core::types::ArchivedBy::User, None).unwrap();
        assert!(!opencode_folder_in_use(&db, dir, None).unwrap(), "an archived session does not hold the folder");
        assert!(!release_opencode_mcp(&db, Path::new("/work/connected"), None).await.unwrap(), "ses_c still works there: nothing is removed, and OpenCode is not asked");
    }

    #[tokio::test]
    async fn task_output_reads_only_the_file_the_session_reported() {
        let (service, _peer, dir, _db) = service();
        let file = dir.path().join("b1.output");
        std::fs::write(&file, "building\ndone\n").unwrap();
        let ended = |session: &str| AgentEvent::Live {
            session_id: session.to_owned(),
            event: crate::live::LiveEvent::TaskNotification { task_id: "b1".into(), tool_use_id: None, status: "completed".into(), task_type: None, output_file: file.to_string_lossy().into_owned(), summary: String::new(), usage: None, duration_ms: None },
        };
        // Not reported yet, and the session is not open here: nothing, and nothing more to come.
        assert_eq!(service.task_output("s1", "b1").await.unwrap(), crate::live::TaskOutput { text: String::new(), truncated: false, done: true });
        service.apply(&ended("s1")).unwrap();
        assert_eq!(service.task_output("s1", "b1").await.unwrap(), crate::live::TaskOutput { text: "building\ndone\n".into(), truncated: false, done: true });
        // The same task id under another session does not reach that file.
        assert_eq!(service.task_output("s2", "b1").await.unwrap().text, "");
    }

    /// What an update's restart waits for: hosted sessions working or running background tasks. Idle ones and
    /// ones waiting on the user are not, nor are sessions at work that this app does not host.
    #[tokio::test]
    async fn busy_hosted_count_counts_hosted_sessions_at_work() {
        let started = std::sync::atomic::AtomicU32::new(0);
        let (sidecar, _peer) = fake_sidecar(move |method, _| match method {
            "start" => Ok(json!({ "sessionId": format!("live-{}", started.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let claude = Arc::new(ClaudeAdapter::new(dir.path().join("projects"), sidecar));
        let service = AgentService::new(db.clone(), Arc::new(crate::launch::testing::FixedProjects::default()), Some(claude), vec![]);
        let set = |id: &str, state: SessionState| SessionService::new(&db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd: None, transcript_path: None }).unwrap();

        assert_eq!(service.busy_hosted_count().unwrap(), 0, "nothing hosted");
        let mut live = Vec::new();
        for _ in 0..5 {
            live.push(service.start(Harness::ClaudeCode, dir.path(), "hi", StartOpts::default()).await.unwrap());
        }
        for (id, state) in live.iter().zip([SessionState::Working, SessionState::Background, SessionState::Idle, SessionState::Waiting]) {
            set(id, state);
        }
        set("elsewhere", SessionState::Working);
        assert_eq!(service.busy_hosted_count().unwrap(), 3, "working, background, and live-4 that has no row yet");
        set(&live[4], SessionState::Idle);
        assert_eq!(service.busy_hosted_count().unwrap(), 2);
        assert_eq!(busy_among(&db, &["elsewhere".into(), live[2].clone()]).unwrap(), 1, "the same rule for any hosted list (Codex threads)");
    }

    /// A service whose process table is `processes`, with one Claude transcript `term-1` recorded in `/work/app`.
    fn service_with(processes: Vec<(u32, &'static str, &'static str)>) -> (Arc<AgentService>, FakePeer, tempfile::TempDir, Db) {
        let (sidecar, peer) = fake_sidecar(|_, _| Ok(json!({ "ok": true })));
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let project = dir.path().join("projects").join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        let lines = [
            json!({"type": "user", "cwd": "/work/app", "message": {"content": "why is the login slow"}}),
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "The session lookup\nruns twice per request."}]}}),
            json!({"type": "ai-title", "aiTitle": "Slow login"}),
        ];
        std::fs::write(project.join("term-1.jsonl"), lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n")).unwrap();
        let claude = Arc::new(ClaudeAdapter::new(dir.path().join("projects"), sidecar));
        let service = AgentService::new(db.clone(), Arc::new(crate::launch::testing::FixedProjects::default()), Some(claude), vec![]).with_processes(Box::new(crate::claude::owner::tests::FakeProcesses(processes)));
        (Arc::new(service), peer, dir, db)
    }

    #[tokio::test]
    async fn a_terminal_session_is_continued_in_place_once_the_terminal_lets_go() {
        let (service, mut peer, _dir, db) = service_with(vec![(20, "claude", "/work/app"), (21, "claude --output-format stream-json", "/work/app")]);
        let sessions = SessionService::new(&db);
        let seen = |state| sessions.seen(&SessionSeen { id: "term-1", harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state, cwd: Some("/work/app"), transcript_path: None }).unwrap();

        // Open in a terminal: said precisely, and not resumed underneath it.
        seen(SessionState::Idle);
        assert_eq!(service.owner("term-1").unwrap(), SessionOwner { owner: OwnerKind::Terminal, pid: Some(20) });
        let refused = service.send("term-1", "continue", MessageSender::User).await.unwrap_err().to_string();
        assert!(refused.contains("running in your terminal (process 20)"), "{refused}");
        assert!(service.resume("term-1").await.is_err());
        assert_eq!(service.owner("unknown").unwrap().owner, OwnerKind::None);

        // Ended there (SessionEnd hook): a message resumes the same session id, and there is still one row.
        seen(SessionState::Done);
        assert_eq!(service.owner("term-1").unwrap(), SessionOwner::of(OwnerKind::None));
        service.send("term-1", "continue", MessageSender::User).await.unwrap();
        let sent = peer.requests.recv().await.unwrap();
        assert_eq!((sent["method"].as_str(), &sent["params"]), (Some("send"), &json!({"sessionId": "term-1", "cwd": "/work/app", "text": "continue"})));
        assert_eq!(service.owner("term-1").unwrap().owner, OwnerKind::App);
        assert_eq!(sessions.list(None, 10).unwrap().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["term-1"]);

        // Names: Claude Code's own title wins over the first prompt; the last reply is kept as the summary.
        assert_eq!(service.refresh_names().unwrap()["term-1"], "Slow login");
        let row = sessions.get("term-1").unwrap().unwrap();
        assert_eq!((row.title, row.summary.as_deref()), (None, Some("The session lookup runs twice per request.")));
        assert_eq!(db.conn().unwrap().query_row("SELECT first_prompt FROM sessions WHERE id = 'term-1'", [], |r| r.get::<_, String>(0)).unwrap(), "why is the login slow");
    }

    #[tokio::test]
    async fn a_finished_turn_a_stop_hook_blocked_keeps_the_answer_before_the_block_as_its_summary() {
        let (service, _peer, dir, db) = service();
        let id = service.start(Harness::ClaudeCode, dir.path(), "research it", StartOpts::default()).await.unwrap();
        let project = dir.path().join("projects").join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        let line = |l: serde_json::Value| l.to_string();
        let first_turn = [
            line(json!({"type": "user", "uuid": "u0", "cwd": "/work/app", "message": {"content": "earlier"}})),
            line(json!({"type": "assistant", "uuid": "a0", "message": {"content": [{"type": "text", "text": "The previous turn's answer."}]}})),
        ];
        let rest = [
            line(json!({"type": "user", "uuid": "u1", "message": {"content": "research it"}})),
            line(json!({"type": "assistant", "uuid": "a1", "message": {"content": [{"type": "text", "text": "The full report."}]}})),
            line(json!({"type": "attachment", "uuid": "h1", "attachment": {"type": "hook_blocking_error", "hookEvent": "Stop", "blockingError": {"blockingError": "tests fail", "command": "verify"}}})),
            line(json!({"type": "assistant", "uuid": "a2", "message": {"content": [{"type": "text", "text": "The hook failure is unrelated."}]}})),
        ];
        let path = project.join(format!("{id}.jsonl"));
        SessionService::new(&db).seen(&SessionSeen { id: &id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: Some("/work/app"), transcript_path: None }).unwrap();
        let assistant = |uuid: &str| AgentEvent::Message { session_id: id.clone(), message: Message { id: Some(uuid.into()), session_id: id.clone(), role: Role::Assistant, blocks: vec![crate::types::Block::Text { text: "x".into() }], timestamp: None } };
        let finished = AgentEvent::Finished { session_id: id.clone(), harness: Harness::ClaudeCode, ok: true, result: Some("The hook failure is unrelated.".into()), error: None, failure: None, decode_errors: Vec::new() };
        let summary = || SessionService::new(&db).get(&id).unwrap().unwrap().summary;

        // The transcript is not flushed yet (it still ends with the previous turn): the turn's own result, never the previous turn's reply.
        std::fs::write(&path, first_turn.join("\n") + "\n").unwrap();
        service.apply(&assistant("a2")).unwrap();
        service.apply(&finished).unwrap();
        assert_eq!(summary().as_deref(), Some("The hook failure is unrelated."));

        // Flushed up to the turn's last message: the rule on the transcript gives the answer before the block.
        std::fs::write(&path, [first_turn.as_slice(), rest.as_slice()].concat().join("\n") + "\n").unwrap();
        service.apply(&assistant("a2")).unwrap();
        service.apply(&finished).unwrap();
        assert_eq!(summary().as_deref(), Some("The full report."));
    }

    #[tokio::test]
    async fn a_session_started_a_moment_ago_reads_as_empty_until_its_transcript_is_written() {
        let (service, _peer, dir, _db) = service();
        let id = service.start(Harness::ClaudeCode, dir.path(), "hi", StartOpts::default()).await.unwrap();

        // Claude Code has not written the transcript yet: an empty conversation, not an error.
        assert!(service.tail_messages(&id, 1024).await.unwrap().is_empty());
        assert!(service.messages(&id).await.unwrap().is_empty());
        assert!(service.checklist(&id).await.unwrap().is_empty());
        // An id nobody started is still not found.
        assert!(service.tail_messages("unknown", 1024).await.unwrap_err().to_string().contains("no Claude Code transcript"));

        // Once it is written, it is read.
        let project = dir.path().join("projects").join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join(format!("{id}.jsonl")), json!({"type": "user", "cwd": "/work/app", "message": {"content": "hi"}}).to_string() + "\n").unwrap();
        assert_eq!(service.tail_messages(&id, 1024).await.unwrap().len(), 1);
        assert_eq!(service.messages(&id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_answer_can_carry_a_note_and_returns_the_session_continuing() {
        let (service, mut peer, dir, db) = service();
        let _bridge = service.spawn_bridge();
        let inbox = InboxService::new(&db);
        let id = service.start(Harness::ClaudeCode, dir.path(), "hi", StartOpts::default()).await.unwrap();
        let ask = |peer: &FakePeer, request: &str| peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": request, "toolName": "Bash", "input": {"command": "grep -r x ."}}));
        let open = || inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop();

        // Allowed for the rest of the session, with a note: the reply goes first, the note follows as a message.
        ask(&peer, "r1");
        let item = wait_for(open).await;
        SessionService::new(&db).seen(&SessionSeen { id: &id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Waiting, cwd: None, transcript_path: None }).unwrap();
        let session = service.answer_inbox_with_note(&item.id, &json!({"type": "allow", "session": true}), Some(" prefer rg next time ")).await.unwrap().unwrap();
        assert_eq!((session.id.as_str(), session.state), (id.as_str(), SessionState::Working));
        assert_eq!(next_reply(&mut peer).await, json!({"requestId": "r1", "reply": {"type": "allow", "always": false, "updated_input": null, "session": true}}));
        let followed = loop {
            let request = peer.requests.recv().await.unwrap();
            if request["method"] == "send" {
                break request["params"].clone();
            }
        };
        assert_eq!((followed["sessionId"].as_str(), followed["text"].as_str()), (Some(id.as_str()), Some("prefer rg next time")));

        // Denied with a note: the note is the reason the agent reads.
        ask(&peer, "r2");
        let item = wait_for(open).await;
        service.answer_inbox_with_note(&item.id, &json!({"type": "deny"}), Some("use rg instead")).await.unwrap();
        assert_eq!(next_reply(&mut peer).await["reply"], json!({"type": "deny", "message": "use rg instead", "interrupt": false}));
        assert!(service.answer_inbox_with_note("nope", &json!({"type": "allow"}), None).await.is_err());
    }

    #[tokio::test]
    async fn listing_models_again_writes_nothing() {
        let (sidecar, _peer) = fake_sidecar(|method, _| match method {
            "models" => Ok(json!({ "source": "live", "models": [{"value": "sonnet", "displayName": "Sonnet", "resolvedModel": "claude-sonnet-5"}] })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let claude = ClaudeAdapter::new(dir.path().join("projects"), sidecar);
        let service = AgentService::new(db.clone(), Arc::new(crate::launch::testing::FixedProjects::default()), Some(Arc::new(claude)), vec![]);
        service.models().await.unwrap();
        let before = cockpit_core::changes::versions(&db.conn().unwrap()).unwrap();
        service.models().await.unwrap();
        assert_eq!(cockpit_core::changes::changed(&before, &cockpit_core::changes::versions(&db.conn().unwrap()).unwrap()), Vec::<String>::new(), "a read that changes nothing must not bump a topic, or every view refetches in a loop");
    }

    #[tokio::test]
    async fn model_and_mode_apply_live_or_on_the_next_reopen_and_the_inspector_follows() {
        let (sidecar, mut peer) = fake_sidecar(|method, params| match method {
            "start" => Ok(json!({ "sessionId": "s1" })),
            "set_model" | "set_effort" => Ok(json!({ "applied": true })),
            // Claude Code answers with the mode now in effect.
            "set_permission_mode" => Ok(json!({ "applied": true, "mode": if params["mode"] == "bypassPermissions" { "default" } else { params["mode"].as_str().unwrap() } })),
            "models" => Ok(json!({ "source": "live", "models": [{"value": "sonnet", "displayName": "Sonnet", "description": "Everyday", "resolvedModel": "claude-sonnet-5", "supportsEffort": true, "supportedEffortLevels": ["low", "high", "future"]}, {"displayName": "no value"}] })),
            "inspect" => Ok(json!({ "live": true, "init": null, "context": {"value": {"totalTokens": 1200, "maxTokens": 200000, "categories": []}}, "mcpServers": {"value": []} })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let project = dir.path().join("projects").join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("cold-1.jsonl"), "{\"type\":\"user\",\"cwd\":\"/work/app\",\"message\":{\"content\":\"hi\"}}\n").unwrap();
        let reopen_db = db.clone();
        let claude = ClaudeAdapter::new(dir.path().join("projects"), sidecar).with_reopen_params(Arc::new(move |id| crate::launch::reopen_params(&reopen_db, &crate::launch::testing::FixedProjects::default(), id)));
        let service = Arc::new(AgentService::new(db.clone(), Arc::new(crate::launch::testing::FixedProjects::default()), Some(Arc::new(claude)), vec![]));
        let sessions = SessionService::new(&db);
        let _bridge = service.spawn_bridge();

        // Not live: stored, nothing is sent to the sidecar, and the next reopen carries the choices.
        sessions.seen(&SessionSeen { id: "cold-1", harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Done, cwd: Some("/work/app"), transcript_path: None }).unwrap();
        assert_eq!(service.set_model("cold-1", " opus ").await.unwrap(), SettingChange { applied: Applied::NextResume, value: "opus".into() });
        assert_eq!(service.set_permission_mode("cold-1", PermissionMode::AcceptEdits).await.unwrap(), SettingChange { applied: Applied::NextResume, value: "accept_edits".into() });
        assert_eq!(service.set_effort("cold-1", Effort::High).await.unwrap().applied, Applied::NextResume);
        let cold = service.inspect("cold-1").await.unwrap();
        assert_eq!((cold.live, cold.chosen_model.as_deref(), cold.chosen_permission_mode, cold.chosen_effort, cold.unavailable[0].field.as_str()), (false, Some("opus"), Some(PermissionMode::AcceptEdits), Some(Effort::High), "sdk"));
        service.send("cold-1", "continue", MessageSender::User).await.unwrap();
        let mut sent = peer.requests.recv().await.unwrap();
        // The agent profiles come back as subagents at every reopen.
        let agents = sent["params"].as_object_mut().unwrap().remove("agents").expect("subagents on reopen");
        assert_eq!((agents["scout"]["model"].as_str(), agents.get("general")), (Some("haiku"), None));
        let mut expected = json!({"sessionId": "cold-1", "cwd": "/work/app", "text": "continue", "origin": "terminal", "model": "opus", "permissionMode": "acceptEdits", "effort": "high"});
        // A reopen gives the session the cockpit server whenever there is a `cockpit` binary to run it.
        if let Ok(servers) = cockpit_mcp_servers() {
            expected["mcpServers"] = servers;
        }
        assert_eq!((sent["method"].as_str(), &sent["params"]), (Some("send"), &expected));
        assert!(sessions.get("cold-1").unwrap().unwrap().user_sent_at.is_some(), "a message from the user is stamped on the chat");
        sessions.set_field("cold-1", "title", Some("t")).unwrap();
        db.conn().unwrap().execute("UPDATE sessions SET user_sent_at = NULL WHERE id = 'cold-1'", []).unwrap();
        service.send("cold-1", "from an agent", MessageSender::Agent).await.unwrap();
        assert!(sessions.get("cold-1").unwrap().unwrap().user_sent_at.is_none(), "an agent's message is not the user writing to the chat");
        assert!(service.set_model("unknown", "opus").await.is_err(), "a session without a row cannot store a choice");
        assert!(service.set_model("ses_abc", "opus").await.unwrap_err().to_string().contains("not supported for OpenCode"));
        assert!(service.inspect("ses_abc").await.is_err());

        // Live: sent to the running session and stored; the answer's mode is the one recorded.
        let spec = LaunchSpec { folder: LaunchFolder::Path(dir.path().into()), permission_mode: Some(PermissionMode::Plan), ..LaunchSpec::new(Harness::ClaudeCode, cockpit_core::types::StartedBy::User, "hi") };
        let id = SessionLauncher::new(&service).launch(spec).await.unwrap().session.id;
        assert_eq!(settings::get(&db, &id).unwrap().permission_mode, Some(PermissionMode::Plan));
        assert_eq!(service.set_model(&id, "sonnet").await.unwrap().applied, Applied::Live);
        assert_eq!(service.set_permission_mode(&id, PermissionMode::BypassPermissions).await.unwrap(), SettingChange { applied: Applied::Live, value: "default".into() });
        assert_eq!(service.set_effort(&id, Effort::Max).await.unwrap(), SettingChange { applied: Applied::Live, value: "max".into() });
        let mut methods = Vec::new();
        while let Ok(request) = peer.requests.try_recv() {
            methods.push((request["method"].as_str().unwrap().to_owned(), request["params"].clone()));
        }
        assert!(methods.contains(&("set_model".into(), json!({"sessionId": id, "model": "sonnet"}))), "{methods:?}");
        assert!(methods.contains(&("set_permission_mode".into(), json!({"sessionId": id, "mode": "bypassPermissions"}))));
        assert!(methods.contains(&("set_effort".into(), json!({"sessionId": id, "effort": "max"}))));
        assert_eq!((sessions.get(&id).unwrap().unwrap().model.as_deref(), settings::get(&db, &id).unwrap().permission_mode), (Some("sonnet"), Some(PermissionMode::Default)));

        let models = service.models().await.unwrap();
        assert_eq!(models, [ModelInfo { value: "sonnet".into(), display_name: "Sonnet".into(), description: "Everyday".into(), resolved_model: Some("claude-sonnet-5".into()), supports_effort: true, effort_levels: vec![Effort::Low, Effort::High], source: ModelsSource::Live }]);

        // Following: a snapshot first (SDK context, no transcript yet), then usage events as they come,
        // and the turn's cost and context window are kept for when the session is cold.
        let mut updates = service.inspect_follow(&id).unwrap();
        let InspectUpdate::Snapshot { inspection } = next_update(&mut updates).await else { panic!("the first update is a snapshot") };
        assert_eq!((inspection.live, inspection.context.used_tokens, inspection.context.window_tokens, inspection.model.as_deref()), (true, Some(1200), Some(200000), Some("sonnet")));
        peer.emit(json!({"type": "usage", "sessionId": "another", "kind": "message", "usage": {"input_tokens": 1}}));
        peer.emit(json!({"type": "usage", "sessionId": id, "kind": "message", "model": "claude-sonnet-5", "messageId": "m1", "usage": {"input_tokens": 3, "output_tokens": 40, "cache_read_input_tokens": 900, "cache_creation_input_tokens": 100}, "subagent": false}));
        let InspectUpdate::Event { event: AgentEvent::Usage(usage) } = next_update(&mut updates).await else { panic!("a usage event") };
        assert_eq!((usage.kind, usage.model.as_deref(), usage.cache_read_tokens, usage.cost_usd), (Some(UsageKind::Message), Some("claude-sonnet-5"), 900, None));
        peer.emit(json!({"type": "usage", "sessionId": id, "kind": "turn", "usage": {"input_tokens": 3, "output_tokens": 40}, "contextTokens": 1300, "contextWindow": 200000, "costUsd": 0.02, "durationMs": 1500}));
        assert!(matches!(next_update(&mut updates).await, InspectUpdate::Event { event: AgentEvent::Usage(u) } if u.kind == Some(UsageKind::Turn) && u.context_window == Some(200000)));
        peer.emit(json!({"type": "finished", "sessionId": id, "ok": true, "result": "done"}));
        assert!(matches!(next_update(&mut updates).await, InspectUpdate::Snapshot { .. }), "a finished turn is followed by a fresh snapshot");
        let stored = wait_for(|| Some(settings::get(&db, &id).unwrap()).filter(|s| s.cost_usd.is_some())).await;
        assert_eq!((stored.cost_usd, stored.context_window), (Some(0.02), Some(200000)));
        // Another model has another window: the stored one goes until the next turn reports it.
        service.set_model(&id, "opus").await.unwrap();
        assert_eq!(settings::get(&db, &id).unwrap().context_window, None);
    }

    async fn next_update(updates: &mut BoxStream<'static, InspectUpdate>) -> InspectUpdate {
        tokio::time::timeout(Duration::from_secs(5), updates.next()).await.expect("update in time").expect("stream open")
    }

    pub(super) async fn wait_for<T>(mut probe: impl FnMut() -> Option<T>) -> T {
        for _ in 0..200 {
            if let Some(found) = probe() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("condition not met in time");
    }

    async fn next_reply(peer: &mut FakePeer) -> Value {
        loop {
            let request = tokio::time::timeout(Duration::from_secs(5), peer.requests.recv()).await.unwrap().unwrap();
            if request["method"] == "reply" {
                return request["params"].clone();
            }
        }
    }

    #[tokio::test]
    async fn events_become_inbox_items_and_answers_become_replies() {
        let (service, mut peer, dir, db) = service();
        let _bridge = service.spawn_bridge();
        let inbox = InboxService::new(&db);
        let spec = LaunchSpec { folder: LaunchFolder::Path(dir.path().into()), model: Some("haiku".into()), ..LaunchSpec::new(Harness::ClaudeCode, cockpit_core::types::StartedBy::User, "hi") };
        let id = SessionLauncher::new(&service).launch(spec).await.unwrap().session.id;
        let row = SessionService::new(&db).get(&id).unwrap().unwrap();
        assert_eq!((row.origin, row.state, row.model.as_deref()), (SessionOrigin::App, SessionState::Working, Some("haiku")));
        assert_eq!(service.harness_of(&id).unwrap(), Harness::ClaudeCode);
        assert_eq!(service.harness_of("ses_abc").unwrap(), Harness::Opencode);

        // Permission: answered by another process straight in the database (what `cockpit inbox answer` does).
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r1", "toolName": "Bash", "input": {"command": "ls"}, "canAlwaysAllow": true}));
        let item = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        assert_eq!((item.title.as_str(), item.body.as_str(), item.payload["request_id"].as_str()), ("Allow Bash?", "ls", Some("r1")));
        inbox.answer(&item.id, &json!({"type": "allow", "always": true})).unwrap();
        assert_eq!(next_reply(&mut peer).await, json!({"requestId": "r1", "reply": {"type": "allow", "always": true, "updated_input": null}}));

        // Question: answered through the service, with the normalized schema in the payload.
        peer.emit(json!({"type": "question_asked", "sessionId": id, "requestId": "r2", "questions": [{"question": "Which db?", "header": "DB", "multiSelect": false, "options": [{"label": "SQLite", "description": "file"}]}]}));
        let question = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Question)).unwrap().pop()).await;
        assert_eq!(question.payload["questions"][0]["options"][0]["label"], "SQLite");
        assert!(service.answer_inbox(&question.id, &json!({"choice": "SQLite"})).await.is_err(), "a malformed answer is refused and the item stays open");
        service.answer_inbox(&question.id, &json!({"type": "answers", "answers": {"Which db?": "SQLite"}})).await.unwrap();
        assert_eq!(next_reply(&mut peer).await["reply"], json!({"type": "answers", "answers": {"Which db?": "SQLite"}}));

        // Dismissed → cancel. Unreadable answer → deny, so the agent never hangs.
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r3", "toolName": "Edit", "input": {}}));
        let third = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        inbox.dismiss(&third.id).unwrap();
        assert_eq!(next_reply(&mut peer).await["reply"], json!({"type": "cancel"}));
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r4", "toolName": "Edit", "input": {}}));
        let fourth = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        inbox.answer(&fourth.id, &json!("yes please")).unwrap();
        assert_eq!(next_reply(&mut peer).await["reply"]["type"], "deny");

        // Withdrawn by the harness → the item is dismissed. State events update the session row.
        peer.emit(json!({"type": "permission_requested", "sessionId": id, "requestId": "r5", "toolName": "Edit", "input": {}}));
        let fifth = wait_for(|| inbox.list(Some(InboxState::Open), Some(InboxKind::Permission)).unwrap().pop()).await;
        peer.emit(json!({"type": "request_cancelled", "sessionId": id, "requestId": "r5"}));
        wait_for(|| (inbox.get(&fifth.id).unwrap().unwrap().state == InboxState::Dismissed).then_some(())).await;
        peer.emit(json!({"type": "state", "sessionId": id, "state": "idle"}));
        wait_for(|| (SessionService::new(&db).get(&id).unwrap().unwrap().state == SessionState::Idle).then_some(())).await;
    }
}
