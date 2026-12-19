use super::types::TidiedChat;
use crate::places::PlaceService;
use crate::work_items::types::UpstreamState;
use crate::work_items::WorkItem;
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Duration, Utc};
use cockpit_core::archive::ArchiveService;
use cockpit_core::inbox::InboxService;
use cockpit_core::sessions::{Session, SessionService};
use cockpit_core::types::{ArchiveReason, ArchivedBy, InboxState, SessionState, StartedBy};
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;
use std::path::PathBuf;

/// `kv` key: days a chat may sit finished before it is archived; 0 turns every rule off.
const ARCHIVE_AFTER_DAYS_KEY: &str = "chats.archive_after_days";
pub const DEFAULT_ARCHIVE_AFTER_DAYS: u32 = 7;
pub const MAX_ARCHIVE_AFTER_DAYS: u32 = 365;

/// Chats started by these were not typed to by the user, so (a fork is the user's own act: it shares its source's branch, so it
/// would read as merged the moment it is made) a done pull request with no message from them ends the chat.
const SIDE_CHATS: [StartedBy; 2] = [StartedBy::Child, StartedBy::Automation];

pub struct ChatTidyService<'a> {
    pub(super) db: &'a Db,
    places: PlaceService<'a>,
    /// Where the app makes a folder for each chat started without one (`cockpit_core::paths::scratch()`).
    pub(super) scratch: PathBuf,
}

impl<'a> ChatTidyService<'a> {
    /// `scratch`: where the app makes folders for chats started without one (`PlaceService`).
    pub fn new(db: &'a Db, scratch: PathBuf) -> Self {
        Self { db, places: PlaceService::new(db, scratch.clone()), scratch }
    }

