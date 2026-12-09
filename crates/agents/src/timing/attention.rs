//! Held sessions in the attention feed: a session whose turn has waited `HELD_NEWS_MS` or more on one foreground
//! command (`Session.running_call`). It is read every couple of seconds, so it is news from the moment the call
//! crosses the line, without a write, and gone once the call returns.
use super::service::HELD_NEWS_MS;
use crate::claude::transcript::truncate;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use cockpit_core::attention::{AttentionItem, AttentionKind, AttentionSource, Severity, Subject};
use cockpit_core::lifecycle::{rfc3339, SessionLifecycle};
use cockpit_core::tools::{Capability, Tool};
use cockpit_core::Db;

/// A command (`Capability::Runs`) the session's turn has waited on for `HELD_NEWS_MS` or more. Information, not a
/// warning: the agent is not blocked on the user and the command may well finish; the user decides whether to look.
pub struct HeldCallSource;

impl HeldCallSource {
    fn items_at(db: &Db, now: DateTime<Utc>) -> Result<Vec<AttentionItem>> {
        let mut out = vec![];
        for held in SessionLifecycle::new(db).running_calls()? {
            if Tool::parse(&held.call.tool).capability() != Some(Capability::Runs) {
                continue;
            }
            let started = DateTime::parse_from_rfc3339(&held.call.started_at).with_context(|| format!("session {}: running call started at {:?}", held.session_id, held.call.started_at))?.with_timezone(&Utc);
            let ms = (now - started).num_milliseconds();
            if ms < HELD_NEWS_MS as i64 {
                continue;
            }
            // It became news when it crossed the line: a place opened before that has not seen it.
            let since = rfc3339(started + chrono::Duration::milliseconds(HELD_NEWS_MS as i64));
            let title = format!("Held {} min on: {}", ms / 60_000, held.call.summary);
            let reason = held.name.as_deref().and_then(|n| n.lines().next()).map(|n| truncate(n.trim(), 80)).unwrap_or_default();
            out.push(AttentionItem::new(format!("held:{}:{}", held.session_id, held.call.tool_use_id), AttentionKind::CommandHeld, Subject::Session { id: held.session_id }, Severity::Info, title, reason, since));
        }
        Ok(out)
    }
}

impl AttentionSource for HeldCallSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        Self::items_at(db, Utc::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::types::ForegroundCall;
    use crate::timing::TurnTimingService;
    use cockpit_core::sessions::{SessionSeen, SessionService};
    use cockpit_core::types::{Harness, SessionOrigin, SessionState};
    use serde_json::json;

    #[test]
    fn a_command_held_past_the_line_is_news_until_it_returns() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        for id in ["s1", "s2"] {
            SessionService::new(&db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Working, cwd: None, transcript_path: None }).unwrap();
        }
        let timing = TurnTimingService::new(&db);
        let t0 = DateTime::parse_from_rfc3339("2026-12-08T10:00:00Z").unwrap().with_timezone(&Utc);
        let call = |id: &str, tool: &str, input| ForegroundCall { tool_use_id: id.into(), tool: tool.into(), input, started_at_ms: t0.timestamp_millis() };
        timing.set_running("s1", Some(&call("t1", "Bash", json!({ "command": "sleep 600; gh run view 123" })))).unwrap();
        // A long Agent call is a subagent at work, not a held command.
        timing.set_running("s2", Some(&call("t2", "Agent", json!({ "description": "audit the seams" })))).unwrap();
        let at = |min: i64| HeldCallSource::items_at(&db, t0 + chrono::Duration::minutes(min)).unwrap();

        assert!(at(4).is_empty(), "under the line");
        let items = at(12);
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!((item.key.as_str(), item.kind, item.severity, &item.subject), ("held:s1:t1", AttentionKind::CommandHeld, Severity::Info, &Subject::Session { id: "s1".into() }));
        assert_eq!((item.title.as_str(), item.created_at.as_str()), ("Held 12 min on: sleep 600; gh run view 123", "2026-12-08T10:05:00Z"));

        // It returned.
        timing.set_running("s1", None).unwrap();
        assert!(at(12).is_empty());
    }
}
