//! `SessionLauncher`: the only way a session is started (or forked). Every caller (the composer,
//! a project's Start, the CLI, child sessions) hands it a `LaunchSpec`; it resolves the rest the
//! same way for all of them, starts the harness's session, and writes the session's row, its launch
//! record and what the rest of the app reads of it in one transaction. A reopen starts the session
//! from that record again (`reopen_params`), with what changed since read live over it.
use super::store;
use super::types::{LaunchFolder, LaunchProfile, LaunchRecord, LaunchSpec, Launched};
use crate::adapter::Capabilities;
use crate::inspect::store as settings;
use crate::profiles::types::{AppliedProfile, ThinkingMode};
use crate::profiles::ProfileService;
use crate::service::{cockpit_mcp_servers, AgentService, COCKPIT_MCP_ORIGIN};
use crate::types::StartOpts;
use anyhow::{Context, Result};
use cockpit_core::attention::record_problem;
use cockpit_core::project::{ProjectContext, SessionBrief, SessionPlace, SessionStarter, StartRequest};
use cockpit_core::sessions::{LaunchedRow, SessionService};
use cockpit_core::types::{Harness, SessionOrigin, SessionState, StartedBy};
use cockpit_core::remedy::Problem;
use cockpit_core::Db;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `errors.origin` of what went wrong setting up a new session's place (the session's banner shows it).
const PLACE_PROBLEM: &str = "session.place";

/// `~/x` → the home folder; `None` → a fresh scratch folder under the cockpit home. The folder as
/// the system names it (`canonicalize`), so rows and transcripts agree on it.
pub fn session_dir(cwd: Option<&str>) -> Result<PathBuf> {
    let dir = match cwd.map(str::trim).filter(|c| !c.is_empty()) {
        Some(cwd) => match cwd.strip_prefix('~') {
            Some(rest) => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(rest.trim_start_matches('/')),
            None => PathBuf::from(cwd),
        },
        None => {
            let dir = cockpit_core::paths::scratch().join(cockpit_core::new_id());
            std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
            dir
        }
    };
    dir.canonicalize().with_context(|| format!("{} is not a folder on this Mac", dir.display()))
}

/// Each once, in order.
fn unique(lists: &[&[String]]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in lists.iter().flat_map(|l| l.iter()) {
        if !out.contains(item) {
            out.push(item.clone());
        }
    }
    out
}

/// The project's folders (its place's folder and other folders) other than `cwd`, as the system names them.
fn project_dirs(place: &SessionPlace, cwd: &Path) -> Vec<String> {
    place
        .cwd
        .iter()
        .chain(place.additional_dirs.iter())
        .filter_map(|d| Path::new(d).canonicalize().ok())
        .filter(|d| d != cwd)
        .map(|d| d.to_string_lossy().into_owned())
        .fold(Vec::new(), |mut out, d| {
            if !out.contains(&d) {
                out.push(d);
            }
            out
        })
}

impl LaunchRecord {
    /// The harness options this record starts a session with. The caller adds what is read at the
    /// moment of the start: paused connectors, and (first start only) the context and attachments.
    pub fn start_opts(&self) -> StartOpts {
        StartOpts {
            model: self.model.clone(),
            permission_mode: self.permission_mode,
            mcp_servers: self.mcp_servers.clone(),
            tools: self.tools.clone(),
            origin: Some(self.origin),
            additional_dirs: unique(&[&self.project_dirs, &self.extra_dirs]),
            env: self.env.clone(),
            append_system_prompt: self.append_system_prompt.clone(),
            effort: self.effort,
            thinking_off: self.thinking_off,
            allowed_tools: self.allowed_tools.clone(),
            disallowed_tools: unique(&[&self.disallowed_tools, &self.tools_off]),
            connectors_off: self.connectors_off.clone(),
            policy_project: self.project_id.clone(),
            read_only: self.read_only,
            ..Default::default()
        }
    }

    /// What the profile gave the session, as `session_profiles` keeps it.
    fn applied(&self) -> AppliedProfile {
        AppliedProfile {
            model: self.model.clone(),
            effort: self.effort,
            thinking: self.thinking_off.then_some(ThinkingMode::Off),
            permission_mode: self.permission_mode,
            append_system_prompt: self.append_system_prompt.clone(),
            allowed_tools: self.allowed_tools.clone(),
            disallowed_tools: self.disallowed_tools.clone(),
            read_only: self.read_only,
        }
    }
}

/// A spec resolved into what the harness is started with and what is saved.
struct Resolved {
    record: LaunchRecord,
    prompt: String,
    /// The project's repos that could not be set up (`SessionPlace::warnings`).
    warnings: Vec<Problem>,
}

