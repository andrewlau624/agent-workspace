//! Shapes that exist only at the app boundary. Everything else crosses as the
//! `cockpit_core` structs themselves; app/src/types.ts mirrors both by hand.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    pub cockpit_home: String,
    pub db_path: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NotifyRequest {
    /// Inbox item the notification is about; it is marked notified once sent.
    pub item_id: Option<String>,
    pub title: String,
    pub body: String,
}

/// Event name the watcher emits when another connection changed the database.
pub const DB_CHANGED: &str = "cockpit://db-changed";
