use anyhow::{Context, Result};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// One numbered SQL script. Each crate owns a namespace and its own list.
pub struct Migration {
    pub version: u32,
    pub sql: &'static str,
}

pub const CORE_MIGRATIONS: &[Migration] = &[
    Migration { version: 1, sql: include_str!("../migrations/001_core.sql") },
    Migration { version: 2, sql: include_str!("../migrations/002_canvas.sql") },
    Migration { version: 3, sql: include_str!("../migrations/003_archive.sql") },
    Migration { version: 4, sql: include_str!("../migrations/004_projects.sql") },
    Migration { version: 5, sql: include_str!("../migrations/005_seen.sql") },
    Migration { version: 6, sql: include_str!("../migrations/006_source_state.sql") },
    Migration { version: 7, sql: include_str!("../migrations/007_lifecycle.sql") },
];

/// Handle to the database file. Cheap to clone; every call opens a short-lived
/// connection (WAL + busy timeout), so hooks, the CLI and the app can write concurrently.
#[derive(Clone, Debug)]
pub struct Db {
    path: PathBuf,
}

impl Db {
    /// Opens (creating if needed) and applies the core migrations.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let db = Db { path: path.to_path_buf() };
        db.migrate("core", CORE_MIGRATIONS)?;
        Ok(db)
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&crate::paths::db_path())
    }

    pub fn conn(&self) -> Result<Connection> {
        let conn = Connection::open(&self.path).with_context(|| format!("open {}", self.path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(conn)
    }

    /// Applies the migrations of one namespace that have not run yet, in version order.
    pub fn migrate(&self, namespace: &str, migrations: &[Migration]) -> Result<()> {
        let mut conn = self.conn()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (namespace TEXT NOT NULL, version INTEGER NOT NULL, applied_at TEXT NOT NULL, PRIMARY KEY (namespace, version))",
        )?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let done: u32 = tx.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations WHERE namespace = ?1",
            [namespace],
            |r| r.get(0),
        )?;
        let mut sorted: Vec<&Migration> = migrations.iter().filter(|m| m.version > done).collect();
        sorted.sort_by_key(|m| m.version);
        for m in sorted {
            tx.execute_batch(m.sql).with_context(|| format!("migration {namespace}/{}", m.version))?;
            tx.execute(
                "INSERT INTO schema_migrations (namespace, version, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![namespace, m.version, crate::now()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records a failure that must not propagate (e.g. inside a hook).
    pub fn log_error(&self, origin: &str, message: &str) {
        if let Ok(conn) = self.conn() {
            let _ = conn.execute(
                "INSERT INTO errors (ts, origin, message) VALUES (?1, ?2, ?3)",
                rusqlite::params![crate::now(), origin, message],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let db = Db::open(&path).unwrap();
        Db::open(&path).unwrap(); // second open is a no-op
        let extra = [Migration { version: 1, sql: "CREATE TABLE x (a)" }];
        db.migrate("extra", &extra).unwrap();
        db.migrate("extra", &extra).unwrap();
        let n: u32 = db.conn().unwrap().query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0)).unwrap();
        assert_eq!(n as usize, CORE_MIGRATIONS.len() + 1); // every core migration once, plus the extra one once
    }
}
