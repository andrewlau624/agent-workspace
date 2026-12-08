//! Rows of `agent_profiles`, `session_profiles` and `agent_settings`.
use super::types::{AppliedProfile, Avatar, Profile, ProfileInput, ProfileLastSession, SessionProfile};
use anyhow::{Context, Result};
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

const COLS: &str = "id, builtin_key, name, avatar_emoji, avatar_color, description, prompt_append, harness, model, effort, thinking, permission_mode, allowed_tools, disallowed_tools, mcp_servers, skills, folder, position, created_at, updated_at, read_only, subagent";

fn list_of(text: String) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str(&text).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

fn from_row(r: &Row) -> rusqlite::Result<Profile> {
    let servers: Option<String> = r.get(14)?;
    Ok(Profile {
        id: r.get(0)?,
        builtin_key: r.get(1)?,
        input: ProfileInput {
            name: r.get(2)?,
            avatar: Avatar { emoji: r.get(3)?, color: r.get(4)? },
            description: r.get(5)?,
            prompt_append: r.get(6)?,
            harness: r.get(7)?,
            model: r.get(8)?,
            effort: r.get(9)?,
            thinking: r.get(10)?,
            permission_mode: r.get(11)?,
            allowed_tools: list_of(r.get(12)?)?,
            disallowed_tools: list_of(r.get(13)?)?,
            mcp_servers: servers.map(list_of).transpose()?,
            skills: list_of(r.get(15)?)?,
            folder: r.get(16)?,
            read_only: r.get(20)?,
            subagent: r.get(21)?,
        },
        position: r.get(17)?,
        created_at: r.get(18)?,
        updated_at: r.get(19)?,
    })
}

pub fn list(db: &Db) -> Result<Vec<Profile>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM agent_profiles ORDER BY position, created_at, id"))?;
    let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn get(db: &Db, id: &str) -> Result<Option<Profile>> {
    Ok(db.conn()?.query_row(&format!("SELECT {COLS} FROM agent_profiles WHERE id = ?1"), [id], from_row).optional()?)
}

/// By id, else by name without regard to case (the first in list order).
pub fn find(db: &Db, id_or_name: &str) -> Result<Option<Profile>> {
    if let Some(profile) = get(db, id_or_name)? {
        return Ok(Some(profile));
    }
    Ok(db.conn()?.query_row(&format!("SELECT {COLS} FROM agent_profiles WHERE lower(name) = lower(?1) ORDER BY position, created_at, id LIMIT 1"), [id_or_name.trim()], from_row).optional()?)
}

pub fn insert(db: &Db, id: &str, builtin_key: Option<&str>, p: &ProfileInput, position: i64) -> Result<()> {
    let now = cockpit_core::now();
    db.conn()?.execute(
        &format!("INSERT INTO agent_profiles ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?19, ?20, ?21)"),
        params![
            id, builtin_key, p.name, p.avatar.emoji, p.avatar.color, p.description, p.prompt_append, p.harness, p.model, p.effort, p.thinking, p.permission_mode,
            serde_json::to_string(&p.allowed_tools)?, serde_json::to_string(&p.disallowed_tools)?, p.mcp_servers.as_ref().map(serde_json::to_string).transpose()?,
            serde_json::to_string(&p.skills)?, p.folder, position, now, p.read_only, p.subagent
        ],
    )?;
    Ok(())
}

pub fn update(db: &Db, id: &str, p: &ProfileInput) -> Result<()> {
    let n = db.conn()?.execute(
        "UPDATE agent_profiles SET name = ?2, avatar_emoji = ?3, avatar_color = ?4, description = ?5, prompt_append = ?6, harness = ?7, model = ?8, effort = ?9,
           thinking = ?10, permission_mode = ?11, allowed_tools = ?12, disallowed_tools = ?13, mcp_servers = ?14, skills = ?15, folder = ?16, updated_at = ?17, read_only = ?18, subagent = ?19, edited = 1 WHERE id = ?1",
        params![
            id, p.name, p.avatar.emoji, p.avatar.color, p.description, p.prompt_append, p.harness, p.model, p.effort, p.thinking, p.permission_mode,
            serde_json::to_string(&p.allowed_tools)?, serde_json::to_string(&p.disallowed_tools)?, p.mcp_servers.as_ref().map(serde_json::to_string).transpose()?,
            serde_json::to_string(&p.skills)?, p.folder, cockpit_core::now(), p.read_only, p.subagent
        ],
    )?;
    anyhow::ensure!(n == 1, "no profile {id}");
    Ok(())
}

