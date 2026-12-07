//! App updates from the GitHub release's `latest.json` (tauri.conf.json > plugins.updater), signed with
//! the release key. Checked quietly on launch and every six hours; nothing interrupts. Settings › About
//! shows what was found and installs it on request, then the app restarts as the new version.
//! A dev build never checks: it is not a bundle the updater could replace.
use crate::commands::CmdResult;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Emitted with the whole [`UpdateState`] whenever it changes.
pub const UPDATE_CHANGED: &str = "cockpit://update";
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Checking,
    Downloading,
    Installing,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateState {
    pub current: &'static str,
    /// False in a dev build: updates are neither checked nor installed.
    pub enabled: bool,
    /// The newer version the last check found.
    pub available: Option<String>,
    pub notes: Option<String>,
    pub phase: Phase,
    pub downloaded: u64,
    pub total: Option<u64>,
    /// The last check or install that failed, in plain words.
    pub error: Option<String>,
}

struct Inner {
    state: UpdateState,
    found: Option<Update>,
}

#[derive(Clone)]
pub struct Updates(Arc<Mutex<Inner>>);

impl Updates {
    fn read(&self) -> UpdateState {
        self.0.lock().unwrap().state.clone()
    }

    fn change(&self, app: &AppHandle, f: impl FnOnce(&mut Inner)) {
        let state = {
            let mut inner = self.0.lock().unwrap();
            f(&mut inner);
            inner.state.clone()
        };
        let _ = app.emit(UPDATE_CHANGED, state);
    }
}

pub fn init(app: &tauri::App) {
    let enabled = !cfg!(debug_assertions);
    let state = UpdateState { current: env!("CARGO_PKG_VERSION"), enabled, available: None, notes: None, phase: Phase::Idle, downloaded: 0, total: None, error: None };
    let updates = Updates(Arc::new(Mutex::new(Inner { state, found: None })));
    app.manage(updates.clone());
    if !enabled {
        return;
    }
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        loop {
            check(&handle, &updates).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

async fn check(app: &AppHandle, updates: &Updates) {
    if updates.read().phase != Phase::Idle {
        return;
    }
    updates.change(app, |i| i.state.phase = Phase::Checking);
    let result = match app.updater() {
        Ok(updater) => updater.check().await,
        Err(e) => Err(e),
    };
    updates.change(app, |i| {
        i.state.phase = Phase::Idle;
        match result {
            Ok(found) => {
                i.state.available = found.as_ref().map(|u| u.version.clone());
                i.state.notes = found.as_ref().and_then(|u| u.body.clone()).filter(|b| !b.trim().is_empty());
                i.state.error = None;
                i.found = found;
            }
            Err(e) => i.state.error = Some(plain("Could not check for updates", &e)),
        }
    });
}

fn plain(what: &str, e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error;
    let why = match e {
        Error::Reqwest(_) | Error::Network(_) => "the update server could not be reached".to_string(),
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) => "the download's signature did not match".to_string(),
        Error::ReleaseNotFound => "no release was found".to_string(),
        other => other.to_string(),
    };
    format!("{what}: {why}")
}

#[tauri::command]
pub fn update_state(updates: State<'_, Updates>) -> UpdateState {
    updates.read()
}

/// Checks now, whatever the schedule says. Resolves to the state after the check.
#[tauri::command]
pub async fn update_check(app: AppHandle, updates: State<'_, Updates>) -> CmdResult<UpdateState> {
    let updates = updates.inner().clone();
    if updates.read().enabled {
        check(&app, &updates).await;
    }
    Ok(updates.read())
}

/// Downloads the update the last check found, installs it over the app and restarts.
/// Progress and failure arrive as [`UPDATE_CHANGED`] events; on success this never returns.
#[tauri::command]
pub async fn update_install(app: AppHandle, updates: State<'_, Updates>) -> CmdResult<()> {
    let updates = updates.inner().clone();
    let Some(update) = updates.0.lock().unwrap().found.clone() else { return Err("No update to install".into()) };
    if updates.read().phase != Phase::Idle {
        return Ok(());
    }
    updates.change(&app, |i| {
        i.state.phase = Phase::Downloading;
        i.state.downloaded = 0;
        i.state.total = None;
        i.state.error = None;
    });
    // One event per percent at most: chunks arrive by the thousand.
    let mut shown = 0u64;
    let result = update
        .download_and_install(
            |chunk, total| {
                updates.change_quiet(chunk as u64, total);
                let s = updates.read();
                let step = s.total.map_or(1 << 20, |t| (t / 100).max(1));
                if s.downloaded - shown >= step {
                    shown = s.downloaded;
                    let _ = app.emit(UPDATE_CHANGED, s);
                }
            },
            || updates.change(&app, |i| i.state.phase = Phase::Installing),
        )
        .await;
    match result {
        // From this worker thread, restart asks the event loop to exit (RunEvent::Exit stops the sidecar,
        // lib.rs) and starts the new bundle. Never block on the runtime here: this task runs on it.
        Ok(()) => app.restart(),
        Err(e) => {
            let message = plain("The update could not be installed", &e);
            updates.change(&app, |i| {
                i.state.phase = Phase::Idle;
                i.state.error = Some(message.clone());
            });
            Err(message)
        }
    }
}

impl Updates {
    /// Counts downloaded bytes without an event (the caller decides when to show them).
    fn change_quiet(&self, chunk: u64, total: Option<u64>) {
        let mut inner = self.0.lock().unwrap();
        inner.state.downloaded += chunk;
        inner.state.total = total;
    }
}

#[cfg(test)]
mod tests {
    /// The app once aborted on launch: the updater's rustls feature, unified into every reqwest in the app,
    /// made the first `Client` built (the opencode client, on the main thread) panic for want of a crypto
    /// provider. With the app's features, building clients the way the updater and the agents crate do must work.
    #[test]
    fn http_clients_build_with_the_apps_features() {
        reqwest::Client::builder().user_agent("tauri-updater").build().expect("updater-style client");
        reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(3)).build().expect("opencode-style client");
    }
}
