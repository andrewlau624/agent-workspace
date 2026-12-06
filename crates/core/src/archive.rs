//! Putting sessions and work items away without deleting them, and hiding rows from "Recent".
//! Archived rows keep everything; the default lists (`SessionService::list`, the work item list) skip them.
use crate::Db;
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archivable {
    Session,
    WorkItem,
}

impl Archivable {
    fn table(self) -> &'static str {
        match self {
            Archivable::Session => "sessions",
            Archivable::WorkItem => "work_items",
        }
    }
}

const HIDDEN_RECENTS: &str = "recents.hidden";

pub struct ArchiveService<'a> {
    db: &'a Db,
}

impl<'a> ArchiveService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn archive(&self, kind: Archivable, id: &str) -> Result<()> {
        self.set(kind, id, Some(crate::now()))
    }

    pub fn unarchive(&self, kind: Archivable, id: &str) -> Result<()> {
        self.set(kind, id, None)
    }

    fn set(&self, kind: Archivable, id: &str, at: Option<String>) -> Result<()> {
        let n = self.db.conn()?.execute(&format!("UPDATE {} SET archived_at = ?2 WHERE id = ?1", kind.table()), params![id, at])?;
        anyhow::ensure!(n == 1, "nothing to archive with id {id}");
        Ok(())
    }

    /// Rows hidden from "Recent": key (`session:<id>` or `item:<id>`) → when it was hidden.
    /// The UI shows a row again once it has changed after that time. Hiding does not archive.
    pub fn hidden_recents(&self) -> Result<BTreeMap<String, String>> {
        let raw: Option<String> = self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [HIDDEN_RECENTS], |r| r.get(0)).optional()?;
        Ok(raw.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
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
    use crate::types::{Harness, SessionOrigin, SessionState};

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

        archive.archive(Archivable::Session, "loose").unwrap();
        assert_eq!(ids(sessions.list(None, 10).unwrap()), ["in-project"]);
        assert_eq!(ids(sessions.list_archived().unwrap()), ["loose"]);
        assert!(sessions.get("loose").unwrap().is_some(), "an archived session can still be opened");

        // A session goes away with its archived project, without being archived itself.
        archive.archive(Archivable::WorkItem, "w1").unwrap();
        assert!(sessions.list(None, 10).unwrap().is_empty());
        assert_eq!(ids(sessions.list_archived().unwrap()), ["loose"]);

        archive.unarchive(Archivable::WorkItem, "w1").unwrap();
        archive.unarchive(Archivable::Session, "loose").unwrap();
        assert_eq!(ids(sessions.list(None, 10).unwrap()), ["in-project", "loose"]);
        assert!(archive.archive(Archivable::Session, "nope").is_err());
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