    pub fn archive_after_days(&self) -> Result<u32> {
        let raw: Option<String> = self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [ARCHIVE_AFTER_DAYS_KEY], |r| r.get(0)).optional()?;
        raw.map_or(Ok(DEFAULT_ARCHIVE_AFTER_DAYS), |v| v.parse().with_context(|| format!("{ARCHIVE_AFTER_DAYS_KEY} holds `{v}`, not a number of days")))
    }

    pub fn set_archive_after_days(&self, days: u32) -> Result<u32> {
        ensure!(days <= MAX_ARCHIVE_AFTER_DAYS, "at most {MAX_ARCHIVE_AFTER_DAYS} days");
        self.db.conn()?.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", params![ARCHIVE_AFTER_DAYS_KEY, days.to_string()])?;
        Ok(days)
    }

    /// Archives every finished chat a rule covers, as of `now`. A chat that fails is logged (`errors`) and the rest go on.
    /// A chat is a candidate when it rests (idle or done), is not a project's, has no open inbox item, no retry pending, no
    /// background task and no child session at work.
    /// `MergedUntouched`: every pull request it is linked to is merged or closed, one merged, it was started by a child
    /// spawn, a workflow or a fork, and the user never wrote to it. `FinishedStale`: no pull request of it is open and it
    /// has had no activity for `chats.archive_after_days`. Archiving news is not sent: a child's worktree is removed by the
    /// children sweep, which reports one it had to keep.
    pub fn sweep(&self, now: DateTime<Utc>) -> Result<Vec<TidiedChat>> {
        let days = self.archive_after_days()?;
        if days == 0 {
            return Ok(vec![]);
        }
        let sessions = SessionService::new(self.db);
        let asking: HashSet<String> = InboxService::new(self.db).list(Some(InboxState::Open), None)?.into_iter().filter_map(|i| i.session_id).collect();
        // A chat still has work running for it: a child session of its own, or background tasks it started.
        let busy_parents = sessions.with_active_child()?;
        let mut tidied = vec![];
        for state in [SessionState::Idle, SessionState::Done] {
            for session in sessions.list(Some(state), u32::MAX)? {
                let retrying = session.stop.as_ref().is_some_and(|s| s.retry_at.is_some());
                if session.work_item_id.is_some() || asking.contains(&session.id) || retrying || !session.background_tasks.is_empty() || busy_parents.contains(&session.id) {
                    continue;
                }
                // The archive re-checks, in SQL, what the reading above assumed: a chat the user archived or wrote to meanwhile stays.
                let archived = self.reason(&session, now, days).and_then(|reason| match reason {
                    Some(reason) => ArchiveService::new(self.db).archive_by_rule(&session.id, reason).map(|archived| archived.then_some(reason)),
                    None => Ok(None),
                });
                match archived {
                    Ok(Some(reason)) => {
                        self.clean_scratch_logged(&session.id);
                        tidied.push(TidiedChat { session_id: session.id, reason });
                    }
                    Ok(None) => {}
                    Err(e) => self.db.log_error("chat_tidy.archive", &format!("{}: {e:#}", session.id)),
                }
            }
        }
        Ok(tidied)
    }

    /// A tracked pull request was reopened: the chats a rule archived because it was done come back. They are found the way
    /// the sweep judges them (`PlaceService::pull_requests`: links, a child's links, branch, project), not by direct link only.
    /// One the user archived stays archived. A chat that cannot be read is logged and the rest go on.
    pub fn restore_for_reopened(&self, pull_request_id: &str) -> Result<Vec<String>> {
        let mut back = vec![];
        for session in SessionService::new(self.db).list_archived()?.into_iter().filter(|s| s.archive.as_ref().is_some_and(|a| a.by == ArchivedBy::Rule)) {
            let restored = self.places.pull_requests(&session.id).and_then(|prs| match prs.iter().any(|pr| pr.id == pull_request_id) {
                true => ArchiveService::new(self.db).restore_by_rule(&session.id),
                false => Ok(false),
            });
            match restored {
                Ok(true) => back.push(session.id),
                Ok(false) => {}
                Err(e) => self.db.log_error("chat_tidy.restore", &format!("{}: {e:#}", session.id)),
            }
        }
        Ok(back)
    }

    fn reason(&self, session: &Session, now: DateTime<Utc>, days: u32) -> Result<Option<ArchiveReason>> {
        let parse = |name: &str, at: &str| DateTime::parse_from_rfc3339(at).with_context(|| format!("{name} `{at}`"));
        // A chat the user brought back from the Archive was touched then, whatever its last activity says.
        let restored = session.restored_at.as_deref().map(|at| parse("restored_at", at)).transpose()?;
        let last_touched = restored.into_iter().chain([parse("updated_at", &session.updated_at)?]).max().expect("two times at most, one at least");
        let stale = now.signed_duration_since(last_touched) >= Duration::days(days.into());
        let untouched = session.started_by.is_some_and(|by| SIDE_CHATS.contains(&by)) && session.user_sent_at.is_none() && restored.is_none();
        if !stale && !untouched {
            return Ok(None);
        }
        let prs = self.places.pull_requests(&session.id)?;
        let done = |pr: &WorkItem| matches!(pr.upstream_state, Some(UpstreamState::Merged | UpstreamState::Closed));
        let any_open = prs.iter().any(|pr| !done(pr));
        let any_merged = prs.iter().any(|pr| pr.upstream_state == Some(UpstreamState::Merged));
        Ok(if untouched && !any_open && any_merged {
            Some(ArchiveReason::MergedUntouched)
        } else if stale && !any_open {
            Some(ArchiveReason::FinishedStale)
        } else {
            None
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use cockpit_core::archive::Archivable;
    use cockpit_core::inbox::NewInboxItem;
    use cockpit_core::lifecycle::{Retry, RunningTask, SessionLifecycle, Stop};
    use cockpit_core::session_links::{LinkSource, SessionLinkService};
    use cockpit_core::sessions::LaunchedRow;
    use cockpit_core::types::{Harness, InboxKind, SessionOrigin, StopCause};
    use serde_json::json;

    struct Rig {
        dir: tempfile::TempDir,
        db: Db,
    }

    impl Rig {
        fn new() -> Self {
            let (dir, db) = test_db();
            Self { dir, db }
        }

        fn tidy(&self) -> ChatTidyService<'_> {
            ChatTidyService::new(&self.db, self.dir.path().join("scratch"))
        }

        fn chat(&self, id: &str, state: SessionState, started_by: StartedBy, work_item_id: Option<&str>) {
            let cwd = self.dir.path().to_str().unwrap();
            let row = LaunchedRow { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd, model: None, title: None, work_item_id, workspace_id: None, repo: None, branch: None, parent_session_id: None, started_by };
            SessionService::write_launched(&self.db.conn().unwrap(), &row).unwrap();
        }

        /// A tracked pull request of `o/app` in `state`, linked to the chat.
        fn pr(&self, session: &str, number: i64, state: UpstreamState) {
            self.db.conn().unwrap().execute(
                "INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, created_at, updated_at) VALUES (?1, 'github', 'pr', ?1, ?2, 'o/app', ?3, 'open', ?4, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                params![format!("pr{number}"), format!("https://github.com/o/app/pull/{number}"), number, state],
            ).unwrap();
            SessionLinkService::new(&self.db).record(session, &format!("https://github.com/o/app/pull/{number}"), LinkSource::Transcript, None).unwrap();
        }

        fn archived(&self, id: &str) -> Option<(ArchivedBy, Option<ArchiveReason>)> {
            SessionService::new(&self.db).get(id).unwrap().unwrap().archive.map(|a| (a.by, a.reason))
        }
    }

    /// Eight days on: past the seven-day default.
    fn later() -> DateTime<Utc> {
        Utc::now() + Duration::days(8)
    }

    #[test]
    fn a_side_chat_whose_pull_request_merged_and_was_never_written_to_is_archived_by_the_rule() {
        let rig = Rig::new();
        rig.chat("kid", SessionState::Idle, StartedBy::Child, None);
        rig.pr("kid", 1, UpstreamState::Merged);
        rig.pr("kid", 2, UpstreamState::Closed);
        let tidied = rig.tidy().sweep(Utc::now()).unwrap();
        assert_eq!(tidied, [TidiedChat { session_id: "kid".into(), reason: ArchiveReason::MergedUntouched }]);
        assert_eq!(rig.archived("kid"), Some((ArchivedBy::Rule, Some(ArchiveReason::MergedUntouched))));
        assert!(SessionService::new(&rig.db).list(None, 10).unwrap().is_empty());
        assert!(rig.tidy().sweep(Utc::now()).unwrap().is_empty(), "an archived chat is not archived twice");
    }

    #[test]
    fn a_finished_chat_with_no_open_pull_request_is_archived_once_it_has_been_quiet_for_the_set_days() {
        let rig = Rig::new();
        rig.chat("quiet", SessionState::Done, StartedBy::User, None);
        rig.chat("closed", SessionState::Idle, StartedBy::User, None);
        rig.pr("closed", 3, UpstreamState::Closed);
        assert!(rig.tidy().sweep(Utc::now() + Duration::days(6)).unwrap().is_empty(), "not yet seven days");
        let mut tidied = rig.tidy().sweep(later()).unwrap();
        tidied.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        assert_eq!(tidied.iter().map(|t| (t.session_id.as_str(), t.reason)).collect::<Vec<_>>(), [("closed", ArchiveReason::FinishedStale), ("quiet", ArchiveReason::FinishedStale)]);
        assert_eq!(rig.archived("quiet"), Some((ArchivedBy::Rule, Some(ArchiveReason::FinishedStale))));

        rig.tidy().set_archive_after_days(30).unwrap();
        rig.chat("later", SessionState::Idle, StartedBy::User, None);
        assert!(rig.tidy().sweep(later()).unwrap().is_empty(), "the setting moves the line");
    }

    #[test]
    fn what_the_user_wrote_to_or_started_is_not_merged_and_untouched() {
        let rig = Rig::new();
        rig.chat("written", SessionState::Idle, StartedBy::Child, None);
        rig.pr("written", 1, UpstreamState::Merged);
        SessionService::new(&rig.db).user_sent("written").unwrap();
        rig.chat("mine", SessionState::Idle, StartedBy::User, None);
        rig.pr("mine", 2, UpstreamState::Merged);
        rig.chat("closed-only", SessionState::Idle, StartedBy::Fork, None);
        rig.pr("closed-only", 3, UpstreamState::Closed);
        assert!(rig.tidy().sweep(Utc::now()).unwrap().is_empty());
        // Not stale, and the rule for merged chats does not cover them; stale, the other rule does.
        assert_eq!(rig.tidy().sweep(later()).unwrap().len(), 3);
    }

    #[test]
    fn a_chat_the_user_restored_is_not_archived_again_by_the_next_sweep() {
        let rig = Rig::new();
        rig.chat("quiet", SessionState::Done, StartedBy::User, None);
        rig.chat("kid", SessionState::Idle, StartedBy::Child, None);
        rig.pr("kid", 1, UpstreamState::Merged);
        // Both went quiet a month ago, and a sweep put them away.
        rig.db.conn().unwrap().execute("UPDATE sessions SET updated_at = ?1", [(Utc::now() - Duration::days(30)).to_rfc3339()]).unwrap();
        assert_eq!(rig.tidy().sweep(Utc::now()).unwrap().len(), 2);
        for id in ["quiet", "kid"] {
            ArchiveService::new(&rig.db).unarchive(Archivable::Session, id).unwrap();
        }
        // Restoring is the user touching the chat: not stale from its old activity, and not "never touched" either.
        assert!(rig.tidy().sweep(Utc::now()).unwrap().is_empty());
        assert_eq!((rig.archived("quiet"), rig.archived("kid")), (None, None));
        // Left alone for the set days after the restore, it goes quiet again like any other.
        assert_eq!(rig.tidy().sweep(later()).unwrap().len(), 2);
    }

    #[test]
    fn a_fork_is_the_users_own_act_and_is_not_archived_as_merged_the_moment_it_is_made() {
        let rig = Rig::new();
        // A fork shares its source's branch, so it sees the source's merged pull request.
        rig.chat("fork", SessionState::Idle, StartedBy::Fork, None);
        rig.pr("fork", 1, UpstreamState::Merged);
        assert!(rig.tidy().sweep(Utc::now()).unwrap().is_empty());
        assert_eq!(rig.archived("fork"), None);
    }

    #[test]
    fn a_chat_the_user_archived_between_the_read_and_the_archive_stays_the_users() {
        let rig = Rig::new();
        rig.chat("kid", SessionState::Idle, StartedBy::Child, None);
        rig.pr("kid", 1, UpstreamState::Merged);
        let session = SessionService::new(&rig.db).get("kid").unwrap().unwrap();
        let reason = rig.tidy().reason(&session, Utc::now(), 7).unwrap().unwrap();
        ArchiveService::new(&rig.db).archive(Archivable::Session, "kid", ArchivedBy::User, None).unwrap();
        assert!(!ArchiveService::new(&rig.db).archive_by_rule("kid", reason).unwrap());
        assert_eq!(rig.archived("kid"), Some((ArchivedBy::User, None)));
    }

    #[test]
    fn a_reopened_pull_request_brings_back_the_chats_that_reach_it_the_way_the_sweep_did() {
        let rig = Rig::new();
        // The parent acts on the pull request only through its child's link: the sweep sees it, a direct-link lookup does not.
        rig.chat("parent", SessionState::Idle, StartedBy::User, None);
        let row = LaunchedRow { id: "kid", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: rig.dir.path().to_str().unwrap(), model: None, title: None, work_item_id: None, workspace_id: None, repo: None, branch: None, parent_session_id: Some("parent"), started_by: StartedBy::Child };
        SessionService::write_launched(&rig.db.conn().unwrap(), &row).unwrap();
        rig.pr("kid", 1, UpstreamState::Merged);
        rig.chat("mine", SessionState::Idle, StartedBy::User, None);
        SessionLinkService::new(&rig.db).record("mine", "https://github.com/o/app/pull/1", LinkSource::Transcript, None).unwrap();
        ArchiveService::new(&rig.db).archive(Archivable::Session, "mine", ArchivedBy::User, None).unwrap();
        assert_eq!(rig.tidy().sweep(later()).unwrap().len(), 2, "the parent, and the child it spawned");
        assert_eq!(rig.archived("parent").map(|a| a.0), Some(ArchivedBy::Rule));

        rig.db.conn().unwrap().execute("UPDATE work_items SET upstream_state = 'open' WHERE id = 'pr1'", []).unwrap();
        let mut back = rig.tidy().restore_for_reopened("pr1").unwrap();
        back.sort();
        assert_eq!(back, ["kid", "parent"]);
        assert_eq!((rig.archived("parent"), rig.archived("mine").map(|a| a.0)), (None, Some(ArchivedBy::User)));
    }

    #[test]
    fn a_chat_with_an_open_pull_request_is_left_alone_however_quiet() {
        let rig = Rig::new();
        rig.chat("open", SessionState::Idle, StartedBy::Child, None);
        rig.pr("open", 1, UpstreamState::Merged);
        rig.pr("open", 2, UpstreamState::Open);
        assert!(rig.tidy().sweep(later()).unwrap().is_empty());
    }

    #[test]
    fn chats_that_are_working_asking_retrying_or_a_projects_stay() {
        let rig = Rig::new();
        let project = crate::work_items::WorkItemService::new(&rig.db).create("Login").unwrap();
        rig.chat("project", SessionState::Idle, StartedBy::Project, Some(&project.id));
        rig.chat("working", SessionState::Working, StartedBy::Child, None);
        rig.chat("waiting", SessionState::Waiting, StartedBy::Child, None);
        rig.chat("failed", SessionState::Failed, StartedBy::Child, None);
        rig.chat("asking", SessionState::Idle, StartedBy::Child, None);
        rig.chat("retrying", SessionState::Idle, StartedBy::Child, None);
        for (number, id) in ["project", "working", "waiting", "failed", "asking", "retrying"].into_iter().enumerate() {
            rig.pr(id, number as i64 + 1, UpstreamState::Merged);
        }
        InboxService::new(&rig.db).create(NewInboxItem { kind: InboxKind::Question, session_id: Some("asking".into()), work_item_id: None, title: "which?".into(), body: String::new(), payload: json!({}) }).unwrap();
        SessionLifecycle::new(&rig.db).stop("retrying", &Stop { cause: StopCause::UserInterrupt, detail: None, retry: Retry::At("2099-01-01T00:00:00Z".into()) }).unwrap();
        assert!(rig.tidy().sweep(later()).unwrap().is_empty());
    }

    #[test]
    fn a_chat_with_a_child_session_at_work_or_a_background_task_running_stays() {
        let rig = Rig::new();
        rig.chat("parent", SessionState::Idle, StartedBy::User, None);
        let row = LaunchedRow { id: "kid", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Working, cwd: rig.dir.path().to_str().unwrap(), model: None, title: None, work_item_id: None, workspace_id: None, repo: None, branch: None, parent_session_id: Some("parent"), started_by: StartedBy::Child };
        SessionService::write_launched(&rig.db.conn().unwrap(), &row).unwrap();
        rig.chat("tasks", SessionState::Idle, StartedBy::User, None);
        SessionLifecycle::new(&rig.db).set_tasks("tasks", &[RunningTask { task_id: "t".into(), description: "tests".into(), task_type: None, parent_task_id: None, started_at: "2026-01-01T00:00:00Z".into() }]).unwrap();
        assert!(rig.tidy().sweep(later()).unwrap().is_empty());
        // Once the child rests, the parent is quiet like any other.
        rig.db.conn().unwrap().execute("UPDATE sessions SET state = 'idle' WHERE id = 'kid'", []).unwrap();
        let tidied = rig.tidy().sweep(later()).unwrap();
        assert_eq!(tidied.iter().map(|t| t.session_id.as_str()).collect::<Vec<_>>().contains(&"parent"), true);
        assert!(!tidied.iter().any(|t| t.session_id == "tasks"));
    }

    #[test]
    fn zero_days_turns_both_rules_off() {
        let rig = Rig::new();
        rig.chat("kid", SessionState::Idle, StartedBy::Child, None);
        rig.pr("kid", 1, UpstreamState::Merged);
        rig.chat("quiet", SessionState::Done, StartedBy::User, None);
        assert_eq!(rig.tidy().archive_after_days().unwrap(), DEFAULT_ARCHIVE_AFTER_DAYS);
        rig.tidy().set_archive_after_days(0).unwrap();
        assert!(rig.tidy().sweep(later()).unwrap().is_empty());
        assert!(rig.tidy().set_archive_after_days(MAX_ARCHIVE_AFTER_DAYS + 1).is_err());
    }

    #[test]
    fn a_chat_the_user_archived_is_not_touched_and_one_a_rule_archived_comes_back_when_the_user_writes_to_it() {
        let rig = Rig::new();
        rig.chat("mine", SessionState::Idle, StartedBy::Child, None);
        rig.pr("mine", 1, UpstreamState::Merged);
        rig.chat("auto", SessionState::Idle, StartedBy::Child, None);
        rig.pr("auto", 2, UpstreamState::Merged);
        ArchiveService::new(&rig.db).archive(Archivable::Session, "mine", ArchivedBy::User, None).unwrap();
        assert_eq!(rig.tidy().sweep(Utc::now()).unwrap().len(), 1);
        assert_eq!(rig.archived("auto").map(|a| a.0), Some(ArchivedBy::Rule));
        SessionService::new(&rig.db).user_sent("mine").unwrap();
        SessionService::new(&rig.db).user_sent("auto").unwrap();
        assert_eq!((rig.archived("mine").map(|a| a.0), rig.archived("auto")), (Some(ArchivedBy::User), None));
        assert!(rig.tidy().sweep(Utc::now()).unwrap().is_empty(), "written to, so no longer untouched");
    }

    #[test]
    fn a_chat_that_cannot_be_judged_is_logged_and_the_rest_go_on() {
        let rig = Rig::new();
        rig.chat("kid", SessionState::Idle, StartedBy::Child, None);
        rig.pr("kid", 1, UpstreamState::Merged);
        rig.chat("broken", SessionState::Idle, StartedBy::Child, None);
        rig.db.conn().unwrap().execute("UPDATE sessions SET updated_at = 'yesterday' WHERE id = 'broken'", []).unwrap();
        let tidied = rig.tidy().sweep(Utc::now()).unwrap();
        assert_eq!(tidied.iter().map(|t| t.session_id.as_str()).collect::<Vec<_>>(), ["kid"]);
        let logged: String = rig.db.conn().unwrap().query_row("SELECT message FROM errors WHERE origin = 'chat_tidy.archive'", [], |r| r.get(0)).unwrap();
        assert!(logged.starts_with("broken: "), "{logged}");
    }
}
