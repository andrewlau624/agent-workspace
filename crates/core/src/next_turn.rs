//! The next-turn context: whatever a session must be told that its conversation does not hold yet
//! (how it last stopped, a late answer, a child's result, messages queued while it was stopped, news
//! about its project) goes with its next user message, or with the automatic turn that resumes it,
//! as one short note. The harness adapter puts the note after the typed text as a
//! `<system-reminder>` block (the sidecar's `context`). This is the only way anything is told to a
//! running or resumed agent: add a note (`add`), or implement `SessionNotes` for news that is read
//! from data at the time.
use crate::lifecycle::{SessionLifecycle, StopRecord};
use crate::sessions::SessionService;
use crate::types::StopCause;
use crate::{text_enum, Db};
use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(
    /// `LateAnswer`: the user answered a question after the process that asked it was gone.
    /// `Child`: a child session finished or stopped. `Notice`: anything else a component tells the agent.
    NoteKind { LateAnswer, Child, Notice }
);

/// A message the user queued while a turn ran (`session_queue`, mirrored from the sidecar).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueuedText {
    pub id: String,
    pub text: String,
    /// Images or PDFs that went with it. Only the text outlives the process.
    #[serde(default)]
    pub attachments: u32,
    pub queued_at: String,
}

/// News about a session's project, read from data when its next turn is composed: new failed checks,
/// reviews asking for changes, unresolved threads, resources other sessions linked. Implemented by
/// the ops crate and handed to the agent service by the app and the CLI.
pub trait SessionNotes: Send + Sync {
    /// One short line per change in the project of `session_id` since `since` (RFC3339). Empty
    /// when the session belongs to no project or nothing changed.
    fn since(&self, session_id: &str, since: &str) -> Result<Vec<String>>;
}

/// What only the harness knows when the turn is composed.
#[derive(Debug, Clone, Default)]
pub struct TurnFacts {
    /// The harness process still holds the session (and so its own queue).
    pub live: bool,
    /// The last tool call of the transcript that has no result, as `Tool: input`.
    pub unfinished_tool: Option<String>,
}

/// A composed note and what delivering it settles.
#[derive(Debug, Clone, PartialEq)]
pub struct NextTurn {
    pub text: String,
    note_ids: Vec<i64>,
    ack_stop: bool,
    cursor: Option<String>,
}

const PROJECT_SOURCE: &str = "project";

pub struct NextTurnService<'a> {
    db: &'a Db,
}

