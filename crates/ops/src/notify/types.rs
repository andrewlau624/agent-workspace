use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    /// The inbox item to open (or answer) when the notification is clicked.
    pub inbox_item_id: Option<String>,
}

/// Delivers one notification. The CLI uses `OsascriptNotifier`; the bundled app should supply its
/// own implementation on UNUserNotificationCenter, the only API with action buttons and click-through.
pub trait Notifier: Send + Sync {
    fn send(&self, notification: &Notification) -> Result<()>;
}
