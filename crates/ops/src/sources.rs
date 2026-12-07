//! Provenance: what started a session the owner did not type. Derived from the automation run
//! that owns the session (and the GitHub event or connector item behind it), or from the child
//! record of a session another session started. Nothing is stored for it.
use anyhow::Result;
use cockpit_core::text_enum;
use cockpit_core::Db;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use strum::{Display, EnumString};

text_enum!(
    /// `Automation`: a schedule or a run by hand. `Github`: a GitHub event. `Connector`: a connector check. `Child`: another session.
    SourceKind { Automation, Github, Connector, Child }
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSource {
    pub kind: SourceKind,
    pub workflow: Option<String>,
    pub run_id: Option<String>,
    /// "github", "linear", ...; `None` for a plain schedule or a child.
    pub connector: Option<String>,
    /// One line: "Check failed on acme/console #431: test (ubuntu)".
    pub summary: String,
    pub url: Option<String>,
    pub at: String,
    /// `Child`: the session that started this one.
    pub parent_session_id: Option<String>,
}

fn words(kind: &str) -> String {
    match kind {
        "ci_failed" => "Check failed".to_owned(),
        "ci_completed" => "Checks finished".to_owned(),
        "pr_opened" => "Pull request opened".to_owned(),
        "pr_review" => "Review".to_owned(),
        "pr_review_comment" => "Review comment".to_owned(),
        "bot_review" => "Bot review".to_owned(),
        "issue_comment" => "Comment".to_owned(),
        "review_requested" => "Review requested".to_owned(),
        "issue_assigned" => "Issue assigned".to_owned(),
        "label_added" => "Label added".to_owned(),
        other => other.replace('_', " "),
    }
}

fn github_summary(kind: &str, repo: &str, number: Option<i64>, title: &str, payload: &Value) -> String {
    let place = format!("{repo}{}", number.map(|n| format!(" #{n}")).unwrap_or_default());
    let detail = match kind {
        "ci_failed" | "ci_completed" => payload.get("check_name").and_then(Value::as_str).unwrap_or(title).to_owned(),
        "label_added" => payload.get("label").and_then(Value::as_str).unwrap_or(title).to_owned(),
        _ => title.to_owned(),
    };
    format!("{} on {place}{}", words(kind), if detail.trim().is_empty() { String::new() } else { format!(": {}", detail.trim()) })
}

fn table_exists(db: &Db, name: &str) -> Result<bool> {
    Ok(db.conn()?.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [name], |r| r.get::<_, i64>(0))? > 0)
}

/// Every session that has a source, by session id. One query per kind; the first run of a session is its origin.
pub fn session_sources(db: &Db) -> Result<BTreeMap<String, SessionSource>> {
    let mut out: BTreeMap<String, SessionSource> = BTreeMap::new();
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT r.session_id, r.id, r.workflow, r.reason, r.started_at, e.kind, e.repo, e.number, e.title, e.url, e.payload
         FROM workflow_runs r LEFT JOIN github_events e ON e.id = r.event_id WHERE r.session_id IS NOT NULL ORDER BY r.started_at, r.rowid",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, Option<i64>>(7)?, r.get::<_, Option<String>>(8)?, r.get::<_, Option<String>>(9)?, r.get::<_, Option<String>>(10)?))
    })?;
    for row in rows {
        let (session_id, run_id, workflow, reason, at, kind, repo, number, title, url, payload) = row?;
        if out.contains_key(&session_id) {
            continue;
        }
        let reason: Value = serde_json::from_str(&reason).unwrap_or_default();
        let text = |key: &str| reason.get(key).and_then(Value::as_str).map(str::to_owned);
        let source = match (reason.get("type").and_then(Value::as_str), kind) {
            (_, Some(kind)) => SessionSource {
                kind: SourceKind::Github, connector: Some("github".to_owned()),
                summary: github_summary(&kind, repo.as_deref().unwrap_or_default(), number, title.as_deref().unwrap_or_default(), &payload.and_then(|p| serde_json::from_str(&p).ok()).unwrap_or_default()),
                url, workflow: Some(workflow), run_id: Some(run_id), at, parent_session_id: None,
            },
            (Some("connector"), None) => SessionSource {
                kind: SourceKind::Connector, connector: text("connector"),
                summary: format!("New in {}: {}", text("connector").unwrap_or_default(), text("title").or_else(|| text("item_id")).unwrap_or_default()),
                url: text("url"), workflow: Some(workflow), run_id: Some(run_id), at, parent_session_id: None,
            },
            (reason, None) => SessionSource {
                kind: SourceKind::Automation, connector: None,
                summary: if reason == Some("manual") { format!("{workflow}, run by hand") } else { format!("{workflow}, on schedule") },
                url: None, workflow: Some(workflow), run_id: Some(run_id), at, parent_session_id: None,
            },
        };
        out.insert(session_id, source);
    }
    // Sessions another session started (the agents crate's table; read only, and absent in a database it never opened).
    if table_exists(db, "child_sessions")? {
        let mut stmt = conn.prepare("SELECT session_id, parent_session_id, task, created_at FROM child_sessions WHERE session_id IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
        for row in rows {
            let (session_id, parent, task, at) = row?;
            let line = task.lines().next().unwrap_or_default().chars().take(140).collect::<String>();
            out.entry(session_id).or_insert(SessionSource { kind: SourceKind::Child, workflow: None, run_id: None, connector: None, summary: line, url: None, at, parent_session_id: Some(parent) });
        }
    }
    Ok(out)
}

