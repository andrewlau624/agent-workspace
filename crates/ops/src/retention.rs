//! What the ops tables keep, and for how long (run once a day by the app's maintenance pass). Only logs and news
//! that nothing reads back go; what a view shows or a trigger remembers (`trigger_seen`, workflow runs) stays.
use crate::github::store::GithubStore;
use crate::workflows::store::EventStore;
use anyhow::Result;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use cockpit_core::inbox::InboxService;
use cockpit_core::Db;

/// Events of merged pull requests: their activity is history once the item cannot come back. Other events keep their
/// `key`, which is what stops sync from recording them as new again.
const GITHUB_EVENT_DAYS: i64 = 180;
/// A failed connector check is one log line each, repeated while the connector is down.
const CHECK_FAILURE_DAYS: i64 = 30;
/// Closed notices and digests: news already read or dismissed.
const CLOSED_NEWS_DAYS: i64 = 90;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub github_events: usize,
    pub failed_checks: usize,
    pub closed_news: usize,
}

fn days_before(now: DateTime<Utc>, days: i64) -> String {
    (now - Duration::days(days)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn prune(db: &Db, now: DateTime<Utc>) -> Result<Pruned> {
    Ok(Pruned {
        github_events: GithubStore { db }.prune_events(&days_before(now, GITHUB_EVENT_DAYS))?,
        failed_checks: EventStore { db }.prune_failed_checks(&days_before(now, CHECK_FAILURE_DAYS))?,
        closed_news: InboxService::new(db).prune_closed_news(&days_before(now, CLOSED_NEWS_DAYS))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use cockpit_core::inbox::NewInboxItem;
    use cockpit_core::types::InboxKind;

    #[test]
    fn old_logs_and_read_news_go_and_what_is_open_or_asked_stays() {
        let (_dir, db) = test_db();
        let conn = db.conn().unwrap();
        let (old, recent) = (days_before(Utc::now(), 400), days_before(Utc::now(), 1));
        for (id, state) in [("open-pr", "open"), ("merged-pr", "merged")] {
            conn.execute("INSERT INTO work_items (id, source, kind, title, upstream_state, status, created_at, updated_at) VALUES (?1, 'github', 'pr', ?1, ?2, 'open', ?3, ?3)", [id, state, &old]).unwrap();
        }
        for (key, item, at) in [("a", Some("open-pr"), &old), ("b", Some("merged-pr"), &old), ("c", Some("merged-pr"), &recent), ("d", None, &old)] {
            conn.execute("INSERT INTO github_events (key, kind, repo, work_item_id, occurred_at, created_at) VALUES (?1, 'pr_review', 'o/n', ?2, ?3, ?3)", rusqlite::params![key, item, at]).unwrap();
        }
        for (key, run, at) in [("check:old", None::<&str>, &old), ("check:new", None, &recent), ("event:old", Some("r1"), &old)] {
            conn.execute("INSERT INTO automation_events (id, workflow, source, source_key, title, outcome, reason, run_id, occurred_at, updated_at) VALUES (?1, 'w', 'connector', ?1, 't', 'failed', 'check_failed', ?2, ?3, ?3)", rusqlite::params![key, run, at]).unwrap();
        }
        drop(conn);
        let inbox = InboxService::new(&db);
        let mut ids = vec![];
        for kind in [InboxKind::Notice, InboxKind::Notice, InboxKind::Question, InboxKind::Digest] {
            ids.push(inbox.create(NewInboxItem { kind, session_id: None, work_item_id: None, title: "t".into(), body: String::new(), payload: serde_json::json!({}) }).unwrap());
        }
        for id in &ids[..3] {
            inbox.dismiss(id).unwrap();
        }
        db.conn().unwrap().execute("UPDATE inbox_items SET answered_at = ?1, created_at = ?1 WHERE id IN (?2, ?3)", rusqlite::params![old, ids[0], ids[2]]).unwrap();

        assert_eq!(prune(&db, Utc::now()).unwrap(), Pruned { github_events: 1, failed_checks: 1, closed_news: 1 });
        let names = |sql: &str| -> Vec<String> { db.conn().unwrap().prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
        assert_eq!(names("SELECT key FROM github_events ORDER BY key"), ["a", "c", "d"], "an event of an open or untracked item keeps its key, so sync cannot see it as new again");
        assert_eq!(names("SELECT id FROM automation_events ORDER BY id"), ["check:new", "event:old"]);
        assert_eq!(names("SELECT kind FROM inbox_items ORDER BY kind"), ["digest", "notice", "question"], "an old closed question stays; an open digest is not news that was read");
        assert_eq!(prune(&db, Utc::now()).unwrap(), Pruned::default());
    }
}
