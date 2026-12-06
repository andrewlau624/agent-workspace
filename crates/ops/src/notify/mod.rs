//! macOS notifications for inbox items.
pub mod service;
pub mod types;

pub use service::{FakeNotifier, NotifyService, OsascriptNotifier};
pub use types::{Notification, Notifier};
