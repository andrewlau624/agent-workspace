//! A session's connectors: what it has, what it used, what each costs, and switching one.
//!
//! Measured (spike B0): `toggleMcpServer(name, false)` on a hosted session stops the server's
//! process at once, and the Claude CLI remembers it for the session's folder: later sessions in that
//! folder start without the server until it is toggled on again. A session that is not hosted is
//! changed in the app database only and gets `deniedMcpServers` when it is reopened.
use super::memory::{copies, marker, session_pid, ProcTable};
use super::policy::{kind_of, known, of_session, record_session, with_paused, ConnectorKind, COCKPIT_SERVER};
use super::usage::{record_tools, session_calls};
use crate::inspect::types::{Applied, SettingChange};
use crate::service::AgentService;
use crate::types::InitInfo;
use anyhow::{Context, Result};
use cockpit_core::attention::record_problem_once;
use cockpit_core::remedy::Problem;
use cockpit_core::text_enum;
use cockpit_core::Db;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use strum::{Display, EnumString};

text_enum!(SessionConnectorState { Available, Used, Off, NeedsAuth, Failed });

/// The `errors` origin of a connector that failed to connect when a session started or reopened. The attention feed
/// reads recent `errors` rows; the session header reads the same failure live from `session_connectors`.
pub const SESSION_FAILED: &str = "agents.connectors.session_failed";

/// The SDK's `McpServerStatus.status` (`connected | failed | needs-auth | pending | disabled`) as a state.
fn state_of(status: &str) -> SessionConnectorState {
    match status {
        "disabled" => SessionConnectorState::Off,
        "needs-auth" => SessionConnectorState::NeedsAuth,
        "failed" => SessionConnectorState::Failed,
        _ => SessionConnectorState::Available,
    }
}

