//! Tells the UI which tables changed, so it refreshes only the views that read them, within about a second.
//! Hooks, the CLI and other crates write from other processes; SQLite's `PRAGMA data_version` moves whenever
//! any other connection commits, which makes one held connection plus a cheap poll enough (no file watcher, no
//! extra process). Only when it moves is the small `changes` table read (cockpit_core::changes), and an event is
//! sent only when some table's rows actually changed.
use crate::types::{DbChanged, DB_CHANGED};
use cockpit_core::changes::{self, Versions};
use cockpit_core::Db;
use rusqlite::Connection;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

const POLL: Duration = Duration::from_millis(250);

/// What the watcher last saw.
struct Seen {
    data_version: i64,
    versions: Versions,
}

fn data_version(conn: &Connection) -> anyhow::Result<i64> {
    Ok(conn.query_row("PRAGMA data_version", [], |r| r.get(0))?)
}

impl Seen {
    fn read(conn: &Connection) -> anyhow::Result<Self> {
        Ok(Seen { data_version: data_version(conn)?, versions: changes::versions(conn)? })
    }

    /// The topics that changed since the last call; empty when nothing did.
    fn poll(&mut self, conn: &Connection) -> anyhow::Result<Vec<String>> {
        let now = data_version(conn)?;
        if now == self.data_version {
            return Ok(vec![]);
        }
        let versions = changes::versions(conn)?;
        let topics = changes::changed(&self.versions, &versions);
        *self = Seen { data_version: now, versions };
        Ok(topics)
    }
}

pub fn spawn(app: AppHandle, db: Db) {
    std::thread::Builder::new()
        .name("db-watch".into())
        .spawn(move || {
            // Its own connection: `data_version` counts commits by other connections, the app's own pooled ones included.
            let start = db.dedicated().and_then(|conn| Ok((Seen::read(&conn)?, conn)));
            let (mut seen, conn) = match start {
                Ok(started) => started,
                Err(e) => {
                    db.log_error("app.watch", &format!("{e:#}"));
                    return;
                }
            };
            // A read that keeps failing is logged once, not four times a second into the `errors` table.
            let mut failing = false;
            loop {
                std::thread::sleep(POLL);
                match seen.poll(&conn) {
                    Ok(topics) => {
                        failing = false;
                        if topics.is_empty() {
                            continue;
                        }
                        if let Err(e) = app.emit(DB_CHANGED, DbChanged { topics }) {
                            db.log_error("app.watch", &format!("emit {DB_CHANGED}: {e:#}"));
                        }
                    }
                    Err(e) if !failing => {
                        failing = true;
                        db.log_error("app.watch", &format!("{e:#}"));
                    }
                    Err(_) => {}
                }
            }
        })
        .expect("spawn db-watch thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_tables_another_connection_changed_and_nothing_for_a_no_op_write() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let watcher = db.dedicated().unwrap();
        let mut seen = Seen::read(&watcher).unwrap();
        assert!(seen.poll(&watcher).unwrap().is_empty());

        let writer = db.conn().unwrap();
        writer.execute("INSERT INTO inbox_items (id, kind, state, title, body, payload, created_at) VALUES ('i', 'question', 'open', 't', '', '{}', 'now')", []).unwrap();
        assert_eq!(seen.poll(&watcher).unwrap(), vec!["inbox_items".to_string()]);

        // A conditional update that matches nothing commits nothing: no event.
        writer.execute("UPDATE inbox_items SET title = 't' WHERE id = 'i' AND title IS NOT 't'", []).unwrap();
        assert!(seen.poll(&watcher).unwrap().is_empty());
    }
}