/// Resolves a spec: where it runs, what it is told about its project, its environment and folders,
/// the profile, connectors, model and mode. Blocking (it may make worktrees).
/// Precedence for model, mode and effort: explicit (the spec) > profile > the parent's mode (a
/// child) > the user's defaults for the harness (`store::defaults`).
fn resolve(db: &Db, project: &dyn ProjectContext, caps: Capabilities, spec: &LaunchSpec) -> Result<Resolved> {
    let workspace = spec.workspace_id.as_deref().map(|w| project.workspace(w)).transpose()?;
    let mut warnings = vec![];
    let mut project_place = None;
    let (cwd, place, scratch) = match &spec.folder {
        LaunchFolder::Scratch => {
            anyhow::ensure!(workspace.is_none(), "a scratch folder was asked for, yet a worktree was named too");
            (session_dir(None)?, SessionPlace::default(), true)
        }
        LaunchFolder::Path(dir) => (session_dir(Some(&dir.to_string_lossy()))?, workspace.unwrap_or_default(), false),
        LaunchFolder::Auto => match (workspace, spec.project_id.as_deref()) {
            (Some(place), _) => (session_dir(Some(place.cwd.as_deref().context("the worktree has no folder")?))?, place, false),
            (None, Some(project_id)) => {
                let place = project.place(project_id, true)?;
                warnings = place.warnings.clone();
                project_place = Some(place.clone());
                match place.cwd.clone() {
                    Some(cwd) => (session_dir(Some(&cwd))?, place, false),
                    None => (session_dir(None)?, place, true),
                }
            }
            (None, None) => (session_dir(None)?, SessionPlace::default(), true),
        },
    };
    let project_dirs = match spec.project_id.as_deref() {
        Some(project_id) => project_dirs(&match project_place {
            Some(place) => place,
            None => project.place(project_id, false)?,
        }, &cwd),
        None => vec![],
    };
    let extra_dirs: Vec<String> = spec.extra_dirs.iter().map(|d| session_dir(Some(d)).map(|d| d.to_string_lossy().into_owned())).collect::<Result<_>>()?;
    // The session is told what its project is about: tickets, pull requests, sources, artifacts, and where it runs.
    let brief = match spec.project_id.as_deref() {
        Some(project_id) => {
            let here = SessionPlace { cwd: (!scratch).then(|| cwd.to_string_lossy().into_owned()), additional_dirs: unique(&[&project_dirs, &extra_dirs]), warnings: warnings.clone(), ..place.clone() };
            Some(project.brief(project_id, &here)?)
        }
        // A session outside any project that works in a repo is told the repo's setup notes.
        None if !scratch => project.repo_notes(&cwd, &place)?.map(|text| SessionBrief { text, env: Default::default() }),
        None => None,
    };
    let mut env = brief.as_ref().map(|b| b.env.clone()).unwrap_or_default();
    env.extend(spec.env.clone());

    let profiles = ProfileService::new(db);
    let profile = spec.profile_id.as_deref().map(|id| profiles.get(id)).transpose()?;
    let mut opts = StartOpts { model: spec.model.clone(), permission_mode: spec.permission_mode, effort: spec.effort, ..Default::default() };
    let applied = profile.as_ref().map(|p| profiles.apply(p, &mut opts)).transpose()?;
    // Read-only on a harness whose sandbox is all of it and that takes no tool lists (Codex): the
    // edit tools a read-only profile removes are not handed to it as well.
    if opts.read_only && caps.read_only && !caps.tool_lists {
        let edits = cockpit_core::tools::names(&[cockpit_core::tools::Capability::Edits]);
        opts.disallowed_tools.retain(|t| !edits.contains(t));
    }
    if opts.permission_mode.is_none() && caps.permission_mode {
        if let Some(parent) = &spec.parent_session_id {
            opts.permission_mode = settings::get(db, parent)?.permission_mode;
        }
    }
    let defaults = store::defaults(db, spec.harness)?;
    opts.model = opts.model.or(defaults.model);
    if caps.permission_mode {
        opts.permission_mode = opts.permission_mode.or(defaults.permission_mode);
    }
    // Connectors switched off for this session, its profile, its project or everywhere are not started.
    let chosen = crate::connectors::policy::selection(db, spec.project_id.as_deref(), profile.as_ref(), &spec.connectors_off)?;
    let mut prompt = spec.prompt.clone();
    let mut append_system_prompt = with_waiting_guidance(caps, applied.as_ref().and_then(|a| a.append_system_prompt.clone()));
    // A harness without a system-prompt option gets the instructions ahead of the first prompt.
    if let (Some(append), false) = (&append_system_prompt, caps.append_system_prompt) {
        if !prompt.trim().is_empty() {
            prompt = format!("{append}\n\n{prompt}");
            append_system_prompt = None;
        }
    }
    let record = LaunchRecord {
        harness: spec.harness,
        origin: spec.origin,
        started_by: Some(spec.started_by),
        cwd: cwd.to_string_lossy().into_owned(),
        project_id: spec.project_id.clone(),
        workspace_id: place.workspace_id.clone(),
        repo: place.repo.clone(),
        branch: place.branch.clone(),
        parent_session_id: spec.parent_session_id.clone(),
        title: spec.title.clone(),
        profile: profile.as_ref().map(|p| LaunchProfile { id: p.id.clone(), name: p.input.name.clone() }),
        model: opts.model,
        permission_mode: opts.permission_mode,
        effort: opts.effort,
        thinking_off: opts.thinking_off,
        read_only: opts.read_only,
        append_system_prompt,
        allowed_tools: opts.allowed_tools,
        disallowed_tools: opts.disallowed_tools,
        connectors_off: chosen.own_off(),
        tools_off: chosen.tools_off,
        mcp_servers: spec.mcp_servers.clone(),
        tools: spec.tools.clone(),
        extra_dirs,
        project_dirs,
        env,
        context: brief.map(|b| b.text),
    };
    Ok(Resolved { record, prompt, warnings })
}

