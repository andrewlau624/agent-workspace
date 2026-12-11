use super::types::{Notification, Notifier};
use crate::exec;
use anyhow::{ensure, Result};
use crate::attention::FeedService;
use cockpit_core::attention::AttentionSource;
use cockpit_core::inbox::InboxService;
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
    feed: FeedService<'a>,
}

impl<'a> NotifyService<'a> {
    /// `extra`: attention sources beyond the core and ops ones (the app's connector health).
    pub fn new(db: &'a Db, notifier: &'a dyn Notifier, extra: &'a [&'a dyn AttentionSource]) -> Self {
        Self { db, notifier, feed: FeedService::new(db, extra) }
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

    /// One banner per item of the attention feed that is heavy enough and not announced yet
    /// (`AttentionService::unannounced`): blockers, failures, warnings; never plain information.
    /// Returns how many were sent.
    pub fn drain(&self) -> Result<usize> {
        let mut sent = 0;
        for item in self.feed.unannounced()? {
            self.send(&item.title, &item.reason, item.inbox_item_id.as_deref())?;
            self.feed.mark_notified(&item.key)?;
            sent += 1;
        }
        Ok(sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use cockpit_core::inbox::NewInboxItem;
    use cockpit_core::types::InboxKind;

    /// A service past its first pass: what is created from now on is news.
    fn started<'a>(db: &'a Db, notifier: &'a dyn Notifier) -> NotifyService<'a> {
        let svc = NotifyService::new(db, notifier, &[]);
        assert_eq!(svc.drain().unwrap(), 0, "the first pass only starts the clock");
        db.conn().unwrap().execute("UPDATE kv SET v = '2000-01-01T00:00:00Z' WHERE k = 'attention.banners_since'", []).unwrap();
        svc
    }

    #[test]
    fn drains_each_item_once() {
        let (_dir, db) = test_db();
        let fake = FakeNotifier::default();
        let svc = started(&db, &fake);
        let inbox = InboxService::new(&db);
        let id = inbox.create(NewInboxItem { kind: InboxKind::Decision, session_id: None, work_item_id: None, title: "Push to main?".into(), body: "x".repeat(500), payload: serde_json::json!({}) }).unwrap();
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
        let svc = started(&db, &Broken);
        InboxService::new(&db).create(NewInboxItem { kind: InboxKind::Question, session_id: None, work_item_id: None, title: "t".into(), body: String::new(), payload: serde_json::json!({}) }).unwrap();
        assert!(svc.drain().is_err());
        assert_eq!(InboxService::new(&db).unnotified().unwrap().len(), 1);
        assert_eq!(FeedService::new(&db, &[]).unannounced().unwrap().len(), 1);
    }

    #[test]
    fn every_kind_of_news_that_warrants_it_gets_a_banner() {
        let (_dir, db) = test_db();
        let fake = FakeNotifier::default();
        let svc = started(&db, &fake);
        let inbox = InboxService::new(&db);
        let new = |kind, session: Option<&str>, title: &str, payload| {
            inbox.create(NewInboxItem { kind, session_id: session.map(str::to_owned), work_item_id: None, title: title.into(), body: String::new(), payload }).unwrap()
        };
        new(InboxKind::Permission, Some("s1"), "Bash in app", serde_json::json!({}));
        new(InboxKind::Question, Some("s1"), "Which one?", serde_json::json!({}));
        new(InboxKind::Notice, Some("s1"), "Waiting for you in app", serde_json::json!({"source": "hook", "notification_type": "idle_prompt", "level": "attention"}));
        new(InboxKind::Notice, Some("s1"), "Build finished", serde_json::json!({"source": "mcp", "level": "info"}));
        new(InboxKind::Notice, Some("s1"), "Deploy broke", serde_json::json!({"source": "mcp", "level": "error"}));
        new(InboxKind::Learning, None, "A rule to review", serde_json::json!({}));
        new(InboxKind::Digest, None, "Brag digest", serde_json::json!({}));
        db.conn().unwrap().execute("INSERT INTO workflow_runs (id, workflow, reason, status, error, started_at, scope_key) VALUES ('r1', 'nightly', 'schedule', 'failed', 'tests failed', ?1, '')", [cockpit_core::now()]).unwrap();
        cockpit_core::attention::record_problem(&db, "session.place", &cockpit_core::remedy::Problem::plain("acme/web has no clone"), Some("s1"), None).unwrap();
        // A background job's fault is a diagnostic, never a banner.
        db.log_error("daemon.run", "the scheduler crashed");
        assert_eq!(svc.drain().unwrap(), 6);
        assert_eq!(svc.drain().unwrap(), 0);
        let mut titles: Vec<String> = fake.sent.lock().unwrap().iter().map(|n| n.title.clone()).collect();
        titles.sort();
        assert_eq!(titles, vec!["Automation failed: nightly", "Deploy broke", "Permission needed: Bash in app", "Question: Which one?", "Waiting for you in app", "acme/web has no clone"]);
    }
}
