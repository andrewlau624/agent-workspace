//! `session_launches` rows (one launch record per session) and the user's launch defaults (`agent_settings`).
use super::types::{LaunchDefaults, LaunchProfile, LaunchRecord};
use crate::profiles::types::ThinkingMode;
use anyhow::{Context, Result};
use cockpit_core::sessions::SessionService;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};

/// Saves the record on `conn` (the launcher's transaction).
pub fn save(conn: &rusqlite::Connection, session_id: &str, record: &LaunchRecord) -> Result<()> {
    conn.execute(
        "INSERT INTO session_launches (session_id, record, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(session_id) DO UPDATE SET record = excluded.record",
        params![session_id, serde_json::to_string(record)?, cockpit_core::now()],
    )?;
    Ok(())
}

pub fn get(db: &Db, session_id: &str) -> Result<Option<LaunchRecord>> {
    let stored: Option<String> = db.conn()?.query_row("SELECT record FROM session_launches WHERE session_id = ?1", [session_id], |r| r.get(0)).optional()?;
    stored.map(|s| serde_json::from_str(&s).with_context(|| format!("the launch record of session {session_id}"))).transpose()
}

fn key(harness: Harness, field: &str) -> String {
    format!("launch.{harness}.{field}")
}

pub fn defaults(db: &Db, harness: Harness) -> Result<LaunchDefaults> {
    let model = crate::profiles::store::setting(db, &key(harness, "model"))?;
    let mode = crate::profiles::store::setting(db, &key(harness, "permission_mode"))?;
    Ok(LaunchDefaults { model, permission_mode: mode.map(|m| m.parse().with_context(|| format!("stored default permission mode {m:?}"))).transpose()? })
}

/// Replaces the harness's defaults; `None` fields go back to the harness's own.
pub fn set_defaults(db: &Db, harness: Harness, defaults: &LaunchDefaults) -> Result<LaunchDefaults> {
    let conn = db.conn()?;
    let model = defaults.model.as_deref().map(str::trim).filter(|m| !m.is_empty());
    for (field, value) in [("model", model.map(str::to_owned)), ("permission_mode", defaults.permission_mode.map(|m| m.to_string()))] {
        match value {
            Some(value) => conn.execute(
                "INSERT INTO agent_settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![key(harness, field), value, cockpit_core::now()],
            )?,
            None => conn.execute("DELETE FROM agent_settings WHERE key = ?1", [key(harness, field)])?,
        };
    }
    self::defaults(db, harness)
}

/// Gives sessions started before launch records existed one, from what was kept of their start then
/// (`session_profiles`, `session_connectors`), so a reopen or fork of them reads the same place as
/// every other. Runs once per database (`init`); one indexed SELECT when there is nothing to do.
pub fn backfill(db: &Db) -> Result<usize> {
    let ids: Vec<String> = {
        let conn = db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id FROM sessions WHERE cwd IS NOT NULL AND id NOT IN (SELECT session_id FROM session_launches)
               AND (id IN (SELECT session_id FROM session_profiles) OR id IN (SELECT session_id FROM session_connectors))",
        )?;
        let ids = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        ids
    };
    for id in &ids {
        let row = SessionService::new(db).get(id)?.with_context(|| format!("no session {id}"))?;
        let profile = crate::profiles::store::session_profile(db, id)?;
        let (connectors_off, tools_off) = crate::connectors::policy::of_session(db, id)?;
        let applied = profile.as_ref().map(|p| p.applied.clone()).unwrap_or_default();
        let record = LaunchRecord {
            harness: row.harness,
            origin: row.origin,
            started_by: row.started_by,
            cwd: row.cwd.clone().context("checked above")?,
            project_id: row.work_item_id.clone(),
            workspace_id: row.workspace_id.clone(),
            repo: row.repo.clone(),
            branch: row.branch.clone(),
            parent_session_id: None,
            title: row.title.clone(),
            profile: profile.as_ref().map(|p| LaunchProfile { id: p.profile_id.clone(), name: p.profile_name.clone() }),
            model: applied.model.clone().or(row.model.clone()),
            permission_mode: applied.permission_mode,
            effort: applied.effort,
            thinking_off: applied.thinking == Some(ThinkingMode::Off),
            read_only: applied.read_only,
            append_system_prompt: applied.append_system_prompt.clone(),
            allowed_tools: applied.allowed_tools.clone(),
            disallowed_tools: applied.disallowed_tools.clone(),
            connectors_off,
            tools_off,
            mcp_servers: None,
            tools: None,
            extra_dirs: vec![],
            project_dirs: vec![],
            env: Default::default(),
            context: None,
        };
        save(&*db.conn()?, id, &record)?;
    }
    Ok(ids.len())
}
