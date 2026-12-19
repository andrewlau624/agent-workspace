use crate::lifecycle::{RunningCall, RunningTask, SleepRecord, StopRecord};
use crate::archive::ArchiveService;
use crate::types::{ArchiveReason, ArchivedBy, Harness, SessionOrigin, SessionState, StartedBy};
use crate::Db;
use anyhow::Result;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub id: String,
    pub harness: Harness,
    pub origin: SessionOrigin,
    pub state: SessionState,
    pub cwd: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub transcript_path: Option<String>,
    pub work_item_id: Option<String>,
    pub workspace_id: Option<String>,
    pub summary: Option<String>,
    pub started_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
    /// It finished, got blocked, failed or published an artifact since the user last opened it (`mark_seen`).
    #[serde(default)]
    pub changed_since_seen: bool,
    /// How it last stopped on its own, and the retry pending (`lifecycle::SessionLifecycle::stop`).
    #[serde(default)]
    pub stop: Option<StopRecord>,
    /// The subagents and background tasks it started that still run (it is `background` while any do).
    #[serde(default)]
    pub background_tasks: Vec<RunningTask>,
    /// The tool call its turn waits on now (`lifecycle::SessionLifecycle::set_running_call`).
    #[serde(default)]
    pub running_call: Option<RunningCall>,
    /// What started it; `None` on sessions recorded before this was kept (unknown, not guessed).
    #[serde(default)]
    pub started_by: Option<StartedBy>,
    /// The app closed its resting process to save memory; it reopens on the next send (`lifecycle::SessionLifecycle::sleep`).
    #[serde(default)]
    pub sleep: Option<SleepRecord>,
    /// When the user last sent it a message; `None`: never, or before this was kept (`SessionService::user_sent`).
    #[serde(default)]
    pub user_sent_at: Option<String>,
    /// Set while it is archived: when, by whom and (a rule) why. `None` in every default list.
    #[serde(default)]
    pub archive: Option<SessionArchive>,
    /// When the user last brought it back from the Archive; the chat tidy sweep counts that as the user touching it.
    #[serde(default)]
    pub restored_at: Option<String>,
    /// The session this one was started from (a fork, a child); the list nests it under that row.
    #[serde(default)]
    pub parent_session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionArchive {
    pub at: String,
    pub by: ArchivedBy,
    /// Set when `by` is `Rule`.
    pub reason: Option<ArchiveReason>,
}

/// Fields known when a session is first seen. Later sightings only fill gaps.
#[derive(Debug, Clone)]
pub struct SessionSeen<'a> {
    pub id: &'a str,
    pub harness: Harness,
    pub origin: SessionOrigin,
    pub state: SessionState,
    pub cwd: Option<&'a str>,
    pub transcript_path: Option<&'a str>,
}

/// Everything a session row gets when the launcher starts (or forks) a session.
#[derive(Debug, Clone)]
pub struct LaunchedRow<'a> {
    pub id: &'a str,
    pub harness: Harness,
    pub origin: SessionOrigin,
    /// Used only when the row is new.
    pub state: SessionState,
    pub cwd: &'a str,
    pub model: Option<&'a str>,
    pub title: Option<&'a str>,
    pub work_item_id: Option<&'a str>,
    pub workspace_id: Option<&'a str>,
    pub repo: Option<&'a str>,
    pub branch: Option<&'a str>,
    pub parent_session_id: Option<&'a str>,
    pub started_by: StartedBy,
}

pub(crate) const COLS: &str = "id, harness, origin, state, cwd, repo, branch, title, model, transcript_path, work_item_id, workspace_id, summary, started_at, updated_at, ended_at, (changed_at IS NOT NULL AND changed_at > COALESCE(seen_at, '')) AS changed_since_seen,
    stop_cause, stop_detail, stopped_at, retry_at, stop_acknowledged_at, background_tasks, running_call, started_by, sleep_cause, slept_at, user_sent_at, archived_at, archived_by, archive_reason, restored_at, parent_session_id";

