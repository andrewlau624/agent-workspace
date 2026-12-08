//! Which connectors a session starts with. Levels, most specific first: this session, its agent
//! profile, its project, everywhere. A connector reaches a session only if no level switches it
//! off. Off means not started: the session is given `deniedMcpServers` for it (measured in spike
//! B0: the server process is never spawned and nothing is written to the CLI's own state).
use super::service::{CliRunner, ConnectorService};
use super::types::*;
use crate::profiles::service::mcp_tool_prefix;
use crate::profiles::types::Profile;
use anyhow::{Context, Result};
use cockpit_core::text_enum;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use strum::{Display, EnumString};

/// The cockpit's own MCP server: no level can switch it off.
pub const COCKPIT_SERVER: &str = "cockpit";
/// What a local connector is assumed to cost per session until one copy has been measured.
pub const ESTIMATED_MB: f64 = 90.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PolicyTarget {
    Global,
    Project { work_item_id: String },
    Profile { profile_id: String },
}

impl PolicyTarget {
    fn key(&self) -> (&'static str, &str) {
        match self {
            PolicyTarget::Global => ("global", ""),
            PolicyTarget::Project { work_item_id } => ("project", work_item_id),
            PolicyTarget::Profile { profile_id } => ("profile", profile_id),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConnectorPolicy {
    /// Connector names not started.
    #[serde(default)]
    pub off: Vec<String>,
    /// Connector name → tool names removed (the connector itself stays on).
    #[serde(default)]
    pub tools_off: BTreeMap<String, Vec<String>>,
}

text_enum!(OffBy { Session, Profile, Project, Global });
text_enum!(
    /// `Cli`: GitHub through gh. `Remote`: an http or sse server, no local process. `Local`: a stdio server, one process per session.
    ConnectorKind { Cli, Remote, Local }
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedConnector {
    pub name: String,
    pub catalog_id: Option<String>,
    pub kind: ConnectorKind,
    pub on: bool,
    pub off_by: Option<OffBy>,
    pub health: ConnectorHealth,
    pub per_session_mb: Option<f64>,
    /// `per_session_mb` is the 90 MB assumption, not a measurement.
    pub estimated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedConnectors {
    pub items: Vec<ResolvedConnector>,
    /// What the local connectors that are on add to each session.
    pub local_mb_per_session: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorUsers {
    pub projects: Vec<ProjectUse>,
    pub profiles: Vec<ProfileUse>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectUse {
    pub work_item_id: String,
    pub name: String,
    pub on: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileUse {
    pub profile_id: String,
    pub name: String,
    pub on: bool,
}

/// What a session is started without, and which level decided each.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    pub off: Vec<String>,
    /// Full tool names (`mcp__linear__save_issue`).
    pub tools_off: Vec<String>,
    pub by: BTreeMap<String, OffBy>,
}

impl Selection {
    /// What is off for this session's own reasons (not a global pause). This is what a session remembers: a pause is
    /// read again at each reopen, so resuming a connector reaches sessions started while it was paused.
    pub fn own_off(&self) -> Vec<String> {
        self.off.iter().filter(|n| self.by.get(*n) != Some(&OffBy::Global)).cloned().collect()
    }
}

/// `own` (what a session remembers) plus what is paused now, once each.
pub fn with_paused(db: &Db, own: &[String]) -> Result<Vec<String>> {
    let mut out = own.to_vec();
    for name in paused(db)? {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    Ok(out)
}

fn clean(policy: &ConnectorPolicy) -> ConnectorPolicy {
    let names = |list: &[String]| {
        let mut out: Vec<String> = Vec::new();
        for name in list.iter().map(|n| n.trim()).filter(|n| !n.is_empty() && *n != COCKPIT_SERVER) {
            if !out.iter().any(|o| o == name) {
                out.push(name.to_owned());
            }
        }
        out
    };
    ConnectorPolicy { off: names(&policy.off), tools_off: policy.tools_off.iter().filter(|(k, v)| !k.trim().is_empty() && !v.is_empty()).map(|(k, v)| (k.trim().to_owned(), names(v))).collect() }
}

pub fn get(db: &Db, target: &PolicyTarget) -> Result<ConnectorPolicy> {
    let (kind, id) = target.key();
    let stored: Option<String> = db.conn()?.query_row("SELECT policy FROM connector_policy WHERE kind = ?1 AND target_id = ?2", params![kind, id], |r| r.get(0)).optional()?;
    stored.map(|s| serde_json::from_str(&s).context("stored connector policy")).transpose().map(Option::unwrap_or_default)
}

/// Replaces the level's policy. The cockpit's own connector is dropped from it.
pub fn set(db: &Db, target: &PolicyTarget, policy: &ConnectorPolicy) -> Result<ConnectorPolicy> {
    let (kind, id) = target.key();
    let policy = clean(policy);
    db.conn()?.execute(
        "INSERT INTO connector_policy (kind, target_id, policy, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(kind, target_id) DO UPDATE SET policy = excluded.policy, updated_at = excluded.updated_at",
        params![kind, id, serde_json::to_string(&policy)?, cockpit_core::now()],
    )?;
    Ok(policy)
}

/// The connectors paused everywhere (the global level's `off`): no new or reopened session starts them.
pub fn paused(db: &Db) -> Result<Vec<String>> {
    Ok(get(db, &PolicyTarget::Global)?.off)
}

/// Pauses or resumes one connector everywhere. Only the app's own database changes: sessions get the name in
/// `deniedMcpServers` when they start or reopen (spike B0), and the CLI's own state is left alone.
pub fn set_paused(db: &Db, name: &str, pause: bool) -> Result<ConnectorPolicy> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "no connector named");
    anyhow::ensure!(name != COCKPIT_SERVER || !pause, "Agent Cockpit's own connector cannot be paused");
    let mut policy = get(db, &PolicyTarget::Global)?;
    policy.off.retain(|n| n != name);
    if pause {
        policy.off.push(name.to_owned());
    }
    set(db, &PolicyTarget::Global, &policy)
}

/// Every connector name the CLI last listed, with its transport.
pub fn known(db: &Db) -> Result<Vec<(String, String, ConnectorTransport)>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT name, target, transport FROM connector_names ORDER BY name")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    // A name remembered before targets were kept has none until the next list; a claude.ai connector is remote whatever the row says.
    Ok(rows.into_iter().map(|(name, target, transport)| if target.is_empty() && name.starts_with("claude.ai ") { (name, target, ConnectorTransport::Http) } else { (name, target, transport) }).collect())
}

/// Resolves the levels for one session start. `session_off` is the composer's "not this time" list.
pub fn selection(db: &Db, work_item_id: Option<&str>, profile: Option<&Profile>, session_off: &[String]) -> Result<Selection> {
    let mut levels: Vec<(OffBy, ConnectorPolicy)> = vec![(OffBy::Session, ConnectorPolicy { off: session_off.to_vec(), ..Default::default() })];
    if let Some(profile) = profile {
        let mut policy = get(db, &PolicyTarget::Profile { profile_id: profile.id.clone() })?;
        // The profile's "only these" list switches every other known connector off.
        if let Some(only) = &profile.input.mcp_servers {
            policy.off.extend(known(db)?.into_iter().map(|k| k.0).filter(|name| !only.contains(name)));
        }
        levels.push((OffBy::Profile, policy));
    }
    if let Some(item) = work_item_id {
        levels.push((OffBy::Project, get(db, &PolicyTarget::Project { work_item_id: item.to_owned() })?));
    }
    levels.push((OffBy::Global, get(db, &PolicyTarget::Global)?));
    let mut out = Selection::default();
    for (by, policy) in levels {
        let policy = clean(&policy);
        for name in policy.off {
            if !out.off.contains(&name) {
                out.by.insert(name.clone(), by);
                out.off.push(name);
            }
        }
        for (server, tools) in policy.tools_off {
            for tool in tools {
                let full = format!("{}__{tool}", mcp_tool_prefix(&server));
                if !out.tools_off.contains(&full) {
                    out.tools_off.push(full);
                }
            }
        }
    }
    Ok(out)
}

/// Remembers what a session was started without, so a reopen starts it the same way.
pub fn record_session(conn: &rusqlite::Connection, session_id: &str, off: &[String], tools_off: &[String]) -> Result<()> {
    conn.execute(
        "INSERT INTO session_connectors (session_id, off, tools_off, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(session_id) DO UPDATE SET off = excluded.off, tools_off = excluded.tools_off, updated_at = excluded.updated_at",
        params![session_id, serde_json::to_string(off)?, serde_json::to_string(tools_off)?, cockpit_core::now()],
    )?;
    Ok(())
}

/// `(connectors off, tools off)` for a session; empty for one that started with everything.
pub fn of_session(db: &Db, session_id: &str) -> Result<(Vec<String>, Vec<String>)> {
    let row: Option<(String, String)> = db.conn()?.query_row("SELECT off, tools_off FROM session_connectors WHERE session_id = ?1", [session_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(match row {
        Some((off, tools)) => (serde_json::from_str(&off).unwrap_or_default(), serde_json::from_str(&tools).unwrap_or_default()),
        None => Default::default(),
    })
}

pub fn kind_of(transport: ConnectorTransport) -> ConnectorKind {
    if transport == ConnectorTransport::Stdio { ConnectorKind::Local } else { ConnectorKind::Remote }
}

/// `(MB per session, estimated)` for a local connector: its last measurement, else the assumption.
pub fn cost(db: &Db, name: &str) -> Result<(f64, bool)> {
    let measured: Option<f64> = db.conn()?.query_row("SELECT per_session_mb FROM connector_memory WHERE name = ?1", [name], |r| r.get(0)).optional()?;
    Ok(measured.map_or((ESTIMATED_MB, true), |mb| (mb, false)))
}

/// What a session started in `cwd` for this project and profile would get, and why not.
/// One `claude mcp list` (seconds); GitHub is listed first and is never off.
pub fn resolve(db: &Db, cli: &dyn CliRunner, cwd: Option<&Path>, work_item_id: Option<&str>, profile: Option<&Profile>, session_off: &[String]) -> Result<ResolvedConnectors> {
    let list = ConnectorService::new(db, cli).list(cwd, false)?;
    let chosen = selection(db, work_item_id, profile, session_off)?;
    let mut items = vec![ResolvedConnector { name: "github".into(), catalog_id: Some("github".into()), kind: ConnectorKind::Cli, on: true, off_by: None, health: if list.github.authenticated { ConnectorHealth::Connected } else { ConnectorHealth::NeedsAuth }, per_session_mb: None, estimated: false }];
    let mut total = 0.0;
    for c in list.connectors {
        let kind = kind_of(c.transport);
        let off_by = chosen.by.get(&c.name).copied();
        let (per_session_mb, estimated) = match kind {
            ConnectorKind::Local => {
                let (mb, estimated) = cost(db, &c.name)?;
                (Some(mb), estimated)
            }
            _ => (None, false),
        };
        if off_by.is_none() {
            total += per_session_mb.unwrap_or(0.0);
        }
        items.push(ResolvedConnector { name: c.name, catalog_id: c.catalog_id, kind, on: off_by.is_none(), off_by, health: c.health, per_session_mb, estimated });
    }
    Ok(ResolvedConnectors { items, local_mb_per_session: (total * 10.0).round() / 10.0 })
}

/// The projects and profiles, each with whether this connector is on there.
pub fn users(db: &Db, name: &str) -> Result<ConnectorUsers> {
    let projects: Vec<(String, String)> = {
        let conn = db.conn()?;
        let mut stmt = conn.prepare("SELECT id, title FROM work_items WHERE archived_at IS NULL ORDER BY updated_at DESC, id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let global_off = get(db, &PolicyTarget::Global)?.off.iter().any(|n| n == name);
    let mut out = ConnectorUsers { projects: vec![], profiles: vec![] };
    for (work_item_id, title) in projects {
        let off = get(db, &PolicyTarget::Project { work_item_id: work_item_id.clone() })?.off.iter().any(|n| n == name);
        out.projects.push(ProjectUse { work_item_id, name: title, on: !off && !global_off });
    }
    for profile in crate::profiles::store::list(db)? {
        let listed = profile.input.mcp_servers.as_ref().is_none_or(|only| only.iter().any(|n| n == name));
        let off = get(db, &PolicyTarget::Profile { profile_id: profile.id.clone() })?.off.iter().any(|n| n == name);
        out.profiles.push(ProfileUse { profile_id: profile.id, name: profile.input.name, on: listed && !off && !global_off });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::ProfileService;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        for (name, transport) in [("linear", "http"), ("playwright", "stdio"), ("sentry", "http"), ("cockpit", "stdio")] {
            db.conn().unwrap().execute("INSERT INTO connector_names (name, seen_at, target, transport) VALUES (?1, 'now', '', ?2)", [name, transport]).unwrap();
        }
        (dir, db)
    }

    #[test]
    fn the_most_specific_level_that_says_off_is_named_and_the_cockpit_stays() {
        let (_dir, db) = db();
        let project = PolicyTarget::Project { work_item_id: "p1".into() };
        assert_eq!(get(&db, &project).unwrap(), ConnectorPolicy::default());
        let stored = set(&db, &project, &ConnectorPolicy { off: vec!["playwright".into(), "cockpit".into(), " playwright ".into()], tools_off: [("linear".to_owned(), vec!["save_issue".to_owned()])].into() }).unwrap();
        assert_eq!(stored.off, ["playwright"], "the cockpit's own connector cannot be switched off");
        set(&db, &PolicyTarget::Global, &ConnectorPolicy { off: vec!["sentry".into(), "playwright".into()], ..Default::default() }).unwrap();
        let profiles = ProfileService::new(&db);
        let reviewer = profiles.find("Reviewer").unwrap();
        let only_linear = profiles.update(&reviewer.id, &crate::profiles::types::ProfileInput { mcp_servers: Some(vec!["linear".into(), "sentry".into()]), ..reviewer.input.clone() }).unwrap();

        let plain = selection(&db, None, None, &[]).unwrap();
        assert_eq!((plain.off.clone(), plain.by["sentry"]), (vec!["sentry".to_owned(), "playwright".to_owned()], OffBy::Global));
        let in_project = selection(&db, Some("p1"), Some(&only_linear), &["linear".into()]).unwrap();
        assert_eq!(in_project.off, ["linear", "playwright", "sentry"]);
        assert_eq!((in_project.by["linear"], in_project.by["playwright"], in_project.by["sentry"]), (OffBy::Session, OffBy::Profile, OffBy::Global));
        assert_eq!(in_project.tools_off, ["mcp__linear__save_issue"]);
        assert!(!in_project.off.contains(&"cockpit".to_owned()));

        record_session(&db.conn().unwrap(), "s1", &in_project.off, &in_project.tools_off).unwrap();
        assert_eq!(of_session(&db, "s1").unwrap(), (in_project.off, in_project.tools_off));
        assert_eq!(of_session(&db, "other").unwrap(), (vec![], vec![]));

        db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('p1', 'manual', 'Console', 'open', 'now', 'now')", []).unwrap();
        let who = users(&db, "playwright").unwrap();
        assert_eq!(who.projects, [ProjectUse { work_item_id: "p1".into(), name: "Console".into(), on: false }]);
        let linear = users(&db, "linear").unwrap();
        assert!(linear.projects[0].on && linear.profiles.iter().all(|p| p.on));
    }
}