/// What every hosted session that can run commands in the background is told about waiting. A turn
/// held by a foreground poll loop or a long test run blocks the user and everything queued behind it
/// (measured: most of a slow turn's time went to a few such calls); `timing` records the ones that still happen
/// and /learn turns them into rules.
pub const WAITING_GUIDANCE: &str = "This session is supervised by Agent Workspace, which times every tool call. \
Anything that waits or runs for more than a minute (watching CI or a deploy, a long test suite or build, a dev server) \
runs in the background, and you wait for its completion notification: continue with work that does not depend on it, \
or end your turn and say what you are waiting on. To wait on a pull request's CI checks, call the cockpit \
`watch_checks` tool: the app wakes you when they finish. Never hold a turn in a foreground sleep or poll loop.";

/// The session's appended instructions: the waiting guidance where the harness can act on it, then the profile's.
fn with_waiting_guidance(caps: Capabilities, profile: Option<String>) -> Option<String> {
    let guidance = caps.background_tasks.then(|| WAITING_GUIDANCE.to_owned());
    match (guidance, profile) {
        (Some(g), Some(p)) => Some(format!("{g}\n\n{p}")),
        (g, p) => g.or(p),
    }
}

/// Writes the session's row, its launch record and what the rest of the app reads of it (the
/// profile it came from, its connectors, its mode and effort) in one transaction.
fn write(db: &Db, id: &str, record: &LaunchRecord, state: SessionState) -> Result<()> {
    let started_by = record.started_by.with_context(|| format!("session {id} is launched without saying what started it"))?;
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    let row = LaunchedRow {
        id,
        harness: record.harness,
        origin: record.origin,
        state,
        cwd: &record.cwd,
        model: record.model.as_deref(),
        title: record.title.as_deref(),
        work_item_id: record.project_id.as_deref(),
        workspace_id: record.workspace_id.as_deref(),
        repo: record.repo.as_deref(),
        branch: record.branch.as_deref(),
        parent_session_id: record.parent_session_id.as_deref(),
        started_by,
    };
    SessionService::write_launched(&tx, &row)?;
    store::save(&tx, id, record)?;
    if let Some(profile) = &record.profile {
        crate::profiles::store::record_session(&tx, id, &profile.id, &profile.name, &record.applied())?;
    }
    if !record.connectors_off.is_empty() || !record.tools_off.is_empty() {
        crate::connectors::policy::record_session(&tx, id, &record.connectors_off, &record.tools_off)?;
    }
    settings::set_launched(&tx, id, record.permission_mode, record.effort)?;
    tx.commit()?;
    Ok(())
}