/// `None` for a session the owner started.
pub fn session_source(db: &Db, session_id: &str) -> Result<Option<SessionSource>> {
    Ok(session_sources(db)?.remove(session_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_traced_to_its_event_item_schedule_or_parent() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let conn = db.conn().unwrap();
        conn.execute_batch(
            "INSERT INTO github_events (id, key, kind, repo, number, url, title, body, payload, occurred_at, created_at) VALUES (7, 'k7', 'ci_failed', 'acme/console', 431, 'https://github.com/acme/console/pull/431', 'Fix rounding', '', '{\"check_name\":\"test (ubuntu)\"}', 't', 't');
             INSERT INTO workflow_runs (id, workflow, reason, status, session_id, event_id, started_at) VALUES ('r1', 'ci-fix', '{\"type\":\"github\",\"event_id\":7}', 'succeeded', 's-gh', 7, '2026-01-01T00:00:00Z');
             INSERT INTO workflow_runs (id, workflow, reason, status, session_id, started_at) VALUES ('r2', 'ci-fix', '{\"type\":\"manual\"}', 'succeeded', 's-gh', '2026-01-02T00:00:00Z');
             INSERT INTO workflow_runs (id, workflow, reason, status, session_id, started_at) VALUES ('r3', 'triage', '{\"type\":\"connector\",\"connector\":\"linear\",\"item_id\":\"ENG-412\",\"title\":\"Rounding error\",\"url\":\"https://linear.app/x/ENG-412\"}', 'succeeded', 's-lin', '2026-01-03T00:00:00Z');
             INSERT INTO workflow_runs (id, workflow, reason, status, session_id, started_at) VALUES ('r4', 'digest', '{\"type\":\"scheduled\",\"at\":\"2026-01-04T00:00:00Z\"}', 'succeeded', 's-cron', '2026-01-04T00:00:00Z');
             CREATE TABLE child_sessions (session_id TEXT, parent_session_id TEXT, task TEXT, created_at TEXT);
             INSERT INTO child_sessions VALUES ('s-child', 's-gh', 'Review the diff\nand report', '2026-01-05T00:00:00Z');",
        )
        .unwrap();
        let all = session_sources(&db).unwrap();
        let gh = &all["s-gh"];
        assert_eq!((gh.kind, gh.summary.as_str(), gh.url.as_deref(), gh.run_id.as_deref(), gh.connector.as_deref()), (SourceKind::Github, "Check failed on acme/console #431: test (ubuntu)", Some("https://github.com/acme/console/pull/431"), Some("r1"), Some("github")));
        let lin = &all["s-lin"];
        assert_eq!((lin.kind, lin.summary.as_str(), lin.connector.as_deref(), lin.url.as_deref()), (SourceKind::Connector, "New in linear: Rounding error", Some("linear"), Some("https://linear.app/x/ENG-412")));
        assert_eq!((all["s-cron"].kind, all["s-cron"].summary.as_str()), (SourceKind::Automation, "digest, on schedule"));
        assert_eq!((all["s-child"].kind, all["s-child"].summary.as_str(), all["s-child"].parent_session_id.as_deref()), (SourceKind::Child, "Review the diff", Some("s-gh")));
        assert!(session_source(&db, "typed-by-the-owner").unwrap().is_none());
    }
}
