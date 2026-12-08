//! Connector tools (cached from hosted sessions) and connector use (counted from their messages).
use crate::profiles::service::mcp_tool_prefix;
use crate::types::{Block, Message};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorTool {
    pub name: String,
    pub description: Option<String>,
    /// From the server's own annotations; `None` when it gives none.
    pub read_only: Option<bool>,
    pub destructive: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorTools {
    pub name: String,
    pub tools: Vec<ConnectorTool>,
    pub seen_at: String,
    pub session_id: Option<String>,
    /// Tool names that were not in the snapshot before this one.
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSession {
    pub session_id: String,
    pub title: Option<String>,
    pub tool: String,
    pub at: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCalls {
    pub tool: String,
    pub calls: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorUsage {
    pub calls: u32,
    pub last_used_at: Option<String>,
    /// The sessions that used it, newest first, at most 10.
    pub sessions: Vec<UsageSession>,
    pub by_tool: Vec<ToolCalls>,
}

/// A connector's calls within one session.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionCalls {
    pub calls: u32,
    pub last_tool: Option<String>,
    pub last_used_at: Option<String>,
}

/// The name a connector's calls are stored under: its tool-name form without `mcp__`.
pub fn server_key(name: &str) -> String {
    if name == "github" {
        return name.to_owned();
    }
    mcp_tool_prefix(name).trim_start_matches("mcp__").to_owned()
}

/// Stores the tools of every connected server in an `mcpServerStatus()` answer (the raw SDK shape).
pub fn record_tools(db: &Db, session_id: &str, servers: &Value) -> Result<()> {
    for server in servers.as_array().into_iter().flatten() {
        let (Some(name), Some("connected"), Some(tools)) = (server.get("name").and_then(Value::as_str), server.get("status").and_then(Value::as_str), server.get("tools").and_then(Value::as_array)) else { continue };
        if tools.is_empty() {
            continue;
        }
        let tools: Vec<ConnectorTool> = tools
            .iter()
            .filter_map(|t| {
                let flag = |key: &str| t.get("annotations").and_then(|a| a.get(key)).and_then(Value::as_bool);
                Some(ConnectorTool { name: t.get("name")?.as_str()?.to_owned(), description: t.get("description").and_then(Value::as_str).map(str::to_owned), read_only: flag("readOnly"), destructive: flag("destructive") })
            })
            .collect();
        let before = get_tools(db, name)?;
        let names = |list: &[ConnectorTool]| list.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        let (now, was) = (names(&tools), before.as_ref().map(|b| names(&b.tools)));
        // The same set again keeps the last difference, so "2 new tools" does not vanish on the next look.
        let (added, removed) = match (&before, &was) {
            (Some(b), Some(was)) if *was == now => (b.added.clone(), b.removed.clone()),
            (_, Some(was)) => (now.iter().filter(|n| !was.contains(n)).cloned().collect(), was.iter().filter(|n| !now.contains(n)).cloned().collect()),
            _ => (vec![], vec![]),
        };
        db.conn()?.execute(
            "INSERT INTO connector_tools (name, tools, seen_at, session_id, added, removed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(name) DO UPDATE SET tools = excluded.tools, seen_at = excluded.seen_at, session_id = excluded.session_id, added = excluded.added, removed = excluded.removed",
            params![name, serde_json::to_string(&tools)?, cockpit_core::now(), session_id, serde_json::to_string(&added)?, serde_json::to_string(&removed)?],
        )?;
    }
    Ok(())
}

/// `None` until a hosted session has reported the connector's tools.
pub fn get_tools(db: &Db, name: &str) -> Result<Option<ConnectorTools>> {
    let row: Option<(String, String, Option<String>, String, String)> = db.conn()?.query_row("SELECT tools, seen_at, session_id, added, removed FROM connector_tools WHERE name = ?1", [name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()?;
    Ok(row.map(|(tools, seen_at, session_id, added, removed)| ConnectorTools {
        name: name.to_owned(),
        tools: serde_json::from_str(&tools).unwrap_or_default(),
        seen_at,
        session_id,
        added: serde_json::from_str(&added).unwrap_or_default(),
        removed: serde_json::from_str(&removed).unwrap_or_default(),
    }))
}

/// Counts the connector calls in one message: `mcp__<server>__<tool>` tool calls, and `gh ...`
/// run through Bash for GitHub. A tool result sets whether its call worked. Each call counts once.
pub fn record_message(db: &Db, message: &Message) -> Result<()> {
    for block in &message.blocks {
        match block {
            Block::ToolCall { id, name, input, .. } => {
                let call = match name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")) {
                    Some((server, tool)) => Some((server.to_owned(), tool.to_owned())),
                    None if name == "Bash" => input.get("command").and_then(Value::as_str).map(str::trim_start).filter(|c| c.starts_with("gh ")).map(|c| ("github".to_owned(), c.split_whitespace().take(3).collect::<Vec<_>>().join(" "))),
                    None => None,
                };
                if let Some((server, tool)) = call {
                    db.conn()?.execute(
                        "INSERT OR IGNORE INTO connector_calls (id, session_id, server, tool, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![id, message.session_id, server, tool, message.timestamp.clone().unwrap_or_else(cockpit_core::now)],
                    )?;
                }
            }
            Block::ToolResult { tool_call_id, is_error, .. } => {
                db.conn()?.execute("UPDATE connector_calls SET ok = ?2 WHERE id = ?1", params![tool_call_id, !is_error])?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether a tool call creates a pull request or a ticket: `gh pr create` / `gh issue create` through
/// Bash, a GitHub connector's `create_pull_request` / `create_issue`, a Linear connector's
/// `create_issue` / `save_issue`. What it made is named in the call's result.
pub fn creates_ticket(name: &str, input: &Value) -> bool {
    match name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")) {
        Some((server, tool)) => {
            let server = server.to_ascii_lowercase();
            (server.contains("github") && matches!(tool, "create_pull_request" | "create_issue")) || (server.contains("linear") && matches!(tool, "create_issue" | "save_issue"))
        }
        None if name.eq_ignore_ascii_case("bash") => input.get("command").and_then(Value::as_str).is_some_and(|command| {
            let words: Vec<&str> = command.split_whitespace().collect();
            words.windows(3).any(|w| w[0] == "gh" && matches!(w[1], "pr" | "issue") && w[2] == "create")
        }),
        None => false,
    }
}

/// How much a connector was used in the last `days` (default 30).
pub fn usage(db: &Db, name: &str, days: Option<u32>) -> Result<ConnectorUsage> {
    let since = (chrono::Utc::now() - chrono::Duration::days(i64::from(days.unwrap_or(30)))).format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let key = server_key(name);
    let conn = db.conn()?;
    let (calls, last_used_at): (u32, Option<String>) = conn.query_row("SELECT COUNT(*), MAX(at) FROM connector_calls WHERE server = ?1 AND at >= ?2", params![key, since], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let mut stmt = conn.prepare("SELECT tool, COUNT(*) FROM connector_calls WHERE server = ?1 AND at >= ?2 GROUP BY tool ORDER BY COUNT(*) DESC, tool")?;
    let by_tool = stmt.query_map(params![key, since], |r| Ok(ToolCalls { tool: r.get(0)?, calls: r.get(1)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = conn.prepare(
        "SELECT c.session_id, COALESCE(s.title, s.harness_title, s.first_prompt), c.tool, MAX(c.at) FROM connector_calls c LEFT JOIN sessions s ON s.id = c.session_id
         WHERE c.server = ?1 AND c.at >= ?2 GROUP BY c.session_id ORDER BY MAX(c.at) DESC, c.session_id LIMIT 10",
    )?;
    let sessions = stmt.query_map(params![key, since], |r| Ok(UsageSession { session_id: r.get(0)?, title: r.get(1)?, tool: r.get(2)?, at: r.get(3)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ConnectorUsage { calls, last_used_at, sessions, by_tool })
}

pub fn session_calls(db: &Db, session_id: &str, name: &str) -> Result<SessionCalls> {
    let conn = db.conn()?;
    let key = server_key(name);
    let calls: u32 = conn.query_row("SELECT COUNT(*) FROM connector_calls WHERE session_id = ?1 AND server = ?2", params![session_id, key], |r| r.get(0))?;
    let last: Option<(String, String)> = conn.query_row("SELECT tool, at FROM connector_calls WHERE session_id = ?1 AND server = ?2 ORDER BY at DESC, rowid DESC LIMIT 1", params![session_id, key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(SessionCalls { calls, last_tool: last.as_ref().map(|l| l.0.clone()), last_used_at: last.map(|l| l.1) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Role;
    use serde_json::json;

    #[test]
    fn knows_the_calls_that_create_a_pull_request_or_ticket() {
        let bash = |command: &str| creates_ticket("Bash", &json!({ "command": command }));
        assert!(bash("gh pr create --fill") && bash("cd web && gh issue create -t x -b y") && bash("git push -u origin x && gh pr create --draft"));
        assert!(!bash("gh pr view 7") && !bash("gh pr list") && !bash("echo gh pr"));
        assert!(creates_ticket("mcp__github__create_pull_request", &json!({})) && creates_ticket("mcp__claude_ai_GitHub__create_issue", &json!({})));
        assert!(creates_ticket("mcp__linear__save_issue", &json!({})) && creates_ticket("mcp__claude_ai_Linear__create_issue", &json!({})));
        assert!(!creates_ticket("mcp__linear__get_issue", &json!({})) && !creates_ticket("mcp__github__get_pull_request", &json!({})) && !creates_ticket("mcp__notes__create_issue", &json!({})));
        assert!(!creates_ticket("Read", &json!({ "command": "gh pr create" })));
    }

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        (dir, db)
    }

    #[test]
    fn tools_are_cached_with_their_annotations_and_what_changed() {
        let (_dir, db) = db();
        assert!(get_tools(&db, "linear").unwrap().is_none());
        let status = |tools: Value| json!([{ "name": "linear", "status": "connected", "tools": tools }, { "name": "sentry", "status": "needs-auth" }]);
        record_tools(&db, "s1", &status(json!([{ "name": "list_issues", "description": "List", "annotations": { "readOnly": true } }, { "name": "save_issue", "annotations": { "readOnly": false, "destructive": false } }]))).unwrap();
        let first = get_tools(&db, "linear").unwrap().unwrap();
        assert_eq!((first.tools.len(), first.tools[0].read_only, first.tools[1].read_only, first.session_id.as_deref(), first.added.len()), (2, Some(true), Some(false), Some("s1"), 0));
        assert!(get_tools(&db, "sentry").unwrap().is_none(), "a server that is not connected reports no tools");
        record_tools(&db, "s2", &status(json!([{ "name": "list_issues" }, { "name": "get_issue" }]))).unwrap();
        let second = get_tools(&db, "linear").unwrap().unwrap();
        assert_eq!((second.added, second.removed, second.tools[0].read_only), (vec!["get_issue".to_owned()], vec!["save_issue".to_owned()], None));
        record_tools(&db, "s3", &status(json!([{ "name": "list_issues" }, { "name": "get_issue" }]))).unwrap();
        assert_eq!(get_tools(&db, "linear").unwrap().unwrap().added, ["get_issue"], "the difference is kept until the set changes again");
    }

    #[test]
    fn calls_are_counted_once_per_tool_call_and_gh_counts_for_github() {
        let (_dir, db) = db();
        let call = |id: &str, name: &str, input: Value| Block::ToolCall { id: id.into(), name: name.into(), input_summary: String::new(), input };
        let message = |session: &str, at: &str, blocks: Vec<Block>| Message { id: None, session_id: session.into(), role: Role::Assistant, blocks, timestamp: Some(at.into()) };
        let now = cockpit_core::now();
        let first = message("s1", &now, vec![call("t1", "mcp__claude_ai_Linear__list_issues", json!({})), call("t2", "mcp__claude_ai_Linear__list_issues", json!({})), call("t3", "Read", json!({})), call("t4", "Bash", json!({ "command": " gh pr view 12 --json title" })), call("t5", "Bash", json!({ "command": "ls" }))]);
        record_message(&db, &first).unwrap();
        record_message(&db, &first).unwrap();
        record_message(&db, &message("s2", &now, vec![call("t6", "mcp__claude_ai_Linear__get_issue", json!({})), Block::ToolResult { tool_call_id: "t6".into(), text: "x".into(), is_error: true, detail: None }])).unwrap();
        record_message(&db, &message("s0", "2020-01-01T00:00:00Z", vec![call("old", "mcp__claude_ai_Linear__list_issues", json!({}))])).unwrap();
        let linear = usage(&db, "claude.ai Linear", None).unwrap();
        assert_eq!((linear.calls, linear.sessions.len(), linear.by_tool[0].clone()), (3, 2, ToolCalls { tool: "list_issues".into(), calls: 2 }));
        assert_eq!(usage(&db, "claude.ai Linear", Some(4000)).unwrap().calls, 4);
        let github = usage(&db, "github", None).unwrap();
        assert_eq!((github.calls, github.by_tool[0].tool.as_str()), (1, "gh pr view"));
        assert_eq!(session_calls(&db, "s1", "claude.ai Linear").unwrap(), SessionCalls { calls: 2, last_tool: Some("list_issues".into()), last_used_at: Some(now) });
        let failed: Option<bool> = db.conn().unwrap().query_row("SELECT ok FROM connector_calls WHERE id = 't6'", [], |r| r.get(0)).unwrap();
        assert_eq!(failed, Some(false));
    }
}