/// A session's record as it stands now: the saved one (or, for a session the launcher never
/// started, what its row says) with what was changed since read over it: the model, mode and
/// effort, its connectors, and the project it is in now. `None`: no such session.
fn current_record(db: &Db, id: &str) -> Result<Option<LaunchRecord>> {
    let row = SessionService::new(db).get(id)?;
    let saved = store::get(db, id)?;
    let mut record = match (saved, &row) {
        (Some(record), _) => record,
        (None, Some(row)) => LaunchRecord {
            harness: row.harness,
            origin: row.origin,
            started_by: row.started_by,
            cwd: row.cwd.clone().with_context(|| format!("session {id} has no folder"))?,
            project_id: row.work_item_id.clone(),
            workspace_id: row.workspace_id.clone(),
            repo: row.repo.clone(),
            branch: row.branch.clone(),
            parent_session_id: None,
            title: row.title.clone(),
            profile: None,
            model: None,
            permission_mode: None,
            effort: None,
            thinking_off: false,
            read_only: false,
            append_system_prompt: None,
            allowed_tools: vec![],
            disallowed_tools: vec![],
            connectors_off: vec![],
            tools_off: vec![],
            mcp_servers: None,
            tools: None,
            extra_dirs: vec![],
            project_dirs: vec![],
            env: Default::default(),
            context: None,
        },
        (None, None) => return Ok(None),
    };
    if let Some(row) = &row {
        record.model = row.model.clone().or(record.model);
        record.project_id = row.work_item_id.clone();
    }
    let stored = settings::get(db, id)?;
    record.permission_mode = stored.permission_mode.or(record.permission_mode);
    record.effort = stored.effort.or(record.effort);
    // Connectors switched for the session since it started (`connectors::live`) are kept there.
    let (own_off, tools_off) = crate::connectors::policy::of_session(db, id)?;
    record.connectors_off = own_off;
    record.tools_off = tools_off;
    Ok(Some(record))
}

/// The options a session is reopened with: its launch record overlaid with what is true now
/// (`current_record`), the connectors paused now, and its project's folders as they are now. A
/// session the app knows nothing of gets the cockpit's MCP server only.
pub fn reopen_opts(db: &Db, project: &dyn ProjectContext, id: &str) -> Result<StartOpts> {
    let mut opts = match current_record(db, id)? {
        Some(mut record) => {
            if let Some(project_id) = &record.project_id {
                record.project_dirs = project_dirs(&project.place(project_id, false)?, Path::new(&record.cwd));
            }
            record.start_opts()
        }
        None => StartOpts::default(),
    };
    opts.connectors_off = crate::connectors::policy::with_paused(db, &opts.connectors_off)?;
    if opts.mcp_servers.is_none() {
        opts.mcp_servers = cockpit_mcp_servers().map_err(|e| db.log_error(COCKPIT_MCP_ORIGIN, &format!("{id}: {e:#}"))).ok();
    }
    Ok(opts)
}

/// The sidecar `StartParams` fields a Claude Code session is reopened with: `reopen_opts`, and the
/// agent profiles as subagents as they are now (an edit reaches a session at its next reopen).
pub fn reopen_params(db: &Db, project: &dyn ProjectContext, id: &str) -> Result<serde_json::Map<String, serde_json::Value>> {
    let mut opts = reopen_opts(db, project, id)?;
    opts.agents = Some(ProfileService::new(db).subagents(opts.read_only)?);
    let mut params = crate::claude::adapter::start_params(&opts);
    // Checked against the transcript by the adapter, which turns it into `resumeSessionAt` while it holds.
    if let Some(point) = crate::compose::store::rewind(db, id)? {
        params.insert("rewind".into(), json!({ "resume_at": point.resume_at, "old_leaf": point.old_leaf }));
    }
    Ok(params)
}

pub struct SessionLauncher<'a> {
    agents: &'a AgentService,
}

impl<'a> SessionLauncher<'a> {
    pub fn new(agents: &'a AgentService) -> Self {
        SessionLauncher { agents }
    }

    /// Starts the session the spec asks for. A project whose worktrees could not all be made still
    /// gets its session; the reasons come back in `warnings` and are recorded as the session's
    /// problems (`attention::record_problem`), so its banner and the feed show them with their remedy.
    pub async fn launch(&self, spec: LaunchSpec) -> Result<Launched> {
        let caps = self.agents.capabilities(spec.harness)?;
        let (db, project) = (self.agents.db().clone(), self.agents.project_handle());
        let resolved = {
            let spec = spec.clone();
            tokio::task::spawn_blocking(move || resolve(&db, project.as_ref(), caps, &spec)).await.context("launch task")??
        };
        let db = self.agents.db();
        let record = resolved.record;
        let mut opts = record.start_opts();
        opts.connectors_off = crate::connectors::policy::with_paused(db, &record.connectors_off)?;
        // The agent profiles as they are now, like paused connectors: read at every start, not saved.
        if caps.subagents {
            opts.agents = Some(ProfileService::new(db).subagents(record.read_only)?);
        }
        opts.context = record.context.clone();
        opts.attachments = spec.attachments.clone();
        let id = self.agents.start(spec.harness, Path::new(&record.cwd), &resolved.prompt, opts).await?;
        // Opened without a first message: no turn is running, and no state event will say so.
        let state = if spec.prompt.trim().is_empty() && spec.attachments.is_empty() { SessionState::Idle } else { SessionState::Working };
        write(db, &id, &record, state)?;
        for warning in &resolved.warnings {
            record_problem(db, PLACE_PROBLEM, warning, Some(&id), record.project_id.as_deref())?;
        }
        let session = SessionService::new(db).get(&id)?.with_context(|| format!("session {id} has no row"))?;
        Ok(Launched { session, warnings: resolved.warnings })
    }

