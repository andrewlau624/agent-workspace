//! Hook events from Claude Code sessions the user runs in a terminal → inbox items.
//!
//! - `Notification` (needs permission / idle / needs input) → one open `Notice` per session.
//! - `PermissionRequest` → a `Permission` item. By default the hook returns at once and the terminal
//!   prompt stays the way to answer; with `COCKPIT_HOOK_PERMISSION_WAIT_SECS=<n>` the hook waits up
//!   to n seconds for the inbox answer and returns it as the hook's allow/deny decision.
//! - Any sign the session is working again (prompt submitted, tool ran, turn ended) dismisses both.
//!
//! App-driven sessions (`COCKPIT_ORIGIN=app`) are skipped: the sidecar's `canUseTool` already
//! turns their permissions and questions into real, answerable inbox items.
//!
//! Hook contract verified against code.claude.com/docs/en/hooks (2026-12-06, CLI 2.1.337):
//! `Notification` carries `message`, `title?`, `notification_type`; `PermissionRequest` carries
//! `tool_name`, `tool_input`, `permission_suggestions?` and accepts
//! `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"|"deny",...}}}`
//! on stdout; exit 0 with no output means "no decision" and the normal prompt shows.
use crate::types::Reply;
use anyhow::Result;
use cockpit_core::hook::HookEvent;
use cockpit_core::inbox::{InboxService, NewInboxItem};
use cockpit_core::types::{Harness, InboxKind, InboxState};
use cockpit_core::Db;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// `payload.source` of every inbox item this module creates; only those are ever auto-dismissed.
pub const HOOK_SOURCE: &str = "hook";
/// Opt-in: seconds a `PermissionRequest` hook waits for an inbox answer. Unset or 0 = do not wait.
pub const WAIT_ENV: &str = "COCKPIT_HOOK_PERMISSION_WAIT_SECS";
/// Notification types that mean "this session needs the user".
const NEEDS_USER: &[&str] = &["permission_prompt", "idle_prompt", "agent_needs_input", "elicitation_dialog", "elicitation_url_dialog"];
/// Events that show the session is no longer waiting on the user.
const WORKING_AGAIN: &[&str] = &["UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure", "Stop", "SessionEnd"];

pub fn on_hook(db: &Db, event: &HookEvent) -> Result<Option<String>> {
    if event.harness != Harness::ClaudeCode || std::env::var("COCKPIT_ORIGIN").as_deref() == Ok("app") {
        return Ok(None);
    }
    let wait = std::env::var(WAIT_ENV).ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    handle(db, event, Duration::from_secs(wait))
}

pub(crate) fn handle(db: &Db, event: &HookEvent, permission_wait: Duration) -> Result<Option<String>> {
    match event.name.as_str() {
        "Notification" => notification(db, event).map(|_| None),
        "PermissionRequest" => permission_request(db, event, permission_wait),
        name if WORKING_AGAIN.contains(&name) => clear(db, &event.session_id).map(|_| None),
        _ => Ok(None),
    }
}

/// Open inbox items this module created for a session: (id, kind, notification_type).
fn open_hook_items(db: &Db, session_id: &str) -> Result<Vec<(String, InboxKind, Option<String>)>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT id, kind, json_extract(payload, '$.notification_type') FROM inbox_items
         WHERE session_id = ?1 AND state = ?2 AND json_extract(payload, '$.source') = ?3 ORDER BY created_at, id",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![session_id, InboxState::Open, HOOK_SOURCE], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn clear(db: &Db, session_id: &str) -> Result<()> {
    let inbox = InboxService::new(db);
    for (id, _, _) in open_hook_items(db, session_id)? {
        // Lost a race with the user answering it: nothing to do.
        let _ = inbox.dismiss(&id);
    }
    Ok(())
}

fn project_name(event: &HookEvent) -> String {
    event.cwd.as_deref().and_then(|c| std::path::Path::new(c).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "a terminal session".into())
}

