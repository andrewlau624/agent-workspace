//! How a session stops and whether it goes on: the one transition every stop goes through.
//!
//! Whatever ends a session's work on its own (a turn that failed, a rate limit, the process dying, the
//! app quitting, the user's interrupt) calls `SessionLifecycle::stop`. It writes the stop record on the
//! session row (`stop_cause`, `stop_detail`, `stopped_at`, `retry_at`, `stop_acknowledged_at`, migration
//! 007), the state the session is left in, and what was in flight (`stop_context`). The record is what
//! the user is shown (attention), what the scheduler retries (`due`), and what the agent is told on its
//! next turn (`next_turn`).
use crate::sessions::Session;
use crate::types::{SessionState, SleepCause, StopCause};
use crate::Db;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// How a session last stopped on its own. `None` on a session that never did.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StopRecord {
    pub cause: StopCause,
    pub detail: Option<String>,
    pub stopped_at: String,
    /// When the scheduler resumes it; `None`: no retry pending.
    pub retry_at: Option<String>,
    /// When the agent was told about the stop (its next turn carried the note).
    pub acknowledged_at: Option<String>,
}

/// The app closed the session's resting process to save memory. Nothing was lost: the next send reopens it in place.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SleepRecord {
    pub cause: SleepCause,
    /// When the process was closed.
    pub since: String,
}

/// A subagent or background task a session started that has not ended.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunningTask {
    pub task_id: String,
    #[serde(default)]
    pub description: String,
    /// local_agent | local_bash | local_workflow | ... as Claude Code names it.
    #[serde(default)]
    pub task_type: Option<String>,
    /// The task that started this one (a shell a subagent runs).
    #[serde(default)]
    pub parent_task_id: Option<String>,
    pub started_at: String,
}

/// The tool call the session's turn is waiting on: the main thread's oldest foreground call still running, as its
/// harness reports it (not a subagent's, not one sent to the background).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RunningCall {
    pub tool_use_id: String,
    /// The tool's name as the harness calls it.
    pub tool: String,
    /// The call's input in one line (the command, the file, the query).
    pub summary: String,
    pub started_at: String,
}

/// A session waiting on a tool call (`SessionLifecycle::running_calls`).
#[derive(Debug, Clone, PartialEq)]
pub struct SessionCall {
    pub session_id: String,
    /// Its title, else the harness's, else its first prompt.
    pub name: Option<String>,
    pub call: RunningCall,
}

/// What a stop cut short, kept with the record for the resume note.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StopContext {
    /// The state the session was in when it stopped.
    pub state: Option<SessionState>,
    /// The tasks that were running. When the process is gone they died with it.
    #[serde(default)]
    pub tasks: Vec<RunningTask>,
}

/// When a stopped session is tried again.
#[derive(Debug, Clone, PartialEq)]
pub enum Retry {
    Never,
    /// At this RFC3339 time (a rate limit's reset).
    At(String),
    /// As soon as the scheduler next looks (the app quit in the middle of a turn).
    Now,
    /// Exponential backoff from the session's consecutive attempts, given up after `MAX_ATTEMPTS`.
    Backoff,
}

/// A stop as its source reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stop {
    pub cause: StopCause,
    pub detail: Option<String>,
    pub retry: Retry,
}

/// Backoff retries in a row before a session is left for the user.
pub const MAX_ATTEMPTS: u32 = 5;
const BACKOFF_BASE_SECS: i64 = 30;

impl StopCause {
    /// Whether the session's process is gone with the stop: running tasks died, pending questions lost their asker.
    pub fn process_gone(self) -> bool {
        matches!(self, StopCause::ProcessLost | StopCause::AppStopped)
    }

    /// The state a stop leaves the session in. `None`: the harness reports the state itself (an
    /// interrupted turn ends idle, or `background` while its tasks run).
    fn state_after(self) -> Option<SessionState> {
        match self {
            StopCause::UserInterrupt => None,
            StopCause::TurnFailed | StopCause::RateLimited | StopCause::ProcessLost => Some(SessionState::Failed),
            StopCause::AppStopped => Some(SessionState::Idle),
        }
    }
}

/// When the `attempt`-th backoff retry is due after `now`: 30 s, 1 min, 2 min, ...; `None` past `MAX_ATTEMPTS`.
pub fn backoff(now: DateTime<Utc>, attempt: u32) -> Option<String> {
    (1..=MAX_ATTEMPTS).contains(&attempt).then(|| rfc3339(now + Duration::seconds(BACKOFF_BASE_SECS << (attempt - 1))))
}

