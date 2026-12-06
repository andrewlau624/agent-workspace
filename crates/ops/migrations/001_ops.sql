CREATE TABLE github_cache (       -- conditional-request cache, one row per API path
  url TEXT PRIMARY KEY,
  etag TEXT,
  body TEXT NOT NULL,
  poll_interval INTEGER,          -- seconds, from x-poll-interval
  fetched_at TEXT NOT NULL        -- last time the network was asked (200 or 304)
);

CREATE TABLE github_repos (       -- events older than first_synced_at are history, not news
  repo TEXT PRIMARY KEY,
  first_synced_at TEXT NOT NULL
);

CREATE TABLE github_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  key TEXT NOT NULL UNIQUE,       -- makes each upstream fact fire once
  kind TEXT NOT NULL,             -- GithubEventKind
  repo TEXT NOT NULL,
  number INTEGER,
  work_item_id TEXT,
  url TEXT,
  author TEXT,
  title TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT '',
  payload TEXT NOT NULL DEFAULT '{}',
  occurred_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX github_events_kind ON github_events(kind, id);

CREATE TABLE workflow_state (     -- scheduler state, one row per workflow name
  name TEXT PRIMARY KEY,
  next_run TEXT,                  -- RFC3339 UTC; NULL for github/manual triggers
  event_cursor INTEGER NOT NULL DEFAULT 0,  -- last github_events.id consumed
  trigger_sig TEXT,               -- next_run is recomputed when the trigger changes
  running_run_id TEXT,            -- the lock: at most one run per workflow
  updated_at TEXT NOT NULL
);

CREATE TABLE workflow_runs (
  id TEXT PRIMARY KEY,
  workflow TEXT NOT NULL,
  reason TEXT NOT NULL,           -- RunReason
  status TEXT NOT NULL,           -- RunStatus
  pid INTEGER,                    -- the cockpit process driving the run (stale-lock detection)
  session_id TEXT,
  event_id INTEGER,
  cwd TEXT,
  output_tail TEXT NOT NULL DEFAULT '',
  error TEXT,
  started_at TEXT NOT NULL,
  finished_at TEXT
);
CREATE INDEX workflow_runs_wf ON workflow_runs(workflow, started_at);
