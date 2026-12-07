//! Connector controls: tools, on/off per level, a session's own connectors, use, memory, preflight,
//! and connector triggers (cockpit-agents `connectors::{policy, usage, memory, live, preflight}`,
//! cockpit-ops `sources` and `workflows::service::connector`). Commands that shell out or run a
//! model check run off the async runtime.
use crate::agents::{session_dir, Agents};
use crate::commands::{shape, CmdResult};
use cockpit_agents::connectors::live::{self, SessionConnector};
use cockpit_agents::connectors::memory::{self, ConnectorMemory, SystemProcs};
use cockpit_agents::connectors::policy::{self, ConnectorPolicy, ConnectorUsers, PolicyTarget, ResolvedConnectors};
use cockpit_agents::connectors::preflight::{self, Preflight, TriggerSource};
use cockpit_agents::connectors::usage::{self, ConnectorTools, ConnectorUsage};
use cockpit_agents::connectors::SystemCli;
use cockpit_agents::inspect::types::SettingChange;
use cockpit_agents::profiles::ProfileService;
use cockpit_core::Db;
use cockpit_ops::config::Config;
use cockpit_ops::sources::{self, SessionSource};
use cockpit_ops::workflows::service::connector::TriggerCheck;
use cockpit_ops::workflows::{CliAgentRunner, WorkflowService};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use tauri::State;

fn dir_of(cwd: Option<String>) -> CmdResult<Option<PathBuf>> {
    match cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(cwd) => Ok(Some(shape(session_dir(Some(cwd)))?)),
        None => Ok(None),
    }
}

async fn blocking<T: Send + 'static>(db: State<'_, Db>, f: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    let db = db.inner().clone();
    let joined = tauri::async_runtime::spawn_blocking(move || f(&db)).await;
    shape(joined.map_err(|e| anyhow::anyhow!("connector task: {e}")).and_then(|r| r))
}

/// A connector's tools as a hosted session last reported them; `null` until one has.
#[tauri::command]
pub fn connector_tools(db: State<'_, Db>, name: String) -> CmdResult<Option<ConnectorTools>> {
    shape(usage::get_tools(&db, &name))
}

/// Pauses (or resumes) one connector everywhere: new and reopened sessions get it in `deniedMcpServers`. Running
/// sessions keep it until they hibernate or restart. Returns the global policy, whose `off` is the paused list.
#[tauri::command]
pub fn connector_pause(db: State<'_, Db>, name: String, paused: bool) -> CmdResult<ConnectorPolicy> {
    shape(policy::set_paused(&db, &name, paused))
}

#[tauri::command]
pub fn connector_policy_get(db: State<'_, Db>, target: PolicyTarget) -> CmdResult<ConnectorPolicy> {
    shape(policy::get(&db, &target))
}

#[tauri::command]
pub fn connector_policy_set(db: State<'_, Db>, target: PolicyTarget, policy: ConnectorPolicy) -> CmdResult<ConnectorPolicy> {
    shape(policy::set(&db, &target, &policy))
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResolveRequest {
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub work_item_id: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub connectors_off: Vec<String>,
}

/// What a session started this way would get, and which level switched off what (one `claude mcp list`).
#[tauri::command]
pub async fn connectors_resolve(db: State<'_, Db>, request: ResolveRequest) -> CmdResult<ResolvedConnectors> {
    let dir = dir_of(request.cwd.clone())?;
    blocking(db, move |db| {
        let profile = request.profile_id.as_deref().map(|id| ProfileService::new(db).get(id)).transpose()?;
        policy::resolve(db, &SystemCli::default(), dir.as_deref(), request.work_item_id.as_deref(), profile.as_ref(), &request.connectors_off)
    })
    .await
}

#[tauri::command]
pub async fn session_connectors(db: State<'_, Db>, agents: State<'_, Agents>, session_id: String) -> CmdResult<Vec<SessionConnector>> {
    shape(live::session_connectors(&agents, &db, &SystemProcs, &session_id).await)
}

/// Open here: at once, and the Claude CLI keeps it for the session's folder. Otherwise: at the next reopen.
#[tauri::command]
pub async fn session_connector_set(db: State<'_, Db>, agents: State<'_, Agents>, session_id: String, name: String, enabled: bool) -> CmdResult<SettingChange> {
    shape(live::session_connector_set(&agents, &db, &session_id, &name, enabled).await)
}

#[tauri::command]
pub async fn session_connector_reconnect(agents: State<'_, Agents>, session_id: String, name: String) -> CmdResult<()> {
    shape(live::session_connector_reconnect(&agents, &session_id, &name).await)
}

#[tauri::command]
pub fn connector_usage(db: State<'_, Db>, name: String, days: Option<u32>) -> CmdResult<ConnectorUsage> {
    shape(usage::usage(&db, &name, days))
}

#[tauri::command]
pub fn connector_users(db: State<'_, Db>, name: String) -> CmdResult<ConnectorUsers> {
    shape(policy::users(&db, &name))
}

/// What started a session (an automation, a GitHub event, a connector item, a parent session); `null` for the owner's own.
#[tauri::command]
pub fn session_source(db: State<'_, Db>, session_id: String) -> CmdResult<Option<SessionSource>> {
    shape(sources::session_source(&db, &session_id))
}

#[tauri::command]
pub fn session_sources(db: State<'_, Db>) -> CmdResult<BTreeMap<String, SessionSource>> {
    shape(sources::session_sources(&db))
}

/// Measured from the process table now (`ps`); a connector never seen running is the 90 MB estimate.
#[tauri::command]
pub async fn connectors_memory(db: State<'_, Db>) -> CmdResult<Vec<ConnectorMemory>> {
    blocking(db, |db| memory::memory(db, &SystemProcs)).await
}

#[tauri::command]
pub async fn connectors_preflight(db: State<'_, Db>, needs: Vec<String>, cwd: Option<String>) -> CmdResult<Preflight> {
    let dir = dir_of(cwd)?;
    blocking(db, move |db| preflight::preflight(db, &SystemCli::default(), &needs, dir.as_deref())).await
}

#[tauri::command]
pub async fn trigger_sources(db: State<'_, Db>, cwd: Option<String>) -> CmdResult<Vec<TriggerSource>> {
    let dir = dir_of(cwd)?;
    blocking(db, move |db| preflight::trigger_sources(db, &SystemCli::default(), dir.as_deref())).await
}

/// Runs one connector check now: a model run on the cheapest model. `dry_run` lists and starts nothing.
#[tauri::command]
pub async fn trigger_check(db: State<'_, Db>, workflow: String, trigger_index: usize, dry_run: bool) -> CmdResult<TriggerCheck> {
    blocking(db, move |db| {
        let runner = CliAgentRunner;
        WorkflowService::new(db, cockpit_core::paths::workflows_dir(), Config::load()?, &runner).trigger_check(&workflow, trigger_index, dry_run)
    })
    .await
}