pub fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A unix time in seconds (what the SDK's rate-limit event carries) as the stored RFC3339 form.
pub fn from_unix(secs: u64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(i64::try_from(secs).ok()?, 0).map(rfc3339)
}

pub struct SessionLifecycle<'a> {
    db: &'a Db,
}

/// The session states in which work is going on: a stop of the process loses something only then.
const ACTIVE: [SessionState; 3] = [SessionState::Working, SessionState::Waiting, SessionState::Background];

impl<'a> SessionLifecycle<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The one stop transition. Records `stop` on the session, leaves it in the state the cause
    /// implies, keeps what was in flight, and schedules the retry. A process that went away while
    /// the session was at rest lost nothing: `Ok(None)`, and the row is left as it is.
    pub fn stop(&self, id: &str, stop: &Stop) -> Result<Option<StopRecord>> {
        self.stop_at(id, stop, Utc::now())
    }

    pub fn stop_at(&self, id: &str, stop: &Stop, now: DateTime<Utc>) -> Result<Option<StopRecord>> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (state, tasks, attempts): (SessionState, Option<String>, u32) = tx
            .query_row("SELECT state, background_tasks, stop_attempts FROM sessions WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?
            .with_context(|| format!("no session {id}"))?;
        if stop.cause.process_gone() && !ACTIVE.contains(&state) {
            return Ok(None);
        }
        let tasks: Vec<RunningTask> = tasks.as_deref().map(serde_json::from_str).transpose().context("sessions.background_tasks")?.unwrap_or_default();
        let (retry_at, attempts) = match &stop.retry {
            Retry::Never => (None, attempts),
            Retry::At(at) => (Some(at.clone()), attempts),
            Retry::Now => (Some(rfc3339(now)), attempts),
            Retry::Backoff => (backoff(now, attempts + 1), attempts + 1),
        };
        let stopped_at = rfc3339(now);
        let context = serde_json::to_string(&StopContext { state: Some(state), tasks: tasks.clone() })?;
        let new_state = stop.cause.state_after().unwrap_or(state);
        // The tasks died with the process; otherwise they run on and stay listed. The turn is over: no call holds it.
        let left_tasks = if stop.cause.process_gone() { None } else { Some(serde_json::to_string(&tasks)?) };
        let ended = (new_state == SessionState::Failed).then(|| stopped_at.clone());
        tx.execute(
            "UPDATE sessions SET state = ?2, updated_at = ?3, ended_at = COALESCE(?4, ended_at), stop_cause = ?5, stop_detail = ?6, stopped_at = ?3,
               retry_at = ?7, stop_acknowledged_at = NULL, stop_attempts = ?8, stop_context = ?9, background_tasks = ?10, running_call = NULL,
               sleep_cause = NULL, slept_at = NULL WHERE id = ?1",
            params![id, new_state, stopped_at, ended, stop.cause, stop.detail, retry_at, attempts, context, left_tasks],
        )?;
        tx.commit()?;
        Ok(Some(StopRecord { cause: stop.cause, detail: stop.detail.clone(), stopped_at, retry_at, acknowledged_at: None }))
    }

    /// The app closed the session's resting process to save memory (`cause`); it is asleep until it works again
    /// (`SessionService::seen` clears it) or stops. Not a stop: nothing was cut short, and nobody is told.
    pub fn sleep(&self, id: &str, cause: SleepCause) -> Result<SleepRecord> {
        let since = crate::now();
        let n = self.db.conn()?.execute("UPDATE sessions SET sleep_cause = ?2, slept_at = ?3 WHERE id = ?1", params![id, cause, since])?;
        anyhow::ensure!(n == 1, "no session {id}");
        Ok(SleepRecord { cause, since })
    }

    /// A turn went through: the backoff starts over and no retry is pending.
    pub fn turn_succeeded(&self, id: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE sessions SET stop_attempts = 0, retry_at = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The agent was told about its stop (the next-turn note went out with a message).
    pub fn acknowledge(&self, id: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE sessions SET stop_acknowledged_at = ?2 WHERE id = ?1 AND stop_cause IS NOT NULL AND stop_acknowledged_at IS NULL", params![id, crate::now()])?;
        Ok(())
    }

    /// No retry for this session any more (the user resumed it by hand, or it was archived).
    pub fn cancel_retry(&self, id: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE sessions SET retry_at = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Takes the session's due retry so that only one caller resumes it. `false`: no retry was due
    /// at `now` (none pending, not yet, or another caller took it).
    pub fn claim_retry(&self, id: &str, now: DateTime<Utc>) -> Result<bool> {
        let n = self.db.conn()?.execute("UPDATE sessions SET retry_at = NULL WHERE id = ?1 AND retry_at IS NOT NULL AND retry_at <= ?2", params![id, rfc3339(now)])?;
        Ok(n == 1)
    }

    /// Takes the session's pending retry whether or not it is due ("Resume now"), so that only one caller resumes it.
    /// Returns the time it was set for, to put back with `restore_retry` when the resume fails; `None`: none pending
    /// (or another caller took it).
    pub fn claim_pending_retry(&self, id: &str) -> Result<Option<String>> {
        let conn = self.db.conn()?;
        let pending: Option<String> = conn.query_row("SELECT retry_at FROM sessions WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        let Some(pending) = pending else { return Ok(None) };
        let n = conn.execute("UPDATE sessions SET retry_at = NULL WHERE id = ?1 AND retry_at = ?2", params![id, pending])?;
        Ok((n == 1).then_some(pending))
    }

    /// Puts back a retry taken by `claim_pending_retry` whose resume failed. Does nothing for a session that has a retry
    /// again or no stop to retry.
    pub fn restore_retry(&self, id: &str, retry_at: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE sessions SET retry_at = ?2 WHERE id = ?1 AND retry_at IS NULL AND stop_cause IS NOT NULL", params![id, retry_at])?;
        Ok(())
    }

    /// Sessions whose retry is due at `now`, oldest stop first. Archived sessions are not retried.
    pub fn due(&self, now: DateTime<Utc>) -> Result<Vec<String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id FROM sessions WHERE retry_at IS NOT NULL AND retry_at <= ?1 AND archived_at IS NULL ORDER BY stopped_at, id")?;
        let rows = stmt.query_map([rfc3339(now)], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The subagents and background tasks running in the session now, as its harness reports them.
    pub fn set_tasks(&self, id: &str, tasks: &[RunningTask]) -> Result<()> {
        let n = self.db.conn()?.execute("UPDATE sessions SET background_tasks = ?2 WHERE id = ?1", params![id, serde_json::to_string(tasks)?])?;
        anyhow::ensure!(n == 1, "no session {id}");
        Ok(())
    }

    /// The tool call the session's turn waits on now; `None`: none (it returned, or the turn ended).
    pub fn set_running_call(&self, id: &str, call: Option<&RunningCall>) -> Result<()> {
        let json = call.map(serde_json::to_string).transpose()?;
        let n = self.db.conn()?.execute("UPDATE sessions SET running_call = ?2 WHERE id = ?1", params![id, json])?;
        anyhow::ensure!(n == 1, "no session {id}");
        Ok(())
    }

    /// The sessions not archived whose turn waits on a tool call, the longest waiting first.
    pub fn running_calls(&self) -> Result<Vec<SessionCall>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id, COALESCE(title, harness_title, first_prompt), running_call FROM sessions WHERE running_call IS NOT NULL AND archived_at IS NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?)))?;
        let mut out = vec![];
        for row in rows {
            let (session_id, name, call) = row?;
            let call: RunningCall = serde_json::from_str(&call).with_context(|| format!("sessions.running_call of {session_id}"))?;
            out.push(SessionCall { session_id, name, call });
        }
        out.sort_by(|a, b| a.call.started_at.cmp(&b.call.started_at));
        Ok(out)
    }

    /// What was in flight when the session last stopped.
    pub fn context(&self, id: &str) -> Result<StopContext> {
        let raw: Option<String> = self.db.conn()?.query_row("SELECT stop_context FROM sessions WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        Ok(raw.as_deref().map(serde_json::from_str).transpose().context("sessions.stop_context")?.unwrap_or_default())
    }

    /// Sessions of `harness`/`origin` the database has at work: what a sweep at start finds when
    /// nothing is hosted yet.
    pub fn active(&self, harness: crate::types::Harness, origin: crate::types::SessionOrigin) -> Result<Vec<Session>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {} FROM sessions WHERE harness = ?1 AND origin = ?2 AND state IN (?3, ?4, ?5) ORDER BY updated_at", crate::sessions::COLS))?;
        let rows = stmt.query_map(params![harness, origin, ACTIVE[0], ACTIVE[1], ACTIVE[2]], crate::sessions::from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSeen, SessionService};
    use crate::types::{Harness, SessionOrigin};

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        (dir, db)
    }

    fn put(db: &Db, id: &str, state: SessionState) {
        SessionService::new(db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd: None, transcript_path: None }).unwrap();
    }

    #[test]
    fn a_session_sleeps_until_it_works_again_or_stops() {
        let (_dir, db) = db();
        let (sessions, lifecycle) = (SessionService::new(&db), SessionLifecycle::new(&db));
        put(&db, "s1", SessionState::Idle);
        let slept = lifecycle.sleep("s1", SleepCause::Cap).unwrap();
        assert_eq!(sessions.get("s1").unwrap().unwrap().sleep, Some(slept.clone()));
        // Another sighting at rest keeps it asleep; work wakes it.
        put(&db, "s1", SessionState::Idle);
        assert_eq!(sessions.get("s1").unwrap().unwrap().sleep.map(|s| s.cause), Some(SleepCause::Cap));
        put(&db, "s1", SessionState::Working);
        assert_eq!(sessions.get("s1").unwrap().unwrap().sleep, None);
        // A stop is newer news than a sleep.
        lifecycle.sleep("s1", SleepCause::Idle).unwrap();
        lifecycle.stop("s1", &Stop { cause: StopCause::TurnFailed, detail: None, retry: Retry::Never }).unwrap();
        assert_eq!(sessions.get("s1").unwrap().unwrap().sleep, None);
        assert!(lifecycle.sleep("nope", SleepCause::Idle).is_err());
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn task(id: &str, description: &str, parent: Option<&str>) -> RunningTask {
        RunningTask { task_id: id.into(), description: description.into(), task_type: Some("local_bash".into()), parent_task_id: parent.map(Into::into), started_at: "2026-12-08T10:00:00Z".into() }
    }

    #[test]
    fn each_cause_leaves_its_state_record_and_retry() {
        let (_dir, db) = db();
        let life = SessionLifecycle::new(&db);
        let sessions = SessionService::new(&db);
        let now = at("2026-12-08T10:00:00Z");
        let stop = |cause, retry| Stop { cause, detail: Some(format!("{cause}")), retry };

        put(&db, "failed", SessionState::Working);
        let record = life.stop_at("failed", &stop(StopCause::TurnFailed, Retry::Backoff), now).unwrap().unwrap();
        assert_eq!((record.cause, record.retry_at.as_deref(), record.acknowledged_at), (StopCause::TurnFailed, Some("2026-12-08T10:00:30Z"), None));
        let row = sessions.get("failed").unwrap().unwrap();
        assert_eq!((row.state, row.stop.as_ref().map(|s| s.cause)), (SessionState::Failed, Some(StopCause::TurnFailed)));
        assert!(row.changed_since_seen && row.ended_at.is_some());
        // Failing again backs off further; a turn that goes through starts over.
        put(&db, "failed", SessionState::Working);
        assert_eq!(life.stop_at("failed", &stop(StopCause::TurnFailed, Retry::Backoff), now).unwrap().unwrap().retry_at.as_deref(), Some("2026-12-08T10:01:00Z"));
        life.turn_succeeded("failed").unwrap();
        put(&db, "failed", SessionState::Working);
        assert_eq!(life.stop_at("failed", &stop(StopCause::TurnFailed, Retry::Backoff), now).unwrap().unwrap().retry_at.as_deref(), Some("2026-12-08T10:00:30Z"));

        put(&db, "limited", SessionState::Working);
        let reset = from_unix(1_796_742_000).unwrap();
        assert_eq!(reset, "2026-12-08T15:00:00Z");
        assert_eq!(life.stop_at("limited", &stop(StopCause::RateLimited, Retry::At(reset.clone())), now).unwrap().unwrap().retry_at, Some(reset));

        put(&db, "stopped", SessionState::Working);
        assert_eq!(life.stop_at("stopped", &stop(StopCause::UserInterrupt, Retry::Never), now).unwrap().unwrap().retry_at, None);
        assert_eq!(sessions.get("stopped").unwrap().unwrap().state, SessionState::Working, "the harness reports where an interrupted turn ends");

        put(&db, "quit", SessionState::Working);
        assert_eq!(life.stop_at("quit", &stop(StopCause::AppStopped, Retry::Now), now).unwrap().unwrap().retry_at.as_deref(), Some("2026-12-08T10:00:00Z"));
        assert_eq!(sessions.get("quit").unwrap().unwrap().state, SessionState::Idle);

        // A process that went away while its session was at rest lost nothing.
        put(&db, "resting", SessionState::Idle);
        assert_eq!(life.stop_at("resting", &stop(StopCause::ProcessLost, Retry::Backoff), now).unwrap(), None);
        assert!(sessions.get("resting").unwrap().unwrap().stop.is_none());
        assert!(life.stop("ghost", &stop(StopCause::TurnFailed, Retry::Never)).is_err());

        // Due retries, claimed once; a session at work again has none pending.
        assert_eq!(life.due(at("2026-12-08T10:00:45Z")).unwrap(), ["failed", "quit"]);
        assert!(life.claim_retry("quit", now).unwrap() && !life.claim_retry("quit", now).unwrap());
        // "Resume now" takes a retry that is not due yet, once, and can put it back.
        assert_eq!(life.claim_pending_retry("failed").unwrap().as_deref(), Some("2026-12-08T10:00:30Z"));
        assert_eq!(life.claim_pending_retry("failed").unwrap(), None);
        life.restore_retry("failed", "2026-12-08T10:00:30Z").unwrap();
        assert_eq!(sessions.get("failed").unwrap().unwrap().stop.unwrap().retry_at.as_deref(), Some("2026-12-08T10:00:30Z"));
        put(&db, "failed", SessionState::Working);
        assert!(life.due(at("2026-12-09T00:00:00Z")).unwrap().iter().all(|id| id != "failed"));
        life.acknowledge("limited").unwrap();
        assert!(sessions.get("limited").unwrap().unwrap().stop.unwrap().acknowledged_at.is_some());
    }

    #[test]
    fn the_call_a_turn_waits_on_is_on_the_row_until_it_returns_or_the_session_stops() {
        let (_dir, db) = db();
        let (life, sessions) = (SessionLifecycle::new(&db), SessionService::new(&db));
        put(&db, "s1", SessionState::Working);
        put(&db, "s2", SessionState::Working);
        let call = |id: &str, started_at: &str| RunningCall { tool_use_id: id.into(), tool: "Bash".into(), summary: "gh run watch 123".into(), started_at: started_at.into() };
        life.set_running_call("s1", Some(&call("t1", "2026-12-08T10:05:00Z"))).unwrap();
        life.set_running_call("s2", Some(&call("t2", "2026-12-08T10:00:00Z"))).unwrap();
        assert_eq!(sessions.get("s1").unwrap().unwrap().running_call, Some(call("t1", "2026-12-08T10:05:00Z")));
        assert_eq!(life.running_calls().unwrap().iter().map(|c| c.session_id.as_str()).collect::<Vec<_>>(), ["s2", "s1"], "longest waiting first");
        // It returned.
        life.set_running_call("s1", None).unwrap();
        assert_eq!(sessions.get("s1").unwrap().unwrap().running_call, None);
        // The process died under it: the stop ends the turn, and the call with it.
        life.stop("s2", &Stop { cause: StopCause::ProcessLost, detail: None, retry: Retry::Never }).unwrap();
        assert!(life.running_calls().unwrap().is_empty());
        assert!(life.set_running_call("ghost", None).is_err());
    }

    #[test]
    fn backoff_gives_up_after_max_attempts() {
        let now = at("2026-12-08T10:00:00Z");
        assert_eq!(backoff(now, 3).as_deref(), Some("2026-12-08T10:02:00Z"));
        assert_eq!(backoff(now, MAX_ATTEMPTS + 1), None);
        assert_eq!(backoff(now, 0), None);
    }

    #[test]
    fn background_work_is_not_a_finished_turn_and_a_lost_process_lists_what_died() {
        let (_dir, db) = db();
        let (life, sessions) = (SessionLifecycle::new(&db), SessionService::new(&db));
        put(&db, "s1", SessionState::Working);
        sessions.mark_seen("s1").unwrap();
        life.set_tasks("s1", &[task("b1", "make ci-local", Some("a1")), task("a1", "Run the checks", None)]).unwrap();
        put(&db, "s1", SessionState::Background);
        let row = sessions.get("s1").unwrap().unwrap();
        assert_eq!((row.state, row.background_tasks.len(), row.changed_since_seen), (SessionState::Background, 2, false), "still at work: not news");
        assert!(sessions.get("s1").is_ok() && life.set_tasks("ghost", &[]).is_err());

        // The process dies with the tasks running: the record lists them, the row no longer does.
        let record = life.stop("s1", &Stop { cause: StopCause::ProcessLost, detail: Some("the Claude sidecar exited".into()), retry: Retry::Backoff }).unwrap().unwrap();
        assert_eq!(record.cause, StopCause::ProcessLost);
        let context = life.context("s1").unwrap();
        assert_eq!((context.state, context.tasks.iter().map(|t| t.description.as_str()).collect::<Vec<_>>()), (Some(SessionState::Background), vec!["make ci-local", "Run the checks"]));
        let row = sessions.get("s1").unwrap().unwrap();
        assert!(row.background_tasks.is_empty() && row.changed_since_seen);

        // The last task ending makes it a finished turn: news.
        put(&db, "s2", SessionState::Background);
        sessions.mark_seen("s2").unwrap();
        put(&db, "s2", SessionState::Idle);
        assert!(sessions.get("s2").unwrap().unwrap().changed_since_seen);
    }
}
