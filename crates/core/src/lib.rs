//! Shared foundation for Agent Cockpit: paths, SQLite, enums, sessions, inbox, hook events.
//! Feature crates (learn, insight, agents, ops) depend on this and never on each other;
//! they share data through the one SQLite database.
pub mod archive;
pub mod automation;
pub mod attention;
pub mod artifacts;
pub mod canvas;
pub mod changes;
pub mod db;
pub mod env;
pub mod hook;
pub mod inbox;
pub mod lifecycle;
pub mod nav;
pub mod next_turn;
pub mod patch;
pub mod paths;
pub mod refs;
pub mod remedy;
pub mod project;
pub mod search;
pub mod session_links;
pub mod sessions;
pub mod tools;
pub mod types;

pub use db::Db;

/// RFC3339 UTC timestamp, the only time format stored in the database.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
