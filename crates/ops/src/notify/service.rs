use super::types::{Notification, Notifier};
use crate::exec;
use anyhow::{ensure, Result};
use cockpit_core::inbox::{InboxItem, InboxService};
use cockpit_core::types::InboxKind;
use cockpit_core::Db;
use std::process::Command;
use std::sync::Mutex;

/// Posts through `osascript -e 'display notification'`.
///
/// Why this one: it works from any unbundled process (CLI, `tauri dev`) with no dependency and no
/// permission prompt of its own. The alternatives need more: `mac-notification-sys` wraps the
/// NSUserNotification API Apple deprecated in macOS 11 and has to borrow another app's bundle id;
/// UNUserNotificationCenter (`user-notify`, `mac-usernotifications`) requires a signed, bundled
/// .app. The cost: the banner is attributed to Script Editor, has no action buttons, and clicking
/// it cannot open the inbox item. The app replaces this through the `Notifier` trait.
pub struct OsascriptNotifier;

// Title and body travel as argv, never spliced into the script, so their content cannot inject AppleScript.
const SCRIPT: &str = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv) sound name \"default\"\nend run";

impl Notifier for OsascriptNotifier {
    fn send(&self, n: &Notification) -> Result<()> {
        let out = exec::run(Command::new("osascript").args(["-e", SCRIPT, &n.title, &n.body]), Some(std::time::Duration::from_secs(10)))?;
        ensure!(out.success(), "osascript failed (exit {:?}): {}", out.code, out.stderr.trim());
        Ok(())
    }
}

/// Records what would have been shown.
#[derive(Default)]
pub struct FakeNotifier {
    pub sent: Mutex<Vec<Notification>>,
}

impl Notifier for FakeNotifier {
    fn send(&self, n: &Notification) -> Result<()> {
        self.sent.lock().expect("fake notifier lock").push(n.clone());
        Ok(())
    }
}

pub struct NotifyService<'a> {
    db: &'a Db,
    notifier: &'a dyn Notifier,
}

/// The banner's title for an item a running session is blocked on; `None` for everything else.
/// The same rule as the app's inbox (`blocksSession` in `InboxView.tsx`): a permission, a question,
/// a decision, or a harness notice that a session is waiting for input (it carries `notification_type`).
fn heading(item: &InboxItem) -> Option<String> {
    let lead = match item.kind {
        InboxKind::Question => "Question",
        InboxKind::Permission => "Permission needed",
        InboxKind::Decision => "Decision needed",
        InboxKind::Notice if item.session_id.is_some() && item.payload.get("notification_type").is_some_and(|t| t.is_string()) => return Some(item.title.clone()),
        InboxKind::Notice | InboxKind::Learning | InboxKind::Digest => return None,
    };
    Some(format!("{lead}: {}", item.title))
}

impl<'a> NotifyService<'a> {
    pub fn new(db: &'a Db, notifier: &'a dyn Notifier) -> Self {
        Self { db, notifier }
    }

    /// Shows one notification. With an inbox item id, the item is marked notified once it was shown.
    pub fn send(&self, title: &str, body: &str, inbox_item_id: Option<&str>) -> Result<()> {
        let body: String = body.chars().take(240).collect();
        self.notifier.send(&Notification { title: title.to_owned(), body, inbox_item_id: inbox_item_id.map(str::to_owned) })?;
        if let Some(id) = inbox_item_id {
            InboxService::new(self.db).mark_notified(id)?;
        }
        Ok(())
    }

    /// Notifies every open inbox item a session is blocked on that has not been announced yet.
    /// Anything else in the table never gets a banner. Returns how many were sent.
    pub fn drain(&self) -> Result<usize> {
        let mut sent = 0;
        for item in InboxService::new(self.db).unnotified()? {
            if let Some(title) = heading(&item) {
                self.send(&title, &item.body, Some(&item.id))?;
                sent += 1;
            }
        }
        Ok(sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use cockpit_core::inbox::NewInboxItem;

    #[test]
    fn drains_each_item_once() {
        let (_dir, db) = test_db();
        let inbox = InboxService::new(&db);
        let id = inbox.create(NewInboxItem { kind: InboxKind::Decision, session_id: None, work_item_id: None, title: "Push to main?".into(), body: "x".repeat(500), payload: serde_json::json!({}) }).unwrap();
        let fake = FakeNotifier::default();
        let svc = NotifyService::new(&db, &fake);
        assert_eq!(svc.drain().unwrap(), 1);
        assert_eq!(svc.drain().unwrap(), 0);
        let sent = fake.sent.lock().unwrap();
        assert_eq!((sent.len(), sent[0].title.as_str(), sent[0].body.len(), sent[0].inbox_item_id.as_deref()), (1, "Decision needed: Push to main?", 240, Some(id.as_str())));
        assert!(inbox.get(&id).unwrap().unwrap().notified_at.is_some());
    }

    #[test]
    fn a_failed_send_leaves_the_item_pending() {
        struct Broken;
        impl Notifier for Broken {
            fn send(&self, _: &Notification) -> Result<()> {
                anyhow::bail!("no display")
            }
        }
        let (_dir, db) = test_db();
        InboxService::new(&db).create(NewInboxItem { kind: InboxKind::Question, session_id: None, work_item_id: None, title: "t".into(), body: String::new(), payload: serde_json::json!({}) }).unwrap();
        assert!(NotifyService::new(&db, &Broken).drain().is_err());
        assert_eq!(InboxService::new(&db).unnotified().unwrap().len(), 1);
    }

    #[test]
    fn only_items_a_session_is_blocked_on_get_a_banner() {
        let (_dir, db) = test_db();
        let inbox = InboxService::new(&db);
        let new = |kind, session: Option<&str>, title: &str, payload| {
            inbox.create(NewInboxItem { kind, session_id: session.map(str::to_owned), work_item_id: None, title: title.into(), body: String::new(), payload }).unwrap()
        };
        new(InboxKind::Permission, Some("s1"), "Bash in app", serde_json::json!({}));
        new(InboxKind::Question, Some("s1"), "Which one?", serde_json::json!({}));
        new(InboxKind::Notice, Some("s1"), "Waiting for you in app", serde_json::json!({"source": "hook", "notification_type": "idle_prompt"}));
        new(InboxKind::Notice, Some("s1"), "Build finished", serde_json::json!({"source": "mcp", "level": "info"}));
        new(InboxKind::Notice, None, "Workflow nightly failed", serde_json::json!({"workflow": "nightly"}));
        new(InboxKind::Learning, None, "A rule to review", serde_json::json!({}));
        new(InboxKind::Digest, None, "Brag digest", serde_json::json!({}));
        let fake = FakeNotifier::default();
        let svc = NotifyService::new(&db, &fake);
        assert_eq!(svc.drain().unwrap(), 3);
        assert_eq!(svc.drain().unwrap(), 0);
        // Items created in the same second come in id order, so compare as a set.
        let mut titles: Vec<String> = fake.sent.lock().unwrap().iter().map(|n| n.title.clone()).collect();
        titles.sort();
        assert_eq!(titles, vec!["Permission needed: Bash in app", "Question: Which one?", "Waiting for you in app"]);
    }
}