    /// A copy of the session under a new id (all of it, or up to and including the message
    /// `up_to`), started from the source's launch record as it stands now: same folder, project,
    /// profile, connectors, mode and effort. It names the source as its parent.
    pub async fn fork(&self, source: &str, up_to: Option<&str>) -> Result<Launched> {
        let db = self.agents.db();
        let mut record = current_record(db, source)?.with_context(|| format!("no session {source}"))?;
        let id = match up_to {
            Some(up_to) => self.agents.fork_at(source, Some(up_to)).await?,
            None => self.agents.fork(source).await?,
        };
        record.parent_session_id = Some(source.to_owned());
        record.origin = SessionOrigin::App;
        record.started_by = Some(StartedBy::Fork);
        record.title = SessionService::new(db).get(source)?.and_then(|s| s.title).map(|t| format!("{t} (fork)"));
        // The transcript it copies already holds what the source was told with its first message.
        record.context = None;
        write(db, &id, &record, SessionState::Idle)?;
        let session = SessionService::new(db).get(&id)?.with_context(|| format!("session {id} has no row"))?;
        Ok(Launched { session, warnings: vec![] })
    }
}

/// A `SessionStarter` (what ops' `WorkItemService::start` calls) that launches in this process.
/// Call `start` off the async runtime (a blocking thread): it waits for the launch on `runtime`.
pub struct BlockingLauncher {
    pub agents: Arc<AgentService>,
    pub runtime: tokio::runtime::Handle,
}

