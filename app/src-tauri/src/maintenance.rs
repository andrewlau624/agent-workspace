//! Retention for the tables that only ever grew (docs/audit/memory.md, "Database"): raw hook events,
//! logged errors, GitHub's conditional-request cache, turn timings and what `cockpit_ops::retention` prunes. Run once a day by `background.rs`.
//! Deleted pages are reused by SQLite, so the database file stops growing once it has reached a
//! steady state; nothing here rewrites the file.
use chrono::{Duration, SecondsFormat, Utc};
use cockpit_core::Db;

/// Raw hook events (`PostToolUse` payloads run from KB to MB each). Telemetry, brag entries and
/// learnings are derived from them within minutes and kept in their own tables.
const EVENT_DAYS: i64 = 90;
const ERROR_DAYS: i64 = 30;
/// Whatever their age, the newest this many errors are kept and no more.
const ERROR_ROWS: i64 = 5_000;
/// A cached GitHub answer nobody asked for again in this long belongs to a closed PR or an old commit
/// (`commits/<sha>/check-runs` adds one row per pushed commit).
const GITHUB_CACHE_DAYS: i64 = 30;
/// Turn and tool-call timings (`cockpit_agents::timing`), the same span as the raw events.
const TIMING_DAYS: i64 = 90;

#[derive(Debug, Default, PartialEq)]
pub struct Pruned {
    pub events: usize,
    pub errors: usize,
    pub github_cache: usize,
    pub turn_timings: usize,
    pub ops: cockpit_ops::retention::Pruned,
}

/// Timestamps are `cockpit_core::now()`: RFC3339 UTC text, which sorts as text.
fn days_ago(days: i64) -> String {
    (Utc::now() - Duration::days(days)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn prune(db: &Db) -> anyhow::Result<Pruned> {
    let conn = db.conn()?;
    let events = conn.execute("DELETE FROM events WHERE ts < ?1", [days_ago(EVENT_DAYS)])?;
    let errors = conn.execute("DELETE FROM errors WHERE ts < ?1 OR id <= (SELECT MAX(id) FROM errors) - ?2", rusqlite::params![days_ago(ERROR_DAYS), ERROR_ROWS])?;
    // The ops crate creates this table when it first runs.
    let has_cache: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'github_cache')", [], |r| r.get(0))?;
    let github_cache = if has_cache { conn.execute("DELETE FROM github_cache WHERE fetched_at < ?1", [days_ago(GITHUB_CACHE_DAYS)])? } else { 0 };
    let turn_timings = cockpit_agents::timing::TurnTimingService::new(db).prune(&days_ago(TIMING_DAYS))?;
    let ops = cockpit_ops::retention::prune(db, Utc::now())?;
    Ok(Pruned { events, errors, github_cache, turn_timings, ops })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_rows_go_and_recent_ones_stay() {
        let dir = std::env::temp_dir().join(format!("cockpit-prune-{}", cockpit_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("cockpit.db")).unwrap();
        cockpit_agents::init(&db).unwrap();
        cockpit_ops::init(&db).unwrap();
        let conn = db.conn().unwrap();
        for (ts, name) in [(days_ago(EVENT_DAYS + 1), "old"), (days_ago(EVENT_DAYS - 1), "recent"), (cockpit_core::now(), "now")] {
            conn.execute("INSERT INTO events (ts, harness, session_id, name, payload) VALUES (?1, 'claude_code', 's', ?2, '{}')", [&ts, name]).unwrap();
            conn.execute("INSERT INTO github_cache (url, body, fetched_at) VALUES (?1, '{}', ?2)", [name, &ts]).unwrap();
        }
        conn.execute("INSERT INTO errors (ts, origin, message) VALUES (?1, 'old', 'x')", [days_ago(ERROR_DAYS + 1)]).unwrap();
        for ts in [days_ago(TIMING_DAYS + 1), days_ago(TIMING_DAYS - 1)] {
            conn.execute("INSERT INTO turn_timings (session_id, harness, ended_at, duration_ms, tool_ms, interrupted) VALUES ('s', 'claude_code', ?1, 1, 0, 0)", [&ts]).unwrap();
        }
        for _ in 0..ERROR_ROWS + 10 {
            conn.execute("INSERT INTO errors (ts, origin, message) VALUES (?1, 'now', 'x')", [cockpit_core::now()]).unwrap();
        }

        assert_eq!(prune(&db).unwrap(), Pruned { events: 1, errors: 11, github_cache: 2, turn_timings: 1, ops: Default::default() });
        let names = |sql: &str| -> Vec<String> { conn.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
        assert_eq!(names("SELECT name FROM events ORDER BY id"), ["recent", "now"]);
        assert_eq!(names("SELECT url FROM github_cache"), ["now"]);
        assert_eq!(conn.query_row("SELECT COUNT(*), COUNT(*) FILTER (WHERE origin = 'old') FROM errors", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).unwrap(), (ERROR_ROWS, 0));
        // Nothing left to do the second time.
        assert_eq!(prune(&db).unwrap(), Pruned::default());
        drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
