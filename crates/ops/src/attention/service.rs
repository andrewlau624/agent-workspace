use super::sources::OPS_SOURCES;
use crate::work_items::WorkItemService;
use anyhow::Result;
use cockpit_core::attention::{AttentionItem, AttentionService, AttentionSource, NotificationLevel, Subject, CORE_SOURCES};
use cockpit_core::sessions::SessionService;
use cockpit_core::Db;

/// The whole feed: the core sources, this crate's, and whatever the caller adds (the app adds
/// connector health). Marking a place seen also clears the unseen dot its own row keeps.
pub struct FeedService<'a> {
    db: &'a Db,
    extra: &'a [&'a dyn AttentionSource],
}

impl<'a> FeedService<'a> {
    pub fn new(db: &'a Db, extra: &'a [&'a dyn AttentionSource]) -> Self {
        Self { db, extra }
    }

    fn with<T>(&self, f: impl FnOnce(&AttentionService) -> Result<T>) -> Result<T> {
        let sources: Vec<&dyn AttentionSource> = CORE_SOURCES.iter().chain(OPS_SOURCES.iter()).chain(self.extra.iter()).copied().collect();
        f(&AttentionService::new(self.db, &sources))
    }

    pub fn list(&self) -> Result<Vec<AttentionItem>> {
        self.with(|feed| feed.list())
    }

    /// The user has `subject` open. A session's and a project's own "changed since seen" go with it.
    pub fn mark_seen(&self, subject: &Subject) -> Result<()> {
        self.with(|feed| feed.mark_seen(subject))?;
        match subject {
            Subject::Session { id } => SessionService::new(self.db).mark_seen(id),
            Subject::Project { id } => WorkItemService::new(self.db).mark_seen(id),
            Subject::Automation { .. } | Subject::Settings { .. } | Subject::App => Ok(()),
        }
    }

    /// The user cleared these items from the feed (`AttentionService::dismiss`).
    pub fn dismiss(&self, keys: &[String]) -> Result<()> {
        self.with(|feed| feed.dismiss(keys))
    }

    pub fn unannounced(&self) -> Result<Vec<AttentionItem>> {
        self.with(|feed| feed.unannounced())
    }

    pub fn mark_notified(&self, key: &str) -> Result<()> {
        self.with(|feed| feed.mark_notified(key))
    }

    pub fn notification_level(&self) -> Result<NotificationLevel> {
        self.with(|feed| feed.notification_level())
    }

    pub fn set_notification_level(&self, level: NotificationLevel) -> Result<()> {
        self.with(|feed| feed.set_notification_level(level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use cockpit_core::inbox::{InboxService, NewInboxItem};
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{Harness, InboxKind, SessionOrigin, SessionState};

    #[test]
    fn marking_a_session_seen_clears_its_feed_items_and_its_own_dot() {
        let (_dir, db) = test_db();
        let sessions = SessionService::new(&db);
        let put = |state| sessions.seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd: None, transcript_path: None }).unwrap();
        put(SessionState::Working);
        put(SessionState::Idle);
        InboxService::new(&db).create(NewInboxItem { kind: InboxKind::Notice, session_id: Some("s1".into()), work_item_id: None, title: "Built".into(), body: String::new(), payload: serde_json::json!({"level": "warning"}) }).unwrap();
        let feed = FeedService::new(&db, &[]);
        assert!(feed.list().unwrap()[0].needs_you && sessions.get("s1").unwrap().unwrap().changed_since_seen);
        feed.mark_seen(&Subject::Session { id: "s1".into() }).unwrap();
        assert!(!feed.list().unwrap()[0].needs_you && !sessions.get("s1").unwrap().unwrap().changed_since_seen);
        assert!(feed.mark_seen(&Subject::Session { id: "nope".into() }).is_err(), "an unknown place fails loudly");
    }
}
