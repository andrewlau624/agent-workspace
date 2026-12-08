-- How a session last stopped, and whether it is to be tried again (`cockpit_core::lifecycle`).
ALTER TABLE sessions ADD COLUMN stop_cause TEXT;            -- StopCause; NULL: it never stopped on its own
ALTER TABLE sessions ADD COLUMN stop_detail TEXT;           -- what the harness said, for the user and the agent
ALTER TABLE sessions ADD COLUMN stopped_at TEXT;
ALTER TABLE sessions ADD COLUMN retry_at TEXT;              -- the scheduler resumes it then; NULL: no retry pending
ALTER TABLE sessions ADD COLUMN stop_acknowledged_at TEXT;  -- the agent was told (the next-turn note went out)
ALTER TABLE sessions ADD COLUMN stop_attempts INTEGER NOT NULL DEFAULT 0;  -- backoff retries since the last turn that went through
ALTER TABLE sessions ADD COLUMN stop_context TEXT;          -- JSON StopContext: what was in flight when it stopped
-- The subagents and background tasks running now (JSON [RunningTask]); the session is `background` while any run.
ALTER TABLE sessions ADD COLUMN background_tasks TEXT;

-- The session whose agent linked a project resource (`link_for_session`), so it is not told its own link as news.
ALTER TABLE project_resources ADD COLUMN linked_by_session TEXT;

CREATE INDEX sessions_retry_at ON sessions (retry_at) WHERE retry_at IS NOT NULL;

-- What a session is told with its next turn (`cockpit_core::next_turn`): late answers, child results, notices.
CREATE TABLE session_notes (
  id INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL,
  kind TEXT NOT NULL,                -- NoteKind
  text TEXT NOT NULL,
  created_at TEXT NOT NULL,
  delivered_at TEXT
);
CREATE INDEX session_notes_pending ON session_notes (session_id) WHERE delivered_at IS NULL;

-- The messages the user queued while a turn ran, mirrored from the sidecar so they outlive its process.
CREATE TABLE session_queue (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL,
  position INTEGER NOT NULL,
  text TEXT NOT NULL,
  attachments INTEGER NOT NULL DEFAULT 0,
  queued_at TEXT NOT NULL
);
CREATE INDEX session_queue_session ON session_queue (session_id, position);

-- Where each session's project news was last read up to (`SessionNotes`), per source.
CREATE TABLE session_note_cursors (
  session_id TEXT NOT NULL,
  source TEXT NOT NULL,
  cursor TEXT NOT NULL,
  PRIMARY KEY (session_id, source)
);

-- A turn that ends with background work still running is not news yet: `background` is still at work.
DROP TRIGGER sessions_turn_ended;
CREATE TRIGGER sessions_turn_ended AFTER UPDATE OF state ON sessions
WHEN NEW.state NOT IN ('working', 'background') AND (OLD.state IN ('working', 'background') OR (NEW.state = 'failed' AND OLD.state <> 'failed'))
BEGIN
  UPDATE sessions SET changed_at = NEW.updated_at, seen_at = NULL WHERE id = NEW.id;
END;
