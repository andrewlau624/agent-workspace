//! Tauri commands for the session inspector and for model / permission-mode control.
//! Parse → `AgentService` → shape. No logic here.
use crate::agents::Agents;
use crate::commands::{shape, CmdResult};
use cockpit_agents::inspect::types::{Effort, InspectUpdate, ModelInfo, SessionInspection, SettingChange};
use cockpit_agents::types::PermissionMode;
use cockpit_core::Db;
use futures::StreamExt;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::async_runtime::JoinHandle;
use tauri::ipc::Channel;
use tauri::{Manager, State};

/// Live inspector streams, keyed by the id of the channel they feed. Aborting the task drops the
/// stream, which stops the transcript watch behind it.
#[derive(Default)]
pub struct InspectFollows(Mutex<HashMap<u32, JoinHandle<()>>>);

/// Called once from `lib.rs` setup, after `agents::init`.
pub fn init(app: &mut tauri::App) {
    app.manage(InspectFollows::default());
}

/// What the session loaded, what fills its context, what it spent and which tools it ran.
#[tauri::command]
pub async fn session_inspect(agents: State<'_, Agents>, session_id: String) -> CmdResult<SessionInspection> {
    shape(agents.inspect(&session_id).await)
}

/// The inspection now and after every change, plus usage / init / compaction events of a running
/// turn in between, over `on_update` until `session_inspect_unfollow`.
#[tauri::command]
pub async fn session_inspect_follow(agents: State<'_, Agents>, follows: State<'_, InspectFollows>, session_id: String, on_update: Channel<InspectUpdate>) -> CmdResult<()> {
    let mut updates = shape(agents.inner().inspect_follow(&session_id))?;
    let key = on_update.id();
    let task = tauri::async_runtime::spawn(async move {
        while let Some(update) = updates.next().await {
            if on_update.send(update).is_err() {
                return;
            }
        }
    });
    let mut follows = follows.0.lock().unwrap();
    // A follow that ended by itself (its page went away without unfollowing) leaves nothing behind.
    follows.retain(|_, task| !task.inner().is_finished());
    if let Some(old) = follows.insert(key, task) {
        old.abort();
    }
    Ok(())
}

#[tauri::command]
pub async fn session_inspect_unfollow(follows: State<'_, InspectFollows>, channel_id: u32) -> CmdResult<()> {
    if let Some(task) = follows.0.lock().unwrap().remove(&channel_id) {
        task.abort();
    }
    Ok(())
}

/// The models Claude Code offers this account (see `ModelInfo::source` for where the list came from).
#[tauri::command]
pub async fn models_list(agents: State<'_, Agents>) -> CmdResult<Vec<ModelInfo>> {
    shape(agents.models().await)
}

/// The `provider/model` ids OpenCode offers (e.g. `opencode-go/deepseek-v4.1-flash`); their list prices are kept for the model facts.
#[tauri::command]
pub async fn opencode_models(db: State<'_, Db>) -> CmdResult<Vec<String>> {
    shape(cockpit_agents::routing::ModelFactsService::new(&db).opencode_models().await)
}

/// The models Codex offers this account (`model/list` of the Codex app-server).
#[tauri::command]
pub async fn codex_models(agents: State<'_, Agents>) -> CmdResult<Vec<ModelInfo>> {
    shape(agents.codex_models().await)
}

#[tauri::command]
pub async fn session_set_model(agents: State<'_, Agents>, session_id: String, model: String) -> CmdResult<SettingChange> {
    shape(agents.set_model(&session_id, &model).await)
}

#[tauri::command]
pub async fn session_set_permission_mode(agents: State<'_, Agents>, session_id: String, mode: PermissionMode) -> CmdResult<SettingChange> {
    shape(agents.set_permission_mode(&session_id, mode).await)
}

#[tauri::command]
pub async fn session_set_effort(agents: State<'_, Agents>, session_id: String, effort: Effort) -> CmdResult<SettingChange> {
    shape(agents.set_effort(&session_id, effort).await)
}
