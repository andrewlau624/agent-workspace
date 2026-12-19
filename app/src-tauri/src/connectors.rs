//! Connectors: the user's MCP servers through the Claude CLI, GitHub through `gh` (cockpit-agents
//! `connectors`). Every command shells out, so each runs off the async runtime. Nothing here reads
//! or writes a config file; add and remove run only when their command is called.
use crate::agents::{session_dir, Agents};
use crate::commands::{shape, CmdResult};
use cockpit_agents::connectors::signin::{ConnectorSignIn, SignInService, SignInState, SIGN_IN_TIMEOUT};
use cockpit_agents::connectors::types::{AddConnector, CatalogStatus, ConnectorChange, ConnectorDetail, ConnectorHealth, ConnectorList, ConnectorScope, GithubConnector};
use cockpit_agents::connectors::service::{catalog_connector, load_cache, save_cache};
use cockpit_agents::connectors::{ConnectorService, SystemCli};
use cockpit_core::Db;
use cockpit_ops::project_sources::{LinearConnector, LinearConnectorState, LinearReadiness};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::State;

async fn blocking<T: Send + 'static>(db: State<'_, Db>, cwd: Option<String>, f: impl FnOnce(&ConnectorService, Option<&std::path::Path>) -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    let db = db.inner().clone();
    // `~` is expanded the way the new-session dialog does it; no folder = the user's own servers.
    let dir: Option<PathBuf> = match cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(cwd) => Some(shape(session_dir(Some(cwd)))?),
        None => None,
    };
    let joined = tauri::async_runtime::spawn_blocking(move || {
        let cli = SystemCli::default();
        f(&ConnectorService::new(&db, &cli), dir.as_deref())
    })
    .await;
    shape(joined.map_err(|e| anyhow::anyhow!("connector task: {e}")).and_then(|r| r))
}

/// `claude mcp list` from `cwd` (a project folder; `None` = the user's own servers), with health,
/// plus GitHub. `scopes` adds each server's scope at the price of one more CLI call per server.
#[tauri::command]
pub async fn connectors_list(db: State<'_, Db>, cwd: Option<String>, scopes: Option<bool>) -> CmdResult<ConnectorList> {
    blocking(db, cwd, move |svc, dir| {
        let list = svc.list(dir, scopes.unwrap_or(true))?;
        // The user's own servers are kept for the next start's first frame (`connectors_cached`).
        if dir.is_none() {
            if let Err(e) = save_cache(&cache_path(), &list) {
                eprintln!("agent-cockpit: could not keep the connector list: {e:#}");
            }
        }
        Ok(list)
    })
    .await
}

pub(crate) fn cache_path() -> PathBuf {
    cockpit_core::paths::home().join("connectors.json")
}

/// The user's own servers as the last `connectors_list` found them (a file read, no CLI); `null` before the first list.
#[tauri::command]
pub fn connectors_cached(db: State<'_, Db>) -> CmdResult<Option<ConnectorList>> {
    load_cache(&cache_path()).map_err(|e| {
        db.log_error("connectors.cache", &format!("{e:#}"));
        format!("{e:#}")
    })
}

#[tauri::command]
pub async fn connector_get(db: State<'_, Db>, name: String, cwd: Option<String>) -> CmdResult<ConnectorDetail> {
    blocking(db, cwd, move |svc, dir| svc.get(&name, dir)).await
}

/// The well-known connectors, each marked when the user has it (one `claude mcp list` and one `gh auth status`).
#[tauri::command]
pub async fn connectors_catalog(db: State<'_, Db>, cwd: Option<String>) -> CmdResult<Vec<CatalogStatus>> {
    blocking(db, cwd, |svc, dir| {
        let list = svc.list(dir, false)?;
        Ok(svc.catalog(&list.connectors, &list.github))
    })
    .await
}

/// Runs `claude mcp add`. Project scope unless `request.scope` says otherwise; project and local scope need `cwd`.
#[tauri::command]
pub async fn connector_add(db: State<'_, Db>, request: AddConnector, cwd: Option<String>) -> CmdResult<ConnectorChange> {
    blocking(db, cwd, move |svc, dir| svc.add(&request, dir)).await
}

/// Adds a catalogue connector under its id.
#[tauri::command]
pub async fn connector_add_known(db: State<'_, Db>, id: String, scope: Option<ConnectorScope>, cwd: Option<String>) -> CmdResult<ConnectorChange> {
    blocking(db, cwd, move |svc, dir| svc.add_from_catalog(&id, scope, dir)).await
}