pub(crate) fn from_row(r: &Row) -> rusqlite::Result<Session> {
    let stop = match (r.get(17)?, r.get::<_, Option<String>>(19)?) {
        (Some(cause), Some(stopped_at)) => Some(StopRecord { cause, detail: r.get(18)?, stopped_at, retry_at: r.get(20)?, acknowledged_at: r.get(21)? }),
        _ => None,
    };
    let tasks: Option<String> = r.get(22)?;
    let background_tasks = tasks.as_deref().map(serde_json::from_str).transpose().map_err(|e| rusqlite::Error::FromSqlConversionFailure(22, rusqlite::types::Type::Text, Box::new(e)))?.unwrap_or_default();
    let call: Option<String> = r.get(23)?;
    let running_call = call.as_deref().map(serde_json::from_str).transpose().map_err(|e| rusqlite::Error::FromSqlConversionFailure(23, rusqlite::types::Type::Text, Box::new(e)))?;
    let sleep = match (r.get(25)?, r.get::<_, Option<String>>(26)?) {
        (Some(cause), Some(since)) => Some(SleepRecord { cause, since }),
        _ => None,
    };
    let archive = match (r.get::<_, Option<String>>(28)?, r.get::<_, Option<ArchivedBy>>(29)?) {
        (Some(at), Some(by)) => Some(SessionArchive { at, by, reason: r.get(30)? }),
        (None, None) => None,
        _ => return Err(rusqlite::Error::FromSqlConversionFailure(28, rusqlite::types::Type::Text, "archived_at and archived_by must be set together".into())),
    };
    Ok(Session {
        id: r.get(0)?, harness: r.get(1)?, origin: r.get(2)?, state: r.get(3)?, cwd: r.get(4)?, repo: r.get(5)?,
        branch: r.get(6)?, title: r.get(7)?, model: r.get(8)?, transcript_path: r.get(9)?, work_item_id: r.get(10)?,
        workspace_id: r.get(11)?, summary: r.get(12)?, started_at: r.get(13)?, updated_at: r.get(14)?, ended_at: r.get(15)?,
        changed_since_seen: r.get(16)?, stop, background_tasks, running_call, started_by: r.get(24)?, sleep, user_sent_at: r.get(27)?, archive, restored_at: r.get(31)?, parent_session_id: r.get(32)?,
    })
}

pub struct SessionService<'a> {
    db: &'a Db,
}

