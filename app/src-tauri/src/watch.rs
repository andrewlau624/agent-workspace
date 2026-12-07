//! Tells the UI when the database changed, so it refreshes within about a second.
//! Hooks, the CLI and other crates write from other processes; SQLite's
//! `PRAGMA data_version` moves whenever any other connection commits, which makes one
//! held connection plus a cheap poll enough (no file watcher, no extra process).
use crate::types::DB_CHANGED;
use cockpit_core::Db;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

const POLL: Duration = Duration::from_millis(250);

fn data_version(db: &Db) -> anyhow::Result<impl FnMut() -> anyhow::Result<i64>> {
    let conn = db.conn()?;
    Ok(move || Ok(conn.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))?))
}

pub fn spawn(app: AppHandle, db: Db) {
    std::thread::Builder::new()
        .name("db-watch".into())
        .spawn(move || {
            let mut read = match data_version(&db) {
                Ok(read) => read,
                Err(e) => {
                    db.log_error("app.watch", &format!("{e:#}"));
                    return;
                }
            };
            let mut last = read().unwrap_or(0);
            // A read that keeps failing is logged once, not four times a second into the `errors` table.
            let mut failing = false;
            loop {
                std::thread::sleep(POLL);
                match read() {
                    Ok(v) if v != last => {
                        last = v;
                        failing = false;
                        // The app's own writes use other connections, so they land here too.
                        let _ = app.emit(DB_CHANGED, v);
                    }
                    Ok(_) => failing = false,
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