/// Runs `claude mcp remove`. Without a scope the CLI removes it from whichever scope has it.
#[tauri::command]
pub async fn connector_remove(db: State<'_, Db>, name: String, scope: Option<ConnectorScope>, cwd: Option<String>) -> CmdResult<ConnectorChange> {
    blocking(db, cwd, move |svc, dir| svc.remove(&name, scope, dir)).await
}

/// `gh auth status` as the GitHub connector.
#[tauri::command]
pub async fn connector_github(db: State<'_, Db>) -> CmdResult<GithubConnector> {
    blocking(db, None, |svc, _| Ok(svc.github())).await
}

/// Signs `name` in from the app: `claude mcp login` runs in the background (the browser opens; up to
/// `SIGN_IN_TIMEOUT`), then the live sessions waiting on it reconnect it. Answers at once with the running job; the app
/// polls `connector_sign_in_status`. Refused while a sign-in to the same connector is under way.
#[tauri::command]
pub async fn connector_sign_in(db: State<'_, Db>, agents: State<'_, Agents>, jobs: State<'_, Arc<SignInService>>, name: String, cwd: Option<String>) -> CmdResult<ConnectorSignIn> {
    let dir: Option<PathBuf> = match cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(cwd) => Some(shape(session_dir(Some(cwd)))?),
        None => None,
    };
    let job = shape(jobs.begin(&name))?;
    let (db, agents, jobs) = (db.inner().clone(), agents.inner().clone(), jobs.inner().clone());
    tauri::async_runtime::spawn(async move {
        let login = {
            let (db, jobs, name) = (db.clone(), jobs.clone(), name.clone());
            tauri::async_runtime::spawn_blocking(move || jobs.login(&db, &SystemCli { timeout: SIGN_IN_TIMEOUT }, &name, dir.as_deref())).await
        };
        match login {
            Ok(Ok(SignInState::SignedIn)) => {
                if let Err(e) = jobs.reconnect(&agents, &name).await {
                    db.log_error("app.connectors.sign_in", &format!("reconnecting {name} after signing in: {e:#}"));
                }
                // The kept list (the attention feed's and Settings' first frame) still says "needs sign-in": read it again.
                let listing = db.clone();
                let listed = tauri::async_runtime::spawn_blocking(move || {
                    let cli = SystemCli::default();
                    save_cache(&cache_path(), &ConnectorService::new(&listing, &cli).list(None, false)?)
                })
                .await;
                match listed {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => db.log_error("app.connectors.sign_in", &format!("listing connectors after signing in to {name}: {e:#}")),
                    Err(e) => db.log_error("app.connectors.sign_in", &format!("listing connectors after signing in to {name}: the task stopped: {e}")),
                }
            }
            Ok(Ok(SignInState::Failed | SignInState::TimedOut)) => {}
            Ok(Ok(SignInState::Running)) => db.log_error("app.connectors.sign_in", &format!("signing in to {name} ended still marked running")),
            Ok(Err(e)) => db.log_error("app.connectors.sign_in", &format!("signing in to {name}: {e:#}")),
            Err(e) => db.log_error("app.connectors.sign_in", &format!("signing in to {name}: the task stopped: {e}")),
        }
    });
    Ok(job)
}

/// The last sign-in of `name` in this app run (`null`: none was started).
#[tauri::command]
pub fn connector_sign_in_status(jobs: State<'_, Arc<SignInService>>, name: String) -> Option<ConnectorSignIn> {
    jobs.get(&name)
}

/// The Linear connector as the last `connectors_list` found it (the cache file, no CLI call), for the Linear reads of
/// `cockpit_ops::project_sources`.
pub(crate) struct CachedLinear<'a>(pub &'a Db);

impl LinearConnector for CachedLinear<'_> {
    fn readiness(&self) -> LinearReadiness {
        // A cache that cannot be read is logged and answers "not checked", never "ready".
        let list = load_cache(&cache_path()).unwrap_or_else(|e| {
            self.0.log_error("connectors.cache", &format!("{e:#}"));
            None
        });
        let Some(list) = list else { return LinearReadiness { state: LinearConnectorState::Unchecked, connector: None } };
        let Some(found) = catalog_connector(&list, "linear") else { return LinearReadiness { state: LinearConnectorState::Missing, connector: None } };
        let state = match found.health {
            ConnectorHealth::Connected => LinearConnectorState::Ready,
            ConnectorHealth::NeedsAuth => LinearConnectorState::NeedsAuth,
            ConnectorHealth::Failed => LinearConnectorState::Failed,
            ConnectorHealth::Pending | ConnectorHealth::NotChecked | ConnectorHealth::Disabled | ConnectorHealth::Unknown => LinearConnectorState::Unchecked,
        };
        LinearReadiness { state, connector: Some(found.name.clone()) }
    }
}
