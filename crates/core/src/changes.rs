//! Which tables changed. Every table carries AFTER INSERT/UPDATE/DELETE triggers that bump its row in `changes`
//! (core migration 009), so a reader compares two snapshots and learns which topics (table names) moved, whichever
//! process wrote. A write that changes nothing (a conditional `UPDATE … WHERE col IS NOT ?` matching no row) fires no
//! trigger and so reports no change.
use anyhow::Result;
use rusqlite::Connection;
use std::collections::BTreeMap;

/// The version of every tracked topic (table name).
pub type Versions = BTreeMap<String, i64>;

/// Tables that are bookkeeping, not data a view reads.
const UNTRACKED: &[&str] = &["changes", "schema_migrations"];

/// Installs the change triggers on every ordinary table that lacks them. Run after migrations (inside their
/// transaction), so tables a migration adds or rebuilds are tracked from then on.
pub fn track_tables(conn: &Connection) -> Result<()> {
    let tables: Vec<String> = {
        let mut stmt = conn.prepare("SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'")?;
        let rows = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        rows
    };
    for table in tables.iter().filter(|t| !UNTRACKED.contains(&t.as_str())) {
        conn.execute("INSERT OR IGNORE INTO changes (topic) VALUES (?1)", [table])?;
        for (suffix, event) in [("ins", "INSERT"), ("upd", "UPDATE"), ("del", "DELETE")] {
            conn.execute_batch(&format!(
                "CREATE TRIGGER IF NOT EXISTS \"changes_{table}_{suffix}\" AFTER {event} ON \"{table}\" BEGIN UPDATE changes SET version = version + 1 WHERE topic = '{table}'; END;"
            ))?;
        }
    }
    Ok(())
}

/// Every topic's current version.
pub fn versions(conn: &Connection) -> Result<Versions> {
    let mut stmt = conn.prepare_cached("SELECT topic, version FROM changes")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// The topics whose version differs between two snapshots (added or removed topics count as changed).
pub fn changed(before: &Versions, after: &Versions) -> Vec<String> {
    let mut topics: Vec<String> = after.iter().filter(|(t, v)| before.get(*t) != Some(v)).map(|(t, _)| t.clone()).collect();
    topics.extend(before.keys().filter(|t| !after.contains_key(*t)).cloned());
    topics
}

/// Sum of all versions: how many row writes the triggers have counted. For measuring write volume in tests.
pub fn total(versions: &Versions) -> i64 {
    versions.values().sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{Db, Migration};

    #[test]
    fn writes_bump_their_table_and_no_op_writes_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate("extra", &[Migration { version: 1, sql: "CREATE TABLE things (id TEXT PRIMARY KEY, v TEXT)" }]).unwrap();
        let conn = db.conn().unwrap();
        let start = versions(&conn).unwrap();
        assert!(start.contains_key("things") && start.contains_key("sessions"), "tables of every namespace are tracked");
        assert!(!start.contains_key("schema_migrations"));

        conn.execute("INSERT INTO things VALUES ('a', 'x')", []).unwrap();
        let after_insert = versions(&conn).unwrap();
        assert_eq!(changed(&start, &after_insert), vec!["things".to_string()]);

        // The conditional form writes nothing when the value is already there: no topic moves.
        let n = conn.execute("UPDATE things SET v = ?2 WHERE id = ?1 AND v IS NOT ?2", ["a", "x"]).unwrap();
        assert_eq!(n, 0);
        assert!(changed(&after_insert, &versions(&conn).unwrap()).is_empty());

        conn.execute("DELETE FROM things", []).unwrap();
        assert_eq!(changed(&after_insert, &versions(&conn).unwrap()), vec!["things".to_string()]);
    }
}
