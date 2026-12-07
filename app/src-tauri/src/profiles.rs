//! Agent profiles: named presets a session is started from (cockpit-agents `profiles`).
//! `session_start` takes `profile_id` (see `agents.rs`); the rest of the contract is here.
use crate::commands::{shape, CmdResult};
use cockpit_agents::profiles::types::{Profile, ProfileEntry, ProfileInput, SessionProfile};
use cockpit_agents::profiles::ProfileService;
use cockpit_core::Db;
use tauri::State;

/// Profiles in the user's order, each with the newest session started from it.
#[tauri::command]
pub async fn profiles_list(db: State<'_, Db>) -> CmdResult<Vec<ProfileEntry>> {
    shape(ProfileService::new(&db).list())
}

#[tauri::command]
pub async fn profile_get(db: State<'_, Db>, id: String) -> CmdResult<Profile> {
    shape(ProfileService::new(&db).get(&id))
}

#[tauri::command]
pub async fn profile_create(db: State<'_, Db>, input: ProfileInput) -> CmdResult<Profile> {
    shape(ProfileService::new(&db).create(&input))
}

#[tauri::command]
pub async fn profile_update(db: State<'_, Db>, id: String, input: ProfileInput) -> CmdResult<Profile> {
    shape(ProfileService::new(&db).update(&id, &input))
}

#[tauri::command]
pub async fn profile_duplicate(db: State<'_, Db>, id: String) -> CmdResult<Profile> {
    shape(ProfileService::new(&db).duplicate(&id))
}

#[tauri::command]
pub async fn profile_delete(db: State<'_, Db>, id: String) -> CmdResult<()> {
    shape(ProfileService::new(&db).delete(&id))
}

#[tauri::command]
pub async fn profiles_reorder(db: State<'_, Db>, ids: Vec<String>) -> CmdResult<Vec<Profile>> {
    shape(ProfileService::new(&db).reorder(&ids))
}

/// Adds back the starter profiles the user deleted; the others are left as they are.
#[tauri::command]
pub async fn profiles_restore_defaults(db: State<'_, Db>) -> CmdResult<Vec<Profile>> {
    shape(ProfileService::new(&db).restore_defaults())
}

/// The profile a session was started from, as it was applied; `None` for a session without one.
#[tauri::command]
pub async fn session_profile(db: State<'_, Db>, session_id: String) -> CmdResult<Option<SessionProfile>> {
    shape(ProfileService::new(&db).of_session(&session_id))
}