fn notification(db: &Db, event: &HookEvent) -> Result<()> {
    let Some(kind) = event.str_field("notification_type").filter(|t| NEEDS_USER.contains(t)) else { return Ok(()) };
    let inbox = InboxService::new(db);
    for (id, item_kind, existing) in open_hook_items(db, &event.session_id)? {
        // One open notice per session: the same one stays, a permission item already says it, a different one is replaced.
        if item_kind == InboxKind::Permission && kind == "permission_prompt" || existing.as_deref() == Some(kind) {
            return Ok(());
        }
        if item_kind == InboxKind::Notice {
            let _ = inbox.dismiss(&id);
        }
    }
    let message = event.str_field("message").unwrap_or("Claude Code needs your attention");
    let title = match kind {
        "permission_prompt" => format!("Permission needed in {}", project_name(event)),
        "idle_prompt" => format!("Waiting for you in {}", project_name(event)),
        _ => format!("Input needed in {}", project_name(event)),
    };
    inbox.create(NewInboxItem {
        kind: InboxKind::Notice,
        session_id: Some(event.session_id.clone()),
        work_item_id: None,
        title,
        body: message.to_owned(),
        payload: json!({ "source": HOOK_SOURCE, "notification_type": kind, "cwd": event.cwd, "level": "attention" }),
    })?;
    Ok(())
}

fn permission_request(db: &Db, event: &HookEvent, wait: Duration) -> Result<Option<String>> {
    let inbox = InboxService::new(db);
    let tool = event.str_field("tool_name").unwrap_or("a tool");
    let input = event.payload.get("tool_input").cloned().unwrap_or(Value::Null);
    let suggestions = event.payload.get("permission_suggestions").cloned().unwrap_or(Value::Null);
    // A permission item supersedes whatever notice was open for this session.
    clear(db, &event.session_id)?;
    let id = inbox.create(NewInboxItem {
        kind: InboxKind::Permission,
        session_id: Some(event.session_id.clone()),
        work_item_id: None,
        title: format!("{tool} in {}", project_name(event)),
        body: crate::claude::transcript::summarize_input(tool, &input),
        payload: json!({
            "source": HOOK_SOURCE,
            "harness": Harness::ClaudeCode,
            "tool_name": tool,
            "input": input,
            "can_always_allow": suggestions.as_array().is_some_and(|s| !s.is_empty()),
            // Without a waiting hook the answer cannot reach the terminal session; the UI shows it read-only.
            "answerable": !wait.is_zero(),
            "cwd": event.cwd,
        }),
    })?;
    if wait.is_zero() {
        return Ok(None);
    }
    let deadline = Instant::now() + wait;
    loop {
        match inbox.get(&id)? {
            Some(item) if item.state == InboxState::Answered => {
                let reply = Reply::from_answer(item.answer.as_ref().unwrap_or(&Value::Null))?;
                return Ok(decision_json(&reply, &suggestions).map(|d| d.to_string()));
            }
            Some(item) if item.state == InboxState::Open && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
            // Dismissed, deleted or timed out: no decision, Claude Code shows its own prompt.
            _ => return Ok(None),
        }
    }
}

