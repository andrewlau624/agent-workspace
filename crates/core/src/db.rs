use anyhow::{Context, Result};
use rusqlite::Connection;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One numbered SQL script. Each crate owns a namespace and its own list.
pub struct Migration {
    pub version: u32,
    pub sql: &'static str,
}

/// Errors unless `migrations` are numbered exactly 1..=n in list order. `Db::migrate` only applies versions above
/// the highest one already applied, so a duplicate, gap filled later, or out-of-order number would be skipped
/// silently on existing databases. Each crate's tests call this on its lists.
pub fn check_contiguous(namespace: &str, migrations: &[Migration]) -> Result<()> {
    for (i, m) in migrations.iter().enumerate() {
        let want = i as u32 + 1;
        anyhow::ensure!(m.version == want, "migration list {namespace}: entry {} has version {}, expected {want}", i + 1, m.version);
    }
    Ok(())
}

pub const CORE_MIGRATIONS: &[Migration] = &[
    Migration { version: 1, sql: include_str!("../migrations/001_core.sql") },
    Migration { version: 2, sql: include_str!("../migrations/002_canvas.sql") },
    Migration { version: 3, sql: include_str!("../migrations/003_archive.sql") },
    Migration { version: 4, sql: include_str!("../migrations/004_projects.sql") },
    Migration { version: 5, sql: include_str!("../migrations/005_seen.sql") },
    Migration { version: 6, sql: include_str!("../migrations/006_source_state.sql") },
    Migration { version: 7, sql: include_str!("../migrations/007_lifecycle.sql") },
    Migration { version: 8, sql: include_str!("../migrations/008_attention.sql") },
    Migration { version: 9, sql: include_str!("../migrations/009_changes.sql") },
    Migration { version: 10, sql: include_str!("../migrations/010_running_call.sql") },
    Migration { version: 11, sql: include_str!("../migrations/011_session_links.sql") },
    Migration { version: 12, sql: include_str!("../migrations/012_attention_dismissed.sql") },
    Migration { version: 13, sql: include_str!("../migrations/013_drop_canvas.sql") },
    Migration { version: 14, sql: include_str!("../migrations/014_session_states.sql") },
    Migration { version: 15, sql: include_str!("../migrations/015_chat_tidy.sql") },
    Migration { version: 16, sql: include_str!("../migrations/016_session_restored.sql") },
];

/// Idle connections kept per `Db` for reuse; more can be open at once, the extra ones close when dropped.
const IDLE: usize = 8;
/// Statements each connection keeps prepared (`prepare_cached`).
const STATEMENTS: usize = 64;

/// Handle to the database file. Cheap to clone (clones share one pool). `conn` hands out a connection (WAL + busy
/// timeout) that goes back to the pool when dropped, so hooks, the CLI and the app write concurrently without
/// reopening the file and re-running the pragmas on every call, and `prepare_cached` statements survive between calls.
#[derive(Clone)]
pub struct Db {
    path: PathBuf,
    idle: Arc<Mutex<Vec<Connection>>>,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db").field("path", &self.path).finish()
    }
}

/// A pooled connection: derefs to `rusqlite::Connection` and returns to its `Db`'s pool when dropped, unless a
/// transaction is still open on it.
pub struct Conn {
    conn: Option<Connection>,
    idle: Arc<Mutex<Vec<Connection>>>,
}

impl Deref for Conn {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("connection present until drop")
    }
}

impl DerefMut for Conn {
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn.as_mut().expect("connection present until drop")
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else { return };
        if !conn.is_autocommit() {
            return; // a transaction left open by the holder; closing the connection rolls it back
        }
        // A poisoned pool only means another holder panicked mid-push; the Vec itself is still sound.
        let mut idle = self.idle.lock().unwrap_or_else(|p| p.into_inner());
        if idle.len() < IDLE {
            idle.push(conn);
        }
    }
}