impl<'a> NextTurnService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Tells the session something with its next turn.
    pub fn add(&self, session_id: &str, kind: NoteKind, text: &str) -> Result<i64> {
        let conn = self.db.conn()?;
        conn.execute("INSERT INTO session_notes (session_id, kind, text, created_at) VALUES (?1, ?2, ?3, ?4)", params![session_id, kind, text.trim(), crate::now()])?;
        Ok(conn.last_insert_rowid())
    }

    /// Notes not delivered yet, oldest first.
    pub fn pending(&self, session_id: &str) -> Result<Vec<(i64, NoteKind, String)>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id, kind, text FROM session_notes WHERE session_id = ?1 AND delivered_at IS NULL ORDER BY id")?;
        let rows = stmt.query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Replaces the mirror of the session's queue with `items` (the sidecar's whole queue, oldest first).
    pub fn set_queue(&self, session_id: &str, items: &[QueuedText]) -> Result<()> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM session_queue WHERE session_id = ?1", [session_id])?;
        for (position, item) in items.iter().enumerate() {
            tx.execute(
                "INSERT INTO session_queue (id, session_id, position, text, attachments, queued_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![item.id, session_id, position as i64, item.text, item.attachments, item.queued_at],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Takes one message off the mirrored queue (sent, or removed by the user). `false`: it was not there.
    pub fn remove_queued(&self, session_id: &str, id: &str) -> Result<bool> {
        Ok(self.db.conn()?.execute("DELETE FROM session_queue WHERE session_id = ?1 AND id = ?2", [session_id, id])? > 0)
    }

    /// The mirrored queue, oldest first.
    pub fn queued(&self, session_id: &str) -> Result<Vec<QueuedText>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT id, text, attachments, queued_at FROM session_queue WHERE session_id = ?1 ORDER BY position")?;
        let rows = stmt.query_map([session_id], |r| Ok(QueuedText { id: r.get(0)?, text: r.get(1)?, attachments: r.get(2)?, queued_at: r.get(3)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The note for the session's next turn, `None` when there is nothing to tell. Nothing is
    /// marked delivered until `commit`, so a send that fails loses nothing.
    pub fn compose(&self, session_id: &str, facts: &TurnFacts, project: Option<&dyn SessionNotes>) -> Result<Option<NextTurn>> {
        let session = SessionService::new(self.db).get(session_id)?.with_context(|| format!("no session {session_id}"))?;
        let mut parts: Vec<String> = Vec::new();
        let stop = session.stop.as_ref().filter(|s| s.acknowledged_at.is_none() && s.cause != StopCause::UserInterrupt);
        if let Some(stop) = stop {
            parts.push(self.stop_note(session_id, stop, facts)?);
        }
        let notes = self.pending(session_id)?;
        parts.extend(notes.iter().map(|(_, _, text)| text.clone()));
        // What the user queued while it was stopped follows as their own messages (`AgentService::send_turn`);
        // only attachments did not survive the process, and the agent should know to ask for them.
        let queued = if facts.live { Vec::new() } else { self.queued(session_id)? };
        let lost: u32 = queued.iter().map(|q| q.attachments).sum();
        if lost > 0 {
            parts.push(format!("{lost} attachment{} the user queued while you were stopped could not be kept: their messages follow without them. Ask for them again if you need them.", if lost == 1 { "" } else { "s" }));
        }
        let mut cursor = None;
        if let Some(project) = project {
            let since = self.cursor(session_id)?.unwrap_or_else(|| session.started_at.clone());
            let now = crate::now();
            let news = project.since(session_id, &since)?;
            if !news.is_empty() {
                parts.push(format!("Project updates since {since}:\n{}", news.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")));
            }
            cursor = Some(now);
        }
        if parts.is_empty() {
            // Nothing to tell; the project cursor still moves so old news is never told late.
            if let Some(cursor) = &cursor {
                self.set_cursor(session_id, cursor)?;
            }
            return Ok(None);
        }
        let text = format!("Agent Workspace: what happened since your last turn.\n\n{}", parts.join("\n\n"));
        Ok(Some(NextTurn { text, note_ids: notes.iter().map(|(id, _, _)| *id).collect(), ack_stop: stop.is_some(), cursor }))
    }

    /// The note went out with a message: its notes are delivered, the stop acknowledged, the queued
    /// messages it carried taken off the mirror, the project cursor moved.
    pub fn commit(&self, session_id: &str, turn: &NextTurn) -> Result<()> {
        let now = crate::now();
        {
            let mut conn = self.db.conn()?;
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for id in &turn.note_ids {
                tx.execute("UPDATE session_notes SET delivered_at = ?2 WHERE id = ?1", params![id, now])?;
            }
            tx.commit()?;
        }
        if turn.ack_stop {
            SessionLifecycle::new(self.db).acknowledge(session_id)?;
        }
        if let Some(cursor) = &turn.cursor {
            self.set_cursor(session_id, cursor)?;
        }
        Ok(())
    }

    fn stop_note(&self, session_id: &str, stop: &StopRecord, facts: &TurnFacts) -> Result<String> {
        let why = match stop.cause {
            StopCause::TurnFailed => "your turn failed",
            StopCause::RateLimited => "the account's usage limit was reached",
            StopCause::ProcessLost => "the Claude Code process running you ended unexpectedly",
            StopCause::AppStopped => "Agent Workspace quit while you were working",
            StopCause::UserInterrupt => unreachable!("an interrupt the user made is not told back"),
        };
        let detail = stop.detail.as_deref().map(str::trim).filter(|d| !d.is_empty()).map(|d| format!(" ({d})")).unwrap_or_default();
        let mut lines = vec![format!("You stopped at {}: {why}{detail}. Nothing ran after that.", stop.stopped_at)];
        if let Some(tool) = &facts.unfinished_tool {
            lines.push(format!("Your last tool call had not returned when you stopped, so it may not have finished: {tool}. Check what it did before running it again."));
        }
        let context = SessionLifecycle::new(self.db).context(session_id)?;
        if stop.cause.process_gone() && !context.tasks.is_empty() {
            lines.push("These subagents and background tasks were running and died with the process; run them again if you still need them:".to_owned());
            lines.extend(context.tasks.iter().map(|t| format!("- {}{} (started {})", t.description, t.task_type.as_deref().map(|k| format!(" [{k}]")).unwrap_or_default(), t.started_at)));
        }
        Ok(lines.join("\n"))
    }

    fn cursor(&self, session_id: &str) -> Result<Option<String>> {
        Ok(self.db.conn()?.query_row("SELECT cursor FROM session_note_cursors WHERE session_id = ?1 AND source = ?2", params![session_id, PROJECT_SOURCE], |r| r.get(0)).optional()?)
    }

    fn set_cursor(&self, session_id: &str, cursor: &str) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO session_note_cursors (session_id, source, cursor) VALUES (?1, ?2, ?3) ON CONFLICT(session_id, source) DO UPDATE SET cursor = excluded.cursor",
            params![session_id, PROJECT_SOURCE, cursor],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::{Retry, RunningTask, Stop};
    use crate::sessions::SessionSeen;
    use crate::types::{Harness, SessionOrigin, SessionState};
    use std::sync::Mutex;

    struct FakeProject(Mutex<Vec<String>>);

    impl SessionNotes for FakeProject {
        fn since(&self, _session_id: &str, since: &str) -> Result<Vec<String>> {
            self.0.lock().unwrap().push(since.to_owned());
            Ok(vec!["Check `ci / test` failed on #12".into()])
        }
    }

    fn db_with(id: &str, state: SessionState) -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        SessionService::new(&db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd: None, transcript_path: None }).unwrap();
        (dir, db)
    }

    #[test]
    fn the_resume_note_says_what_stopped_what_died_what_was_answered_and_what_was_queued() {
        let (_dir, db) = db_with("s1", SessionState::Working);
        let turns = NextTurnService::new(&db);
        let life = SessionLifecycle::new(&db);
        life.set_tasks("s1", &[RunningTask { task_id: "b1".into(), description: "make ci-local".into(), task_type: Some("local_bash".into()), parent_task_id: None, started_at: "2026-12-08T09:50:00Z".into() }]).unwrap();
        turns.set_queue("s1", &[QueuedText { id: "q1".into(), text: "also fix the lint".into(), attachments: 1, queued_at: "2026-12-08T09:59:00Z".into() }]).unwrap();
        life.stop("s1", &Stop { cause: StopCause::ProcessLost, detail: Some("the Claude sidecar exited".into()), retry: Retry::Backoff }).unwrap().unwrap();
        turns.add("s1", NoteKind::LateAnswer, "You asked \"Which db?\". The user answered after you stopped: SQLite.").unwrap();

        let facts = TurnFacts { live: false, unfinished_tool: Some("Bash: make ci-local".into()) };
        let turn = turns.compose("s1", &facts, None).unwrap().unwrap();
        for part in ["the Claude Code process running you ended unexpectedly (the Claude sidecar exited)", "may not have finished: Bash: make ci-local", "died with the process", "- make ci-local [local_bash]", "The user answered after you stopped: SQLite.", "1 attachment the user queued while you were stopped could not be kept"] {
            assert!(turn.text.contains(part), "missing {part:?} in:\n{}", turn.text);
        }
        // A live process keeps its own queue: not told twice.
        assert!(!turn.text.contains("also fix the lint"), "the queued message itself is sent as the user's, not told");
        assert!(!turns.compose("s1", &TurnFacts { live: true, ..facts.clone() }, None).unwrap().unwrap().text.contains("attachment"));

        turns.commit("s1", &turn).unwrap();
        assert!(SessionService::new(&db).get("s1").unwrap().unwrap().stop.unwrap().acknowledged_at.is_some());
        assert!(turns.pending("s1").unwrap().is_empty());
        assert_eq!(turns.queued("s1").unwrap().len(), 1, "the queue is taken off as its messages are sent, not by the note");
        assert!(turns.remove_queued("s1", "q1").unwrap() && turns.queued("s1").unwrap().is_empty());
        assert_eq!(turns.compose("s1", &facts, None).unwrap(), None, "told once");
    }

    #[test]
    fn an_interrupt_is_not_told_back_and_project_news_is_read_once_per_cursor() {
        let (_dir, db) = db_with("s1", SessionState::Working);
        let turns = NextTurnService::new(&db);
        SessionLifecycle::new(&db).stop("s1", &Stop { cause: StopCause::UserInterrupt, detail: None, retry: Retry::Never }).unwrap();
        assert_eq!(turns.compose("s1", &TurnFacts::default(), None).unwrap(), None);

        let project = FakeProject(Mutex::default());
        let turn = turns.compose("s1", &TurnFacts::default(), Some(&project)).unwrap().unwrap();
        assert!(turn.text.contains("- Check `ci / test` failed on #12"), "{}", turn.text);
        turns.commit("s1", &turn).unwrap();
        turns.compose("s1", &TurnFacts::default(), Some(&project)).unwrap();
        let asked = project.0.lock().unwrap().clone();
        let started = SessionService::new(&db).get("s1").unwrap().unwrap().started_at;
        assert_eq!(asked[0], started, "first read from the session's start");
        assert!(asked[1] >= asked[0], "then from where the last note left off");
        assert!(turns.compose("ghost", &TurnFacts::default(), None).is_err());
    }
}