/// The stdout JSON for a `PermissionRequest` hook, or `None` for "no decision".
pub(crate) fn decision_json(reply: &Reply, suggestions: &Value) -> Option<Value> {
    let decision = match reply {
        Reply::Allow { always, updated_input, session, .. } => {
            let mut decision = json!({ "behavior": "allow" });
            if let Some(input) = updated_input {
                decision["updatedInput"] = input.clone();
            }
            if (*always || *session) && suggestions.as_array().is_some_and(|s| !s.is_empty()) {
                let mut rules = suggestions.clone();
                if *session {
                    // The same rules Claude Code suggested, kept for this session only.
                    for rule in rules.as_array_mut().into_iter().flatten() {
                        rule["destination"] = json!("session");
                    }
                }
                decision["updatedPermissions"] = rules;
            }
            decision
        }
        Reply::Deny { message, interrupt } => json!({
            "behavior": "deny",
            "message": message.clone().unwrap_or_else(|| "Denied from Agent Cockpit".into()),
            "interrupt": interrupt,
        }),
        Reply::Answers { .. } | Reply::Cancel => return None,
    };
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        (dir, db)
    }

    fn event(name: &str, session: &str, extra: Value) -> HookEvent {
        let mut payload = json!({ "hook_event_name": name, "session_id": session, "cwd": "/work/app" });
        payload.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
        HookEvent::parse(Harness::ClaudeCode, &payload.to_string()).unwrap()
    }

    fn open(db: &Db) -> Vec<cockpit_core::inbox::InboxItem> {
        InboxService::new(db).list(Some(InboxState::Open), None).unwrap()
    }

    fn notify(db: &Db, session: &str, kind: &str) {
        let e = event("Notification", session, json!({ "message": "Claude needs your permission to use Bash", "notification_type": kind }));
        assert_eq!(handle(db, &e, Duration::ZERO).unwrap(), None);
    }

    #[test]
    fn notices_are_deduped_per_session_and_cleared_when_work_resumes() {
        let (_dir, db) = db();
        notify(&db, "s1", "permission_prompt");
        notify(&db, "s1", "permission_prompt");
        notify(&db, "s2", "idle_prompt");
        notify(&db, "s2", "auth_success"); // not a "needs you" notification
        let items = open(&db);
        assert_eq!(items.len(), 2);
        // Items created in the same second have no stable order, so look the session's item up.
        let first = items.iter().find(|i| i.session_id.as_deref() == Some("s1")).unwrap();
        assert_eq!((first.kind, first.title.as_str()), (InboxKind::Notice, "Permission needed in app"));
        assert_eq!(first.payload["notification_type"], "permission_prompt");

        // A different notice for the same session replaces the old one.
        notify(&db, "s1", "idle_prompt");
        let s1: Vec<_> = open(&db).into_iter().filter(|i| i.session_id.as_deref() == Some("s1")).collect();
        assert_eq!(s1.len(), 1);
        assert_eq!(s1[0].payload["notification_type"], "idle_prompt");

        // Items from other sources are never touched.
        let manual = InboxService::new(&db)
            .create(NewInboxItem { kind: InboxKind::Notice, session_id: Some("s1".into()), work_item_id: None, title: "mcp".into(), body: String::new(), payload: json!({"source": "mcp"}) })
            .unwrap();
        handle(&db, &event("PostToolUse", "s1", json!({})), Duration::ZERO).unwrap();
        let left = open(&db);
        assert_eq!(left.iter().map(|i| i.id.as_str()).filter(|id| *id == manual).count(), 1);
        assert_eq!(left.len(), 2, "s1's hook notice is gone, s2's notice and the mcp notice stay");
        handle(&db, &event("UserPromptSubmit", "s2", json!({})), Duration::ZERO).unwrap();
        assert_eq!(open(&db).len(), 1);
    }

    #[test]
    fn permission_request_creates_an_item_and_returns_no_decision_by_default() {
        let (_dir, db) = db();
        let e = event("PermissionRequest", "s1", json!({ "tool_name": "Bash", "tool_input": { "command": "rm -rf node_modules" }, "permission_suggestions": [{ "type": "addRules" }] }));
        assert_eq!(handle(&db, &e, Duration::ZERO).unwrap(), None);
        let items = open(&db);
        assert_eq!((items[0].kind, items[0].title.as_str(), items[0].body.as_str()), (InboxKind::Permission, "Bash in app", "rm -rf node_modules"));
        assert_eq!((items[0].payload["answerable"].as_bool(), items[0].payload["can_always_allow"].as_bool()), (Some(false), Some(true)));
        // The notification that follows the same prompt does not add a second item.
        notify(&db, "s1", "permission_prompt");
        assert_eq!(open(&db).len(), 1);
        handle(&db, &event("PostToolUse", "s1", json!({})), Duration::ZERO).unwrap();
        assert!(open(&db).is_empty());
    }

    #[test]
    fn a_waiting_permission_hook_returns_the_inbox_answer() {
        let (_dir, db) = db();
        let e = event("PermissionRequest", "s1", json!({ "tool_name": "Bash", "tool_input": { "command": "ls" }, "permission_suggestions": [{ "type": "addRules" }] }));
        let answering = db.clone();
        let answerer = std::thread::spawn(move || loop {
            if let Some(item) = open(&answering).first() {
                InboxService::new(&answering).answer(&item.id, &json!({ "type": "allow", "always": true })).unwrap();
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        });
        let out: Value = serde_json::from_str(&handle(&db, &e, Duration::from_secs(10)).unwrap().unwrap()).unwrap();
        answerer.join().unwrap();
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(out["hookSpecificOutput"]["decision"], json!({ "behavior": "allow", "updatedPermissions": [{ "type": "addRules" }] }));

        // No answer in time: no decision, so the terminal prompt takes over.
        let e2 = event("PermissionRequest", "s2", json!({ "tool_name": "Edit", "tool_input": {} }));
        assert_eq!(handle(&db, &e2, Duration::from_millis(300)).unwrap(), None);
    }

    #[test]
    fn deny_and_cancel_decisions() {
        let deny = decision_json(&Reply::Deny { message: Some("use rg".into()), interrupt: true }, &Value::Null).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"], json!({ "behavior": "deny", "message": "use rg", "interrupt": true }));
        assert!(decision_json(&Reply::Cancel, &Value::Null).is_none());
    }
}