impl Db {
    /// Opens (creating if needed) and applies the core migrations.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let db = Db { path: path.to_path_buf(), idle: Arc::default() };
        db.migrate("core", CORE_MIGRATIONS)?;
        Ok(db)
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&crate::paths::db_path())
    }

    /// A connection from the pool, or a new one when none is idle.
    pub fn conn(&self) -> Result<Conn> {
        let pooled = self.idle.lock().unwrap_or_else(|p| p.into_inner()).pop();
        let conn = match pooled {
            Some(conn) => conn,
            None => self.open_conn()?,
        };
        Ok(Conn { conn: Some(conn), idle: self.idle.clone() })
    }

    /// A connection of its own, never pooled: for state that belongs to one holder (`PRAGMA data_version` counts
    /// commits by *other* connections, so a watcher must not share its connection).
    pub fn dedicated(&self) -> Result<Connection> {
        self.open_conn()
    }

    fn open_conn(&self) -> Result<Connection> {
        let conn = Connection::open(&self.path).with_context(|| format!("open {}", self.path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // Keep the WAL file from staying at its high-water mark after a checkpoint.
        conn.pragma_update(None, "journal_size_limit", 64 * 1024 * 1024)?;
        conn.set_prepared_statement_cache_capacity(STATEMENTS);
        Ok(conn)
    }

    /// Applies the migrations of one namespace that have not run yet, in version order.
    pub fn migrate(&self, namespace: &str, migrations: &[Migration]) -> Result<()> {
        // Its own connection: migration scripts may change connection state that must not leak into the pool.
        let mut conn = self.open_conn()?;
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
        let applied = !sorted.is_empty();
        for m in sorted {
            tx.execute_batch(m.sql).with_context(|| format!("migration {namespace}/{}", m.version))?;
            tx.execute(
                "INSERT INTO schema_migrations (namespace, version, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![namespace, m.version, crate::now()],
            )?;
        }
        if applied {
            crate::changes::track_tables(&tx)?;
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
    fn core_migration_versions_are_contiguous() {
        check_contiguous("core", CORE_MIGRATIONS).unwrap();
    }

    #[test]
    fn non_contiguous_migration_versions_are_rejected() {
        let m = |version| Migration { version, sql: "" };
        assert!(check_contiguous("t", &[]).is_ok());
        assert!(check_contiguous("t", &[m(1), m(2)]).is_ok());
        assert!(check_contiguous("t", &[m(1), m(1)]).is_err(), "duplicate");
        assert!(check_contiguous("t", &[m(1), m(3)]).is_err(), "gap");
        assert!(check_contiguous("t", &[m(2), m(1)]).is_err(), "out of order");
        assert!(check_contiguous("t", &[m(0)]).is_err(), "starts at 1");
    }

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

    #[test]
    fn chats_that_exist_when_chat_tidy_arrives_are_not_marked_never_written_to() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db { path: dir.path().join("t.db"), idle: Arc::default() };
        db.migrate("core", &CORE_MIGRATIONS[..14]).unwrap();
        db.conn().unwrap().execute("INSERT INTO sessions (id, harness, origin, state, started_at, updated_at) VALUES ('old', 'claude_code', 'app', 'idle', '2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z')", []).unwrap();
        db.migrate("core", CORE_MIGRATIONS).unwrap();
        let sent: Option<String> = db.conn().unwrap().query_row("SELECT user_sent_at FROM sessions WHERE id = 'old'", [], |r| r.get(0)).unwrap();
        assert_eq!(sent.as_deref(), Some("2026-01-01T00:00:00Z"));
    }

    #[test]
    fn connections_are_reused_and_open_transactions_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let handle = |c: &Connection| unsafe { c.handle() } as usize; // identity only, never dereferenced
        let first = handle(&db.conn().unwrap());
        assert_eq!(handle(&db.conn().unwrap()), first, "a dropped connection is handed out again");
        let clone = db.clone();
        assert_eq!(handle(&clone.conn().unwrap()), first, "clones share the pool");

        let mut held = db.conn().unwrap();
        let other = db.conn().unwrap();
        assert_ne!(handle(&other), handle(&held), "two holders get two connections");
        let tx = held.transaction().unwrap();
        tx.execute("INSERT INTO errors (ts, origin, message) VALUES ('t', 'o', 'm')", []).unwrap();
        std::mem::forget(tx); // leave the transaction open on `held`
        let leaked = handle(&held);
        drop(held);
        drop(other);
        assert_ne!(handle(&db.conn().unwrap()), leaked, "a connection with an open transaction is not pooled");
        let n: i64 = db.conn().unwrap().query_row("SELECT COUNT(*) FROM errors", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "the abandoned transaction rolled back");
    }
}