/// Whether the user never edited the profile since it was added (`update` marks it; `refresh` does not).
pub fn unedited(db: &Db, id: &str) -> Result<bool> {
    Ok(!db.conn()?.query_row("SELECT edited FROM agent_profiles WHERE id = ?1", [id], |r| r.get::<_, bool>(0))?)
}

/// Replaces a starter the user never edited with its newer definition, and keeps it counted as unedited.
pub fn refresh(db: &Db, id: &str, p: &ProfileInput) -> Result<()> {
    update(db, id, p)?;
    db.conn()?.execute("UPDATE agent_profiles SET edited = 0 WHERE id = ?1", [id])?;
    Ok(())
}

pub fn delete(db: &Db, id: &str) -> Result<()> {
    let n = db.conn()?.execute("DELETE FROM agent_profiles WHERE id = ?1", [id])?;
    anyhow::ensure!(n == 1, "no profile {id}");
    Ok(())
}

pub fn next_position(db: &Db) -> Result<i64> {
    Ok(db.conn()?.query_row("SELECT COALESCE(MAX(position), -1) + 1 FROM agent_profiles", [], |r| r.get(0))?)
}

/// Positions follow `ids`; profiles not named keep their order after the named ones.
pub fn reorder(db: &Db, ids: &[String]) -> Result<()> {
    let rest: Vec<String> = list(db)?.into_iter().map(|p| p.id).filter(|id| !ids.contains(id)).collect();
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    for (position, id) in ids.iter().chain(&rest).enumerate() {
        let n = tx.execute("UPDATE agent_profiles SET position = ?2 WHERE id = ?1", params![id, position as i64])?;
        anyhow::ensure!(n == 1, "no profile {id}");
    }
    tx.commit()?;
    Ok(())
}

/// Moves every profile from `position` on one place down, to make room at `position`.
pub fn open_slot(db: &Db, position: i64) -> Result<()> {
    db.conn()?.execute("UPDATE agent_profiles SET position = position + 1 WHERE position >= ?1", [position])?;
    Ok(())
}

pub fn last_session(db: &Db, profile_id: &str) -> Result<(Option<ProfileLastSession>, i64)> {
    let conn = db.conn()?;
    const FROM: &str = "FROM session_profiles sp JOIN sessions s ON s.id = sp.session_id WHERE sp.profile_id = ?1 AND s.archived_at IS NULL";
    let count: i64 = conn.query_row(&format!("SELECT COUNT(*) {FROM}"), [profile_id], |r| r.get(0))?;
    let last = conn
        .query_row(&format!("SELECT s.id, s.state, COALESCE(s.title, s.harness_title, s.first_prompt), s.summary, s.updated_at {FROM} ORDER BY s.updated_at DESC, s.id LIMIT 1"), [profile_id], |r| {
            Ok(ProfileLastSession { session_id: r.get(0)?, state: r.get(1)?, title: r.get(2)?, line: r.get(3)?, updated_at: r.get(4)? })
        })
        .optional()?;
    Ok((last, count))
}

pub fn record_session(conn: &rusqlite::Connection, session_id: &str, profile_id: &str, profile_name: &str, applied: &AppliedProfile) -> Result<()> {
    conn.execute(
        "INSERT INTO session_profiles (session_id, profile_id, profile_name, applied, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(session_id) DO UPDATE SET profile_id = excluded.profile_id, profile_name = excluded.profile_name, applied = excluded.applied",
        params![session_id, profile_id, profile_name, serde_json::to_string(applied)?, cockpit_core::now()],
    )?;
    Ok(())
}

pub fn session_profile(db: &Db, session_id: &str) -> Result<Option<SessionProfile>> {
    let row: Option<(String, String, String, String)> = db
        .conn()?
        .query_row("SELECT profile_id, profile_name, applied, created_at FROM session_profiles WHERE session_id = ?1", [session_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    row.map(|(profile_id, profile_name, applied, created_at)| {
        Ok(SessionProfile { session_id: session_id.to_owned(), profile_id, profile_name, applied: serde_json::from_str(&applied).context("stored applied profile")?, created_at })
    })
    .transpose()
}

pub fn setting(db: &Db, key: &str) -> Result<Option<String>> {
    Ok(db.conn()?.query_row("SELECT value FROM agent_settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
}

pub fn set_setting(db: &Db, key: &str, value: &str) -> Result<()> {
    db.conn()?.execute(
        "INSERT INTO agent_settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, cockpit_core::now()],
    )?;
    Ok(())
}

/// The MCP server names the Claude CLI last listed (written by the connectors service).
pub fn connector_names(db: &Db) -> Result<Vec<String>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT name FROM connector_names ORDER BY name")?;
    let rows = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