impl<'a> SessionService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Inserts the session or updates its state; never overwrites origin, and keeps known cwd/transcript.
    /// A new row is started by what its origin implies (`SessionOrigin::started_by`); the launcher writes its own.
    /// A session at work again is awake: its sleep record goes.
    /// A turn that ends (finished, blocked or failed) is a change the user has not seen yet. The database stamps it
    /// (trigger `sessions_turn_ended`, migration 005), so it holds whichever binary writes the state: the app or a hook's CLI.
    /// A session at work again has no retry pending (`lifecycle`).
    pub fn seen(&self, s: &SessionSeen) -> Result<()> {
        let now = crate::now();
        let ended = matches!(s.state, SessionState::Done | SessionState::Failed).then(|| now.clone());
        self.db.conn()?.execute(
            "INSERT INTO sessions (id, harness, origin, state, cwd, transcript_path, started_at, updated_at, ended_at, started_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET state = excluded.state, updated_at = excluded.updated_at,
               cwd = COALESCE(excluded.cwd, cwd), transcript_path = COALESCE(excluded.transcript_path, transcript_path),
               ended_at = excluded.ended_at, retry_at = CASE WHEN excluded.state = 'working' THEN NULL ELSE retry_at END,
               sleep_cause = CASE WHEN excluded.state IN ('working', 'waiting', 'background') THEN NULL ELSE sleep_cause END,
               slept_at = CASE WHEN excluded.state IN ('working', 'waiting', 'background') THEN NULL ELSE slept_at END",
            params![s.id, s.harness, s.origin, s.state, s.cwd, s.transcript_path, now, ended, s.origin.started_by()],
        )?;
        Ok(())
    }

    /// Writes every field a session is started with, on `conn` (the launcher's transaction). The row
    /// may exist already: the agent's first events can arrive before the start call returns. Its
    /// state is then left as those events set it; every other field is the launch's.
    pub fn write_launched(conn: &rusqlite::Connection, row: &LaunchedRow) -> Result<()> {
        let now = crate::now();
        conn.execute(
            "INSERT INTO sessions (id, harness, origin, state, cwd, model, title, work_item_id, workspace_id, repo, branch, parent_session_id, started_at, updated_at, started_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET harness = excluded.harness, origin = excluded.origin, cwd = excluded.cwd, model = excluded.model,
               title = COALESCE(excluded.title, title), work_item_id = excluded.work_item_id, workspace_id = excluded.workspace_id,
               repo = excluded.repo, branch = excluded.branch, parent_session_id = excluded.parent_session_id, updated_at = excluded.updated_at,
               started_by = excluded.started_by",
            params![row.id, row.harness, row.origin, row.state, row.cwd, row.model, row.title, row.work_item_id, row.workspace_id, row.repo, row.branch, row.parent_session_id, now, row.started_by],
        )?;
        Ok(())
    }

    /// The user sent the session a message: stamps it, and brings it back if a rule archived it. One the user
    /// archived stays archived (they may be sending to it from a search result).
    pub fn user_sent(&self, id: &str) -> Result<()> {
        let n = self.db.conn()?.execute("UPDATE sessions SET user_sent_at = ?2 WHERE id = ?1", params![id, crate::now()])?;
        anyhow::ensure!(n == 1, "no session {id} to stamp");
        ArchiveService::new(self.db).restore_by_rule(id)?;
        Ok(())
    }

    /// The user opened the session: nothing in it is new to them. Does not move it in "recent".
    pub fn mark_seen(&self, id: &str) -> Result<()> {
        let n = self.db.conn()?.execute("UPDATE sessions SET seen_at = ?2 WHERE id = ?1", params![id, crate::now()])?;
        anyhow::ensure!(n == 1, "no session {id}");
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Option<Session>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM sessions WHERE id = ?1"), [id], from_row).optional()?)
    }

    /// The session that started it (a child or a fork), if any.
    pub fn parent_of(&self, id: &str) -> Result<Option<String>> {
        Ok(self.db.conn()?.prepare_cached("SELECT parent_session_id FROM sessions WHERE id = ?1")?.query_row([id], |r| r.get(0)).optional()?.flatten())
    }

    /// Most recently updated first. Leaves out archived sessions and the sessions of archived work items.
    pub fn list(&self, state: Option<SessionState>, limit: u32) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {COLS} FROM sessions WHERE (?1 IS NULL OR state = ?1) AND archived_at IS NULL
               AND (work_item_id IS NULL OR work_item_id NOT IN (SELECT id FROM work_items WHERE archived_at IS NOT NULL))
             ORDER BY updated_at DESC, id LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![state, limit], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The sessions a user has going in a worktree: started there or in its folder, not ended (done, failed), not
    /// archived, and not an automation run's own. Most recently active first.
    pub fn open_in(&self, workspace_id: &str, path: Option<&str>) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM sessions WHERE (workspace_id = ?1 OR (?2 IS NOT NULL AND cwd = ?2)) AND origin <> ?3 AND state NOT IN (?4, ?5) AND archived_at IS NULL ORDER BY updated_at DESC, id"))?;
        let rows = stmt.query_map(params![workspace_id, path, SessionOrigin::Workflow, SessionState::Done, SessionState::Failed], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The sessions of any origin and archive state that are at work in a worktree right now (working, waiting or running
    /// background tasks), found by its workspace row or its folder. A resting session (idle, done, failed) is not at work.
    pub fn active_in(&self, workspace_id: &str, path: Option<&str>) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM sessions WHERE (workspace_id = ?1 OR (?2 IS NOT NULL AND cwd = ?2)) AND state IN (?3, ?4, ?5) ORDER BY updated_at DESC, id"))?;
        let rows = stmt.query_map(params![workspace_id, path, SessionState::Working, SessionState::Waiting, SessionState::Background], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The sessions of any origin that still use `dir` or a folder inside it: not ended and not archived, or at work
    /// (working, waiting, running background tasks) whatever their archive state.
    pub fn live_under(&self, dir: &str) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM sessions WHERE (cwd = ?1 OR substr(cwd, 1, length(?1) + 1) = ?1 || '/') AND ((archived_at IS NULL AND state NOT IN (?2, ?3)) OR state IN (?4, ?5, ?6)) ORDER BY updated_at DESC, id"))?;
        let rows = stmt.query_map(params![dir, SessionState::Done, SessionState::Failed, SessionState::Working, SessionState::Waiting, SessionState::Background], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Sessions that have a child session (a spawn or a fork) at work, waiting or running background tasks.
    pub fn with_active_child(&self) -> Result<std::collections::HashSet<String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached("SELECT DISTINCT parent_session_id FROM sessions WHERE parent_session_id IS NOT NULL AND archived_at IS NULL AND state IN (?1, ?2, ?3)")?;
        let rows = stmt.query_map(params![SessionState::Working, SessionState::Waiting, SessionState::Background], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// The sessions archived on their own, most recently archived first.
    pub fn list_archived(&self) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM sessions WHERE archived_at IS NOT NULL ORDER BY archived_at DESC, id"))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Sets one text column. `column` must be one of the optional metadata columns.
    pub fn set_field(&self, id: &str, column: &str, value: Option<&str>) -> Result<()> {
        const ALLOWED: &[&str] = &["repo", "branch", "title", "model", "summary", "work_item_id", "workspace_id", "cwd", "transcript_path", "parent_session_id"];
        anyhow::ensure!(ALLOWED.contains(&column), "sessions.{column} is not settable");
        let n = self.db.conn()?.execute(
            &format!("UPDATE sessions SET {column} = ?2, updated_at = ?3 WHERE id = ?1"),
            params![id, value, crate::now()],
        )?;
        anyhow::ensure!(n == 1, "no session {id}");
        Ok(())
    }

    /// Every session of a project, archived or not, most recently updated first (not capped like `list`).
    pub fn of_work_item(&self, work_item_id: &str) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM sessions WHERE work_item_id = ?1 ORDER BY updated_at DESC, id"))?;
        let rows = stmt.query_map([work_item_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The user's own name for a session; `None` or blank goes back to the derived one.
    pub fn rename(&self, id: &str, title: Option<&str>) -> Result<()> {
        self.set_field(id, "title", title.map(str::trim).filter(|t| !t.is_empty()))
    }

    /// Puts the session in a project, moves it to another one, or (`None`) makes it a loose chat again.
    /// The artifacts the session produced go with it.
    pub fn set_work_item(&self, id: &str, work_item_id: Option<&str>) -> Result<()> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(item) = work_item_id {
            let known: i64 = tx.query_row("SELECT COUNT(*) FROM work_items WHERE id = ?1", [item], |r| r.get(0))?;
            anyhow::ensure!(known == 1, "no work item {item}");
        }
        let n = tx.execute("UPDATE sessions SET work_item_id = ?2, updated_at = ?3 WHERE id = ?1", params![id, work_item_id, crate::now()])?;
        anyhow::ensure!(n == 1, "no session {id}");
        tx.execute("UPDATE artifacts SET work_item_id = ?2 WHERE session_id = ?1", params![id, work_item_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Stores what the harness's own records call the session (its generated title, the first prompt)
    /// and the last thing the agent said. Derived data: `updated_at` does not move, absent values are kept.
    pub fn set_derived(&self, id: &str, derived: &Derived) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE sessions SET first_prompt = COALESCE(?2, first_prompt), harness_title = COALESCE(?3, harness_title), summary = COALESCE(?4, summary) WHERE id = ?1
               AND (COALESCE(?2, first_prompt) IS NOT first_prompt OR COALESCE(?3, harness_title) IS NOT harness_title OR COALESCE(?4, summary) IS NOT summary)",
            params![id, derived.first_prompt, derived.harness_title, derived.summary],
        )?;
        Ok(())
    }

    /// The name of every session the user has not named: the harness's title, else the first prompt.
    pub fn derived_names(&self) -> Result<std::collections::HashMap<String, String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id, COALESCE(harness_title, first_prompt) FROM sessions WHERE COALESCE(harness_title, first_prompt) IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
}

/// See `SessionService::set_derived`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Derived {
    pub first_prompt: Option<String>,
    pub harness_title: Option<String>,
    pub summary: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_upserts_and_keeps_origin() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let svc = SessionService::new(&db);
        let mut seen = SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Working, cwd: Some("/tmp/a"), transcript_path: None };
        svc.seen(&seen).unwrap();
        seen.origin = SessionOrigin::App;
        seen.state = SessionState::Done;
        seen.cwd = None;
        svc.seen(&seen).unwrap();
        let s = svc.get("s1").unwrap().unwrap();
        assert_eq!((s.origin, s.state, s.cwd.as_deref()), (SessionOrigin::Terminal, SessionState::Done, Some("/tmp/a")));
        assert_eq!(s.started_by, Some(StartedBy::Terminal), "a session adopted from its hooks was started in a terminal");
        assert!(s.ended_at.is_some());
        svc.set_field("s1", "title", Some("hi")).unwrap();
        assert!(svc.set_field("s1", "state", Some("x")).is_err());
        assert_eq!(svc.list(Some(SessionState::Done), 10).unwrap().len(), 1);
    }

    #[test]
    fn a_session_is_unseen_from_the_end_of_a_turn_until_it_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let svc = SessionService::new(&db);
        let put = |state| svc.seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd: None, transcript_path: None }).unwrap();
        let unseen = || svc.get("s1").unwrap().unwrap().changed_since_seen;
        put(SessionState::Idle);
        assert!(!unseen(), "a session first sighted at rest is not news");
        put(SessionState::Working);
        assert!(!unseen());
        for end in [SessionState::Idle, SessionState::Waiting, SessionState::Failed, SessionState::Done] {
            put(SessionState::Working);
            svc.mark_seen("s1").unwrap();
            put(end);
            assert!(unseen() && svc.list(None, 10).unwrap()[0].changed_since_seen, "{end}");
        }
        let before = svc.get("s1").unwrap().unwrap().updated_at;
        svc.mark_seen("s1").unwrap();
        assert!(!unseen() && svc.get("s1").unwrap().unwrap().updated_at == before);
        put(SessionState::Done);
        assert!(!unseen(), "the same state again is no change");
        put(SessionState::Idle);
        put(SessionState::Failed);
        assert!(unseen(), "failing is a change from any state");
        svc.set_field("s1", "title", Some("renamed")).unwrap();
        svc.mark_seen("s1").unwrap();
        assert!(!unseen() && svc.mark_seen("nope").is_err());
    }

    #[test]
    fn sessions_are_renamed_and_moved_between_projects_with_their_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let svc = SessionService::new(&db);
        svc.seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        let now = crate::now();
        for id in ["w1", "w2"] {
            db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES (?1, 'manual', ?1, 'open', ?2, ?2)", [id, &now]).unwrap();
        }
        db.conn().unwrap().execute("INSERT INTO artifacts (id, session_id, title, kind, path, created_at) VALUES ('a1', 's1', 'Kept', 'markdown', '/x.md', ?1)", [&now]).unwrap();
        let place = || -> (Option<String>, Option<String>) { (svc.get("s1").unwrap().unwrap().work_item_id, db.conn().unwrap().query_row("SELECT work_item_id FROM artifacts WHERE id = 'a1'", [], |r| r.get(0)).unwrap()) };

        svc.set_work_item("s1", Some("w1")).unwrap();
        assert_eq!(place(), (Some("w1".into()), Some("w1".into())));
        svc.set_work_item("s1", Some("w2")).unwrap();
        assert_eq!(place(), (Some("w2".into()), Some("w2".into())));
        assert_eq!(svc.of_work_item("w2").unwrap().len(), 1);
        assert!(svc.set_work_item("s1", Some("nope")).is_err() && svc.set_work_item("nope", None).is_err());
        svc.set_work_item("s1", None).unwrap();
        assert_eq!(place(), (None, None));

        // Derived names never move the session in "recent", and a user's name wins over them.
        let before = svc.get("s1").unwrap().unwrap().updated_at;
        svc.set_derived("s1", &Derived { first_prompt: Some("how do heaps work".into()), ..Default::default() }).unwrap();
        assert_eq!(svc.derived_names().unwrap()["s1"], "how do heaps work");
        svc.set_derived("s1", &Derived { harness_title: Some("Heaps explained".into()), summary: Some("A heap is a tree.".into()), ..Default::default() }).unwrap();
        assert_eq!(svc.derived_names().unwrap()["s1"], "Heaps explained");
        let row = svc.get("s1").unwrap().unwrap();
        assert_eq!((row.updated_at, row.summary.as_deref(), row.title), (before, Some("A heap is a tree."), None));
        svc.rename("s1", Some("  Heaps  ")).unwrap();
        assert_eq!(svc.get("s1").unwrap().unwrap().title.as_deref(), Some("Heaps"));
        svc.rename("s1", Some(" ")).unwrap();
        assert_eq!(svc.get("s1").unwrap().unwrap().title, None);
    }
}
