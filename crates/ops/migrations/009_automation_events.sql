-- Every event an automation saw and what became of it: the automation's Events tab.
CREATE TABLE automation_events (
  id TEXT PRIMARY KEY,
  workflow TEXT NOT NULL,
  source TEXT NOT NULL,          -- EventSource
  source_key TEXT NOT NULL,      -- the event's identity in its source: github:<event id>, schedule:<time>, connector:<name>:<item>, manual:<run id>
  title TEXT NOT NULL,           -- one line: what the event was
  outcome TEXT NOT NULL,         -- EventOutcome
  reason TEXT,                   -- EventReason: why it did not simply fire
  detail TEXT,                   -- the reason in words
  run_id TEXT,                   -- workflow_runs.id: the run carries the session and the cost
  session_id TEXT,               -- a session the event was delivered to without a run session of its own
  occurred_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (workflow, source_key)
);
CREATE INDEX automation_events_newest ON automation_events (workflow, occurred_at);
CREATE INDEX automation_events_run ON automation_events (run_id);

ALTER TABLE workflow_runs ADD COLUMN failure TEXT;   -- FailureKind of a failed run
