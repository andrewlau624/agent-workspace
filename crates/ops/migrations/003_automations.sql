-- Automations: what a run did and cost, parking, locks per (automation, project), health.
ALTER TABLE workflow_runs ADD COLUMN scope_key TEXT NOT NULL DEFAULT '';   -- the issue or PR (work item id) the run is about; '' for none
ALTER TABLE workflow_runs ADD COLUMN work_item_id TEXT;                    -- the project the run's session belongs to
ALTER TABLE workflow_runs ADD COLUMN outcome TEXT;                         -- RunOutcome
ALTER TABLE workflow_runs ADD COLUMN summary TEXT;                         -- one line: what it did
ALTER TABLE workflow_runs ADD COLUMN cost_usd REAL NOT NULL DEFAULT 0;
ALTER TABLE workflow_runs ADD COLUMN turns INTEGER NOT NULL DEFAULT 0;
ALTER TABLE workflow_runs ADD COLUMN inbox_item_id TEXT;                   -- the decision a waiting run is parked on
ALTER TABLE workflow_runs ADD COLUMN stage TEXT;                           -- RunStage: where a waiting run picks up
ALTER TABLE workflow_runs ADD COLUMN published TEXT;                       -- JSON Published, when the app pushed

ALTER TABLE workflow_state ADD COLUMN consecutive_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE workflow_state ADD COLUMN paused_reason TEXT;                  -- set when the automation paused itself

-- Replaces workflow_state.running_run_id: one run per (automation, issue or PR) at a time.
CREATE TABLE workflow_locks (
  workflow TEXT NOT NULL,
  scope_key TEXT NOT NULL,
  run_id TEXT NOT NULL,
  agent INTEGER NOT NULL DEFAULT 0,   -- counts against the concurrent agent cap
  locked_at TEXT NOT NULL,
  PRIMARY KEY (workflow, scope_key)
);

-- GitHub events waiting for their lock or a free agent slot: the newest per (automation, item).
CREATE TABLE workflow_pending (
  workflow TEXT NOT NULL,
  scope_key TEXT NOT NULL,
  event_id INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (workflow, scope_key)
);

-- What an automation remembers per issue or PR (or per folder): its session, whether the user
-- approved pushing there, and the last commit a review covered.
CREATE TABLE workflow_sessions (
  workflow TEXT NOT NULL,
  scope_key TEXT NOT NULL,
  session_id TEXT,
  push_approved INTEGER NOT NULL DEFAULT 0,
  reviewed_sha TEXT,
  findings TEXT NOT NULL DEFAULT '[]',
  updated_at TEXT NOT NULL,
  PRIMARY KEY (workflow, scope_key)
);

-- An automation proposed in plain words, waiting for the user's yes on its decision card.
CREATE TABLE workflow_proposals (
  inbox_item_id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  yaml TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'open',   -- open | created | declined
  created_at TEXT NOT NULL
);