/// A session's `system:init` answers each connector's status on every start, reopen and turn: one that failed is
/// written as an `errors` row on the session, so the failure reaches the attention feed even when nobody has the
/// session open. Once per session and connector: the same failure again is not news.
pub fn record_init(db: &Db, init: &InitInfo) -> Result<()> {
    for server in init.mcp_servers.iter().filter(|s| state_of(&s.status) == SessionConnectorState::Failed) {
        let problem = Problem::plain(format!("{} could not connect", server.name));
        record_problem_once(db, SESSION_FAILED, &problem, Some(&init.session_id), None)?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionConnector {
    pub name: String,
    pub kind: ConnectorKind,
    pub state: SessionConnectorState,
    pub calls: u32,
    pub last_tool: Option<String>,
    pub last_used_at: Option<String>,
    /// This session's copy, measured now. `None`: remote, off, or the session is not open here.
    pub rss_mb: Option<f64>,
}

fn kind_for(name: &str, known: &[(String, String, super::types::ConnectorTransport)]) -> ConnectorKind {
    match known.iter().find(|k| k.0 == name) {
        Some(k) => kind_of(k.2),
        None if name.starts_with("claude.ai ") => ConnectorKind::Remote,
        None => ConnectorKind::Local,
    }
}

/// Builds the list from an `mcpServerStatus()` answer (`None`: the session is not open here).
pub fn shape(db: &Db, session_id: &str, servers: Option<&Value>, procs: &dyn ProcTable) -> Result<Vec<SessionConnector>> {
    let known = known(db)?;
    let off = with_paused(db, &of_session(db, session_id)?.0)?;
    let mut out: Vec<SessionConnector> = Vec::new();
    let row = |name: &str, state: SessionConnectorState, rss_mb: Option<f64>| -> Result<SessionConnector> {
        let calls = session_calls(db, session_id, name)?;
        let state = if state == SessionConnectorState::Available && calls.calls > 0 { SessionConnectorState::Used } else { state };
        Ok(SessionConnector { name: name.to_owned(), kind: kind_for(name, &known), state, calls: calls.calls, last_tool: calls.last_tool, last_used_at: calls.last_used_at, rss_mb })
    };
    match servers.and_then(Value::as_array) {
        Some(servers) => {
            let table = procs.list().unwrap_or_default();
            let root = session_pid(&table, session_id);
            for server in servers {
                let Some(name) = server.get("name").and_then(Value::as_str) else { continue };
                let state = state_of(server.get("status").and_then(Value::as_str).unwrap_or_default());
                let target = known.iter().find(|k| k.0 == name).map(|k| k.1.as_str()).unwrap_or_default();
                let rss_mb = match (kind_for(name, &known), state, root, marker(target)) {
                    (ConnectorKind::Local, SessionConnectorState::Available, Some(root), Some(marker)) => {
                        let mine = copies(&table, &marker, Some(root));
                        let mb = (!mine.is_empty()).then(|| (mine.iter().map(|c| c.1).sum::<f64>() * 10.0).round() / 10.0);
                        // A copy under a session that is open here is the best measurement there is. One that has gone idle reads low and is not kept.
                        if let Some(mb) = mb.filter(|mb| *mb >= 1.0) {
                            super::memory::record(db, name, mb, true)?;
                        }
                        mb
                    }
                    _ => None,
                };
                out.push(row(name, state, rss_mb)?);
            }
            // A connector the session was started without is not in the status at all.
            for name in off.iter().filter(|n| !servers.iter().any(|s| s.get("name").and_then(Value::as_str) == Some(n.as_str()))) {
                out.push(row(name, SessionConnectorState::Off, None)?);
            }
        }
        None => {
            for (name, _, _) in &known {
                out.push(row(name, if off.contains(name) { SessionConnectorState::Off } else { SessionConnectorState::Available }, None)?);
            }
        }
    }
    Ok(out)
}

/// The session's connectors. For a session open here this asks the live session, and its tools
/// are cached for `connectorTools`.
pub async fn session_connectors(service: &AgentService, db: &Db, procs: &dyn ProcTable, session_id: &str) -> Result<Vec<SessionConnector>> {
    // An OpenCode session, or a sidecar that does not answer, reads as "not open here".
    let answer = match service.mcp_live(session_id, "mcp_status", json!({})).await {
        Ok(answer) => answer,
        Err(e) => {
            db.log_error("agents.connectors.session", &format!("{e:#}"));
            None
        }
    };
    let servers = answer.as_ref().and_then(|a| a.get("servers"));
    if let Some(servers) = servers {
        record_tools(db, session_id, servers)?;
    }
    shape(db, session_id, servers, procs)
}

fn remember(db: &Db, session_id: &str, name: &str, enabled: bool) -> Result<()> {
    let (mut off, tools_off) = of_session(db, session_id)?;
    off.retain(|n| n != name);
    if !enabled {
        off.push(name.to_owned());
    }
    record_session(&*db.conn()?, session_id, &off, &tools_off)
}

/// Switches one connector for one session. Open here: at once (`toggleMcpServer`; see the module
/// note on what the CLI remembers). Otherwise: when the session is next reopened.
pub async fn session_connector_set(service: &AgentService, db: &Db, session_id: &str, name: &str, enabled: bool) -> Result<SettingChange> {
    anyhow::ensure!(name != COCKPIT_SERVER || enabled, "Agent Cockpit's own connector cannot be switched off");
    let value = if enabled { "on" } else { "off" }.to_owned();
    let live = service.mcp_live(session_id, "mcp_toggle", json!({ "name": name, "enabled": enabled })).await?;
    remember(db, session_id, name, enabled)?;
    match live {
        Some(answer) => {
            if let Some(error) = answer.get("error").and_then(Value::as_str) {
                anyhow::bail!("could not switch {name}: {error}");
            }
            Ok(SettingChange { applied: Applied::Live, value })
        }
        None => Ok(SettingChange { applied: Applied::NextResume, value }),
    }
}

/// Reconnects a failed or signed-out connector in a session that is open here.
pub async fn session_connector_reconnect(service: &AgentService, session_id: &str, name: &str) -> Result<()> {
    let answer = service.mcp_live(session_id, "mcp_reconnect", json!({ "name": name })).await?.context("the session is not open in Agent Cockpit")?;
    match answer.get("error").and_then(Value::as_str) {
        Some(error) => anyhow::bail!("could not reconnect {name}: {error}"),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::memory::Proc;

    struct Fixed(Vec<Proc>);
    impl ProcTable for Fixed {
        fn list(&self) -> Result<Vec<Proc>> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn a_connector_that_fails_at_start_is_written_where_the_attention_feed_reads() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let server = |name: &str, status: &str| crate::types::InitMcpServer { name: name.into(), status: status.into() };
        let init = InitInfo { session_id: "s1".into(), mcp_servers: vec![server("cockpit", "connected"), server("claude.ai Linear", "failed"), server("sentry", "needs-auth")], ..Default::default() };
        // Every start, reopen and turn sends `init` again: the same failure is written once, on its session.
        record_init(&db, &init).unwrap();
        record_init(&db, &init).unwrap();
        let rows: Vec<(String, String, Option<String>)> = db.conn().unwrap().prepare("SELECT origin, message, session_id FROM errors").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(rows, [(SESSION_FAILED.to_owned(), "claude.ai Linear could not connect".to_owned(), Some("s1".to_owned()))]);
    }

    #[test]
    fn a_live_session_lists_what_it_has_with_its_own_copy_measured_and_a_closed_one_what_it_will_get() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        for (name, target, transport) in [("context7", "npx -y @upstash/context7-mcp", "stdio"), ("sentry", "https://mcp.sentry.dev/mcp", "http"), ("playwright", "npx -y @playwright/mcp@latest", "stdio")] {
            db.conn().unwrap().execute("INSERT INTO connector_names (name, seen_at, target, transport) VALUES (?1, 'now', ?2, ?3)", [name, target, transport]).unwrap();
        }
        db.conn().unwrap().execute("INSERT INTO connector_calls (id, session_id, server, tool, at) VALUES ('t1', 's1', 'context7', 'query-docs', '2026-01-01T00:00:00Z')", []).unwrap();
        remember(&db, "s1", "playwright", false).unwrap();
        let procs = Fixed(vec![
            Proc { pid: 10, ppid: 1, rss_kb: 1, command: "claude --session-id s1".into() },
            Proc { pid: 11, ppid: 10, rss_kb: 102_400, command: "npm exec @upstash/context7-mcp".into() },
            Proc { pid: 21, ppid: 1, rss_kb: 102_400, command: "npm exec @upstash/context7-mcp".into() },
        ]);
        let status = json!([{ "name": "context7", "status": "connected", "tools": [{ "name": "query-docs" }] }, { "name": "sentry", "status": "needs-auth" }, { "name": "claude.ai Linear", "status": "disabled" }]);
        let live = shape(&db, "s1", Some(&status), &procs).unwrap();
        let of = |name: &str| live.iter().find(|c| c.name == name).unwrap().clone();
        assert_eq!((of("context7").state, of("context7").calls, of("context7").last_tool.as_deref(), of("context7").rss_mb), (SessionConnectorState::Used, 1, Some("query-docs"), Some(100.0)));
        assert_eq!((of("sentry").state, of("sentry").kind, of("sentry").rss_mb), (SessionConnectorState::NeedsAuth, ConnectorKind::Remote, None));
        assert_eq!((of("claude.ai Linear").state, of("claude.ai Linear").kind), (SessionConnectorState::Off, ConnectorKind::Remote));
        assert_eq!(of("playwright").state, SessionConnectorState::Off, "started without it: absent from the status, listed as off");
        let closed = shape(&db, "s1", None, &procs).unwrap();
        assert_eq!(closed.iter().map(|c| (c.name.as_str(), c.state)).collect::<Vec<_>>(), [("context7", SessionConnectorState::Used), ("playwright", SessionConnectorState::Off), ("sentry", SessionConnectorState::Available)]);
        remember(&db, "s1", "playwright", true).unwrap();
        assert_eq!(of_session(&db, "s1").unwrap().0, Vec::<String>::new());
    }
}