impl SessionStarter for BlockingLauncher {
    fn start(&self, request: &StartRequest) -> Result<String> {
        let spec = LaunchSpec { project_id: Some(request.work_item_id.clone()), title: Some(request.title.clone()), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::Project, request.prompt.clone()) };
        let launched = self.runtime.block_on(SessionLauncher::new(&self.agents).launch(spec))?;
        Ok(launched.session.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::sidecar::testing::{fake_sidecar, FakePeer};
    use crate::adapter::AgentAdapter;
    use crate::claude::ClaudeAdapter;
    use crate::launch::testing::FixedProjects;
    use crate::launch::types::LaunchDefaults;
    use crate::profiles::types::ProfileInput;
    use crate::types::{MessageSender, PermissionMode};
    use crate::inspect::types::Effort;
    use serde_json::Value;
    use std::collections::HashMap;

    struct Rig {
        service: Arc<AgentService>,
        peer: FakePeer,
        db: Db,
        dir: tempfile::TempDir,
        /// The project's folders: `main` (where it works) and `docs` (another folder of it).
        main: PathBuf,
        docs: PathBuf,
    }

    /// An agent host whose sidecar answers `start` and `fork` with numbered ids, a project `p1`
    /// working in `main` with `docs` besides, and the reopen hook the app installs.
    fn rig() -> Rig {
        let ids = std::sync::atomic::AtomicUsize::new(0);
        let (sidecar, peer) = fake_sidecar(move |method, _| match method {
            "start" | "fork" => Ok(json!({ "sessionId": format!("s{}", ids.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1) })),
            _ => Ok(json!({ "ok": true })),
        });
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        // The rows the session's row refers to (ops' tables).
        db.conn().unwrap().execute_batch("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('p1', 'manual', 'P', 'open', 'now', 'now'); INSERT INTO workspaces (id, kind, created_at) VALUES ('ws1', 'worktree', 'now');").unwrap();
        let (main, docs) = (dir.path().join("main"), dir.path().join("docs"));
        std::fs::create_dir_all(&main).unwrap();
        std::fs::create_dir_all(&docs).unwrap();
        let place = SessionPlace { cwd: Some(main.to_string_lossy().into()), repo: Some("acme/web".into()), branch: Some("feat/x".into()), workspace_id: Some("ws1".into()), additional_dirs: vec![docs.to_string_lossy().into()], warnings: vec![] };
        let project: Arc<dyn ProjectContext> = Arc::new(FixedProjects { places: HashMap::from([("p1".to_owned(), place.clone())]), workspaces: HashMap::from([("ws1".to_owned(), place)]) });
        let reopen = (db.clone(), project.clone());
        let claude = ClaudeAdapter::new(dir.path().join("projects"), sidecar).with_reopen_params(Arc::new(move |id| reopen_params(&reopen.0, reopen.1.as_ref(), id)));
        let service = Arc::new(AgentService::new(db.clone(), project, Some(Arc::new(claude)), vec![]));
        Rig { service, peer, db, dir, main: main.canonicalize().unwrap(), docs: docs.canonicalize().unwrap() }
    }

    async fn next(peer: &mut FakePeer, method: &str) -> Value {
        loop {
            let request = peer.requests.recv().await.unwrap();
            if request["method"] == method {
                return request["params"].clone();
            }
        }
    }

    /// A transcript the adapter can read the session's folder from, so it can be reopened.
    fn transcript(rig: &Rig, id: &str, cwd: &Path) {
        let folder = rig.dir.path().join("projects").join(cockpit_core::paths::claude_project_slug(cwd));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{id}.jsonl")), format!("{}\n", json!({ "type": "user", "cwd": cwd, "sessionId": id, "message": { "content": "hi" } }))).unwrap();
    }

    #[tokio::test]
    async fn a_project_session_runs_where_the_project_works_and_is_told_about_it() {
        let mut rig = rig();
        let extra = rig.dir.path().join("extra");
        std::fs::create_dir_all(&extra).unwrap();
        let spec = LaunchSpec { project_id: Some("p1".into()), extra_dirs: vec![extra.to_string_lossy().into()], env: [("MINE".to_owned(), "1".to_owned())].into(), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "fix it") };
        let launched = SessionLauncher::new(&rig.service).launch(spec).await.unwrap();
        let start = next(&mut rig.peer, "start").await;
        assert_eq!(start["cwd"], json!(rig.main));
        assert_eq!(start["additionalDirectories"], json!([rig.docs, extra.canonicalize().unwrap()]));
        assert_eq!(start["env"], json!({ "COCKPIT_WORK_ITEM_ID": "p1", "MINE": "1" }));
        assert!(start["context"].as_str().unwrap().starts_with("Project p1. You are in "), "{}", start["context"]);
        // The row has everything at once: project, worktree, repo and branch.
        let row = launched.session;
        assert_eq!((row.work_item_id.as_deref(), row.workspace_id.as_deref(), row.repo.as_deref(), row.branch.as_deref(), row.state), (Some("p1"), Some("ws1"), Some("acme/web"), Some("feat/x"), SessionState::Working));
        let record = store::get(&rig.db, &row.id).unwrap().unwrap();
        assert_eq!((record.env.get("MINE").map(String::as_str), record.project_dirs.len(), record.extra_dirs.len()), (Some("1"), 1, 1));
    }

