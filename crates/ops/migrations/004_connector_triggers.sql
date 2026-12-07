CREATE TABLE trigger_seen (      -- items a connector trigger has already seen: "new" means "not in here"
  workflow TEXT NOT NULL,
  trigger_index INTEGER NOT NULL DEFAULT 0,
  item_id TEXT NOT NULL,
  first_seen_at TEXT NOT NULL,
  PRIMARY KEY (workflow, trigger_index, item_id)
);

CREATE TABLE trigger_checks (    -- the last check of a connector trigger (a dry run is not recorded)
  workflow TEXT NOT NULL,
  trigger_index INTEGER NOT NULL DEFAULT 0,
  checked_at TEXT NOT NULL,
  found INTEGER NOT NULL DEFAULT 0,      -- items the check listed
  started INTEGER NOT NULL DEFAULT 0,    -- runs it started
  error TEXT,
  failures INTEGER NOT NULL DEFAULT 0,   -- failed checks in a row
  PRIMARY KEY (workflow, trigger_index)
);

CREATE TABLE run_sources (       -- what a run started by a connector trigger is about
  run_id TEXT PRIMARY KEY,       -- workflow_runs.id
  connector TEXT NOT NULL,
  item_id TEXT NOT NULL,
  title TEXT NOT NULL,
  url TEXT
);
