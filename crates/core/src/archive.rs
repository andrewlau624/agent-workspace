//! Putting sessions and work items away without deleting them, and hiding rows from "Recent".
//! Archived rows keep everything; the default lists (`SessionService::list`, the work item list) skip them.
use crate::types::{ArchiveReason, ArchivedBy, SessionState};
use crate::Db;
use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archivable {
    Session,
    WorkItem,
}

const HIDDEN_RECENTS: &str = "recents.hidden";

pub struct ArchiveService<'a> {
    db: &'a Db,
}

impl<'a> ArchiveService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Puts the row away. `by` and `reason` are kept on a session only (`sessions.archived_by`, `archive_reason`): a
    /// rule gives its reason and archives sessions; the user gives none.
    pub fn archive(&self, kind: Archivable, id: &str, by: ArchivedBy, reason: Option<ArchiveReason>) -> Result<()> {
        anyhow::ensure!((by == ArchivedBy::Rule) == reason.is_some(), "an archive by {by} {} a reason", if by == ArchivedBy::Rule { "needs" } else { "has no" });
        anyhow::ensure!(by == ArchivedBy::User || kind == Archivable::Session, "a rule archives sessions only");
        let n = match kind {
            Archivable::Session => self.db.conn()?.execute("UPDATE sessions SET archived_at = ?2, archived_by = ?3, archive_reason = ?4 WHERE id = ?1", params![id, crate::now(), by, reason])?,
            Archivable::WorkItem => self.db.conn()?.execute("UPDATE work_items SET archived_at = ?2 WHERE id = ?1", params![id, crate::now()])?,
        };
        anyhow::ensure!(n == 1, "nothing to archive with id {id}");
        Ok(())
    }

    /// The rule's archive: puts a session away only if it still rests (idle or done), is not archived, and, for
    /// `MergedUntouched`, the user has still not written to it or restored it. All of that is decided in the one UPDATE, so a chat the
    /// user archived or wrote to after the sweep read it stays as it is. Returns whether the session was archived.
    pub fn archive_by_rule(&self, session_id: &str, reason: ArchiveReason) -> Result<bool> {
        let untouched = if reason == ArchiveReason::MergedUntouched { "AND user_sent_at IS NULL AND restored_at IS NULL" } else { "" };
        let n = self.db.conn()?.execute(
            &format!("UPDATE sessions SET archived_at = ?2, archived_by = ?3, archive_reason = ?4 WHERE id = ?1 AND archived_at IS NULL AND state IN (?5, ?6) {untouched}"),
            params![session_id, crate::now(), ArchivedBy::Rule, reason, SessionState::Idle, SessionState::Done],
        )?;
        Ok(n == 1)
    }

    pub fn unarchive(&self, kind: Archivable, id: &str) -> Result<()> {
        let n = match kind {
            // The user bringing a chat back is the user touching it: `restored_at` keeps the sweep from archiving it again.
            Archivable::Session => self.db.conn()?.execute("UPDATE sessions SET archived_at = NULL, archived_by = NULL, archive_reason = NULL, restored_at = ?2 WHERE id = ?1", params![id, crate::now()])?,
            Archivable::WorkItem => self.db.conn()?.execute("UPDATE work_items SET archived_at = NULL WHERE id = ?1", [id])?,
        };
        anyhow::ensure!(n == 1, "nothing to archive with id {id}");
        Ok(())
    }

    /// Brings back a session a rule archived (a linked pull request reopened, the user wrote to it). One the user
    /// archived stays archived. Returns whether it was restored.
    pub fn restore_by_rule(&self, session_id: &str) -> Result<bool> {
        let n = self.db.conn()?.execute("UPDATE sessions SET archived_at = NULL, archived_by = NULL, archive_reason = NULL WHERE id = ?1 AND archived_by = ?2", params![session_id, ArchivedBy::Rule])?;
        Ok(n == 1)
    }

    /// Rows hidden from "Recent": key (`session:<id>` or `item:<id>`) → when it was hidden.
    /// The UI shows a row again once it has changed after that time. Hiding does not archive.
    pub fn hidden_recents(&self) -> Result<BTreeMap<String, String>> {
        let raw: Option<String> = self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [HIDDEN_RECENTS], |r| r.get(0)).optional()?;
        raw.map(|v| serde_json::from_str(&v).with_context(|| format!("kv `{HIDDEN_RECENTS}` is not a JSON map"))).transpose().map(Option::unwrap_or_default)
    }

    pub fn hide_recent(&self, key: &str) -> Result<()> {
        let mut hidden = self.hidden_recents()?;
        hidden.insert(key.to_owned(), crate::now());
        self.db.conn()?.execute(
            "INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            params![HIDDEN_RECENTS, serde_json::to_string(&hidden)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSeen, SessionService};
    use crate::types::{ArchiveReason, Harness, SessionOrigin, SessionState};

    #[test]
    fn a_corrupt_hidden_recents_list_is_an_error_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let archive = ArchiveService::new(&db);
        assert!(archive.hidden_recents().unwrap().is_empty());
        archive.hide_recent("session:a").unwrap();
        assert_eq!(archive.hidden_recents().unwrap().keys().collect::<Vec<_>>(), ["session:a"]);
        db.conn().unwrap().execute("UPDATE kv SET v = 'not json' WHERE k = ?1", [HIDDEN_RECENTS]).unwrap();
        assert!(format!("{:#}", archive.hidden_recents().unwrap_err()).contains("is not a JSON map"));
    }

    #[test]
    fn archived_things_leave_the_default_list_and_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let sessions = SessionService::new(&db);
        let now = crate::now();
        db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('w1', 'manual', 'Project', 'open', ?1, ?1)", [&now]).unwrap();
        for id in ["loose", "in-project"] {
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        }
        sessions.set_field("in-project", "work_item_id", Some("w1")).unwrap();
        let ids = |list: Vec<crate::sessions::Session>| { let mut v: Vec<String> = list.into_iter().map(|s| s.id).collect(); v.sort(); v };
        let archive = ArchiveService::new(&db);

        archive.archive(Archivable::Session, "loose", crate::types::ArchivedBy::User, None).unwrap();
        assert_eq!(ids(sessions.list(None, 10).unwrap()), ["in-project"]);
        assert_eq!(ids(sessions.list_archived().unwrap()), ["loose"]);
        assert!(sessions.get("loose").unwrap().is_some(), "an archived session can still be opened");

        // A session goes away with its archived project, without being archived itself.
        archive.archive(Archivable::WorkItem, "w1", crate::types::ArchivedBy::User, None).unwrap();
        assert!(sessions.list(None, 10).unwrap().is_empty());
        assert_eq!(ids(sessions.list_archived().unwrap()), ["loose"]);

        archive.unarchive(Archivable::WorkItem, "w1").unwrap();
        archive.unarchive(Archivable::Session, "loose").unwrap();
        assert_eq!(ids(sessions.list(None, 10).unwrap()), ["in-project", "loose"]);
        assert!(archive.archive(Archivable::Session, "nope", crate::types::ArchivedBy::User, None).is_err());
    }

    #[test]
    fn only_an_archive_by_a_rule_is_undone_on_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let sessions = SessionService::new(&db);
        for id in ["auto", "mine"] {
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        }
        let archive = ArchiveService::new(&db);
        archive.archive(Archivable::Session, "auto", ArchivedBy::Rule, Some(ArchiveReason::FinishedStale)).unwrap();
        archive.archive(Archivable::Session, "mine", ArchivedBy::User, None).unwrap();
        let record = |id: &str| sessions.get(id).unwrap().unwrap().archive.map(|a| (a.by, a.reason));
        assert_eq!((record("auto"), record("mine")), (Some((ArchivedBy::Rule, Some(ArchiveReason::FinishedStale))), Some((ArchivedBy::User, None))));

        assert!(!archive.restore_by_rule("mine").unwrap());
        assert!(archive.restore_by_rule("auto").unwrap());
        assert_eq!((record("auto"), record("mine").map(|r| r.0)), (None, Some(ArchivedBy::User)));

        // The user writing to a chat stamps it and restores a rule's archive only.
        archive.archive(Archivable::Session, "auto", ArchivedBy::Rule, Some(ArchiveReason::MergedUntouched)).unwrap();
        sessions.user_sent("auto").unwrap();
        sessions.user_sent("mine").unwrap();
        assert_eq!((record("auto"), record("mine").map(|r| r.0)), (None, Some(ArchivedBy::User)));
        assert!(sessions.get("auto").unwrap().unwrap().user_sent_at.is_some());
        assert!(sessions.user_sent("nope").is_err());

        // A rule needs a reason, the user gives none, and a rule only archives sessions.
        assert!(archive.archive(Archivable::Session, "auto", ArchivedBy::Rule, None).is_err());
        assert!(archive.archive(Archivable::Session, "auto", ArchivedBy::User, Some(ArchiveReason::FinishedStale)).is_err());
        assert!(archive.archive(Archivable::WorkItem, "w1", ArchivedBy::Rule, Some(ArchiveReason::FinishedStale)).is_err());
    }

    #[test]
    fn a_rule_archives_only_a_resting_session_nobody_archived_or_wrote_to_since() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let sessions = SessionService::new(&db);
        for (id, state) in [("idle", SessionState::Idle), ("busy", SessionState::Working), ("mine", SessionState::Idle), ("written", SessionState::Idle)] {
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd: None, transcript_path: None }).unwrap();
        }
        let archive = ArchiveService::new(&db);
        archive.archive(Archivable::Session, "mine", ArchivedBy::User, None).unwrap();
        sessions.user_sent("written").unwrap();
        let by = |id: &str| sessions.get(id).unwrap().unwrap().archive.map(|a| a.by);
        assert!(!archive.archive_by_rule("busy", ArchiveReason::FinishedStale).unwrap(), "working");
        assert!(!archive.archive_by_rule("mine", ArchiveReason::FinishedStale).unwrap());
        assert_eq!(by("mine"), Some(ArchivedBy::User), "the user's archive is never overwritten");
        assert!(!archive.archive_by_rule("written", ArchiveReason::MergedUntouched).unwrap(), "written to since the sweep read it");
        assert!(archive.archive_by_rule("idle", ArchiveReason::MergedUntouched).unwrap());
        assert_eq!(by("idle"), Some(ArchivedBy::Rule));
        assert!(!archive.archive_by_rule("idle", ArchiveReason::MergedUntouched).unwrap(), "not twice");
    }

    #[test]
    fn hiding_a_recent_row_is_remembered_and_archives_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let sessions = SessionService::new(&db);
        sessions.seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        let archive = ArchiveService::new(&db);
        assert!(archive.hidden_recents().unwrap().is_empty());
        archive.hide_recent("session:s1").unwrap();
        archive.hide_recent("item:w1").unwrap();
        let hidden = archive.hidden_recents().unwrap();
        assert_eq!(hidden.keys().collect::<Vec<_>>(), ["item:w1", "session:s1"]);
        assert_eq!(sessions.list(None, 10).unwrap().len(), 1);
    }
}