    #[tokio::test]
    async fn a_session_outside_a_project_is_told_its_repos_setup_notes() {
        let mut rig = rig();
        let spec = LaunchSpec { workspace_id: Some("ws1".into()), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "go") };
        SessionLauncher::new(&rig.service).launch(spec).await.unwrap();
        let start = next(&mut rig.peer, "start").await;
        assert_eq!(start["context"], json!("Notes for acme/web."));
    }

    #[tokio::test]
    async fn the_choice_wins_over_the_profile_which_wins_over_the_users_defaults() {
        let mut rig = rig();
        store::set_defaults(&rig.db, Harness::ClaudeCode, &LaunchDefaults { model: Some("sonnet".into()), permission_mode: Some(PermissionMode::AcceptEdits) }).unwrap();
        let folder = LaunchFolder::Path(rig.main.clone());
        // Nothing chosen and no profile: the user's defaults.
        SessionLauncher::new(&rig.service).launch(LaunchSpec { folder: folder.clone(), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "a") }).await.unwrap();
        let start = next(&mut rig.peer, "start").await;
        assert_eq!((start["model"].as_str(), start["permissionMode"].as_str()), (Some("sonnet"), Some("acceptEdits")));
        // A profile's model and mode beat the defaults; what the composer picked beats the profile.
        let profile = ProfileService::new(&rig.db).create(&ProfileInput { model: Some("haiku".into()), permission_mode: Some(PermissionMode::Plan), effort: Some(Effort::Low), ..ProfileService::new(&rig.db).find("General").unwrap().input }).unwrap();
        SessionLauncher::new(&rig.service).launch(LaunchSpec { folder: folder.clone(), profile_id: Some(profile.id.clone()), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "b") }).await.unwrap();
        let start = next(&mut rig.peer, "start").await;
        assert_eq!((start["model"].as_str(), start["permissionMode"].as_str(), start["effort"].as_str()), (Some("haiku"), Some("plan"), Some("low")));
        SessionLauncher::new(&rig.service).launch(LaunchSpec { folder, profile_id: Some(profile.id), model: Some("opus".into()), effort: Some(Effort::Max), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "c") }).await.unwrap();
        let start = next(&mut rig.peer, "start").await;
        assert_eq!((start["model"].as_str(), start["permissionMode"].as_str(), start["effort"].as_str()), (Some("opus"), Some("plan"), Some("max")));
    }

    #[tokio::test]
    async fn a_reopen_and_a_fork_get_what_the_session_was_started_with_and_what_changed_since() {
        let mut rig = rig();
        let reviewer = ProfileService::new(&rig.db).find("Reviewer").unwrap();
        let spec = LaunchSpec { project_id: Some("p1".into()), profile_id: Some(reviewer.id), connectors_off: vec!["sentry".into()], env: [("MINE".to_owned(), "1".to_owned())].into(), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "review") };
        let id = SessionLauncher::new(&rig.service).launch(spec).await.unwrap().session.id;
        next(&mut rig.peer, "start").await;
        transcript(&rig, &id, &rig.main);
        // Changed since: the mode, a connector paused everywhere.
        rig.service.set_permission_mode(&id, PermissionMode::Plan).await.unwrap();
        crate::connectors::policy::set_paused(&rig.db, "playwright", true).unwrap();

        rig.service.send(&id, "go on", MessageSender::User).await.unwrap();
        let send = next(&mut rig.peer, "send").await;
        assert_eq!((send["cwd"].as_str(), send["permissionMode"].as_str(), send["readOnly"].as_bool()), (rig.main.to_str(), Some("plan"), Some(true)));
        assert_eq!((send["env"]["MINE"].as_str(), send["env"]["COCKPIT_WORK_ITEM_ID"].as_str()), (Some("1"), Some("p1")), "the environment survives a reopen");
        assert_eq!(send["additionalDirectories"], json!([rig.docs]));
        assert_eq!(send["deniedMcpServers"], json!(["sentry", "playwright"]));
        assert!(send["appendSystemPrompt"].as_str().unwrap().contains("reviewing"));
        assert_eq!(send["disallowedTools"], json!(["Edit", "MultiEdit", "Write", "NotebookEdit"]));

        // A fork starts from the same record, now: read-only, the mode as changed, its own connectors.
        let fork = SessionLauncher::new(&rig.service).fork(&id, None).await.unwrap().session;
        let parent: Option<String> = rig.db.conn().unwrap().query_row("SELECT parent_session_id FROM sessions WHERE id = ?1", [&fork.id], |r| r.get(0)).unwrap();
        assert_eq!((parent, fork.work_item_id.as_deref(), fork.state), (Some(id.clone()), Some("p1"), SessionState::Idle));
        let started_by = |id: &str| SessionService::new(&rig.db).get(id).unwrap().unwrap().started_by;
        assert_eq!((started_by(&id), fork.started_by), (Some(StartedBy::User), Some(StartedBy::Fork)), "what started each is on its row");
        transcript(&rig, &fork.id, &rig.main);
        rig.service.send(&fork.id, "and you", MessageSender::User).await.unwrap();
        let send = next(&mut rig.peer, "send").await;
        assert_eq!((send["permissionMode"].as_str(), send["readOnly"].as_bool(), send["env"]["MINE"].as_str()), (Some("plan"), Some(true), Some("1")));
        assert_eq!(send["deniedMcpServers"], json!(["sentry", "playwright"]));
        // A resume of the pause reaches both at their next reopen.
        crate::connectors::policy::set_paused(&rig.db, "playwright", false).unwrap();
        assert_eq!(reopen_params(&rig.db, rig.service.project_handle().as_ref(), &fork.id).unwrap()["deniedMcpServers"], json!(["sentry"]));
    }

    #[tokio::test]
    async fn a_read_only_codex_profile_is_its_sandbox_and_is_not_refused_for_the_edit_tools() {
        let rig = rig();
        let caps = crate::codex::CodexAdapter::new(None).capabilities();
        let second = ProfileService::new(&rig.db).find("Second opinion").unwrap();
        let spec = LaunchSpec { folder: LaunchFolder::Path(rig.main.clone()), profile_id: Some(second.id), ..LaunchSpec::new(Harness::Codex, StartedBy::User, "check this") };
        let record = resolve(&rig.db, rig.service.project_handle().as_ref(), caps, &spec).unwrap().record;
        assert!(record.read_only && record.disallowed_tools.is_empty(), "{record:?}");
        assert!(caps.refuse(Harness::Codex, &record.start_opts()).is_ok());
        // A Claude Code read-only profile still has the edit tools taken away, and Codex is offered no subagents.
        let reviewer = ProfileService::new(&rig.db).find("Reviewer").unwrap();
        let spec = LaunchSpec { folder: LaunchFolder::Path(rig.main.clone()), profile_id: Some(reviewer.id), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "review") };
        assert!(!resolve(&rig.db, rig.service.project_handle().as_ref(), Capabilities::ALL, &spec).unwrap().record.disallowed_tools.is_empty());
        let agents = ProfileService::new(&rig.db).subagents(false).unwrap();
        assert!(caps.refuse(Harness::Codex, &StartOpts { agents: Some(agents), ..Default::default() }).unwrap_err().to_string().contains("subagents"));
    }

    #[tokio::test]
    async fn a_session_that_can_wait_in_the_background_is_told_to_ahead_of_its_profile() {
        let rig = rig();
        let profiles = ProfileService::new(&rig.db);
        let reviewer = profiles.find("Reviewer").unwrap();
        let own = profiles.apply(&reviewer, &mut StartOpts::default()).unwrap().append_system_prompt.unwrap_or_default();
        let spec = LaunchSpec { folder: LaunchFolder::Path(rig.main.clone()), profile_id: Some(reviewer.id), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "review") };
        let append = resolve(&rig.db, rig.service.project_handle().as_ref(), Capabilities::ALL, &spec).unwrap().record.append_system_prompt.unwrap();
        assert!(append.starts_with(WAITING_GUIDANCE) && append.ends_with(own.as_str()), "{append}");
        // No profile: the guidance alone. A harness without background tasks is not told about them.
        let plain = LaunchSpec { folder: LaunchFolder::Path(rig.main.clone()), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "go") };
        assert_eq!(resolve(&rig.db, rig.service.project_handle().as_ref(), Capabilities::ALL, &plain).unwrap().record.append_system_prompt.as_deref(), Some(WAITING_GUIDANCE));
        let codex = crate::codex::CodexAdapter::new(None).capabilities();
        let plain = LaunchSpec { folder: LaunchFolder::Path(rig.main.clone()), ..LaunchSpec::new(Harness::Codex, StartedBy::User, "go") };
        assert_eq!(resolve(&rig.db, rig.service.project_handle().as_ref(), codex, &plain).unwrap().record.append_system_prompt, None);
    }

    #[test]
    fn a_harness_that_cannot_honour_an_option_refuses_the_start() {
        let opts = StartOpts { read_only: true, env: [("A".to_owned(), "1".to_owned())].into(), ..Default::default() };
        let caps = Capabilities { read_only: false, permission_mode: false, tool_lists: false, additional_dirs: false, env: false, effort: false, thinking: false, attachments: false, append_system_prompt: false, subagents: false, background_tasks: false };
        let refused = caps.refuse(Harness::Opencode, &opts).unwrap_err().to_string();
        assert!(refused.contains("read-only") && !refused.contains("environment"), "{refused}");
        assert!(caps.refuse(Harness::Opencode, &StartOpts { env: opts.env.clone(), ..Default::default() }).is_ok(), "the project's ids in the environment are not needed by a harness without one");
        assert!(Capabilities::ALL.refuse(Harness::ClaudeCode, &opts).is_ok());
    }

    #[test]
    fn sessions_from_before_launch_records_get_one_from_what_was_kept() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let conn = db.conn().unwrap();
        SessionService::write_launched(&conn, &LaunchedRow { id: "old", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: "/work", model: Some("opus"), title: None, work_item_id: None, workspace_id: None, repo: None, branch: None, parent_session_id: None, started_by: StartedBy::User }).unwrap();
        let applied = AppliedProfile { append_system_prompt: Some("be brief".into()), read_only: true, ..Default::default() };
        crate::profiles::store::record_session(&conn, "old", "pid", "Reviewer", &applied).unwrap();
        crate::connectors::policy::record_session(&conn, "old", &["sentry".into()], &[]).unwrap();
        assert_eq!(store::backfill(&db).unwrap(), 1);
        let record = store::get(&db, "old").unwrap().unwrap();
        assert_eq!((record.read_only, record.append_system_prompt.as_deref(), record.connectors_off.as_slice(), record.model.as_deref()), (true, Some("be brief"), ["sentry".to_owned()].as_slice(), Some("opus")));
        assert_eq!(store::backfill(&db).unwrap(), 0, "once");
    }
}
