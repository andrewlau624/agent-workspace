-- Model routing (`crate::routing`): what each model was measured to cost and how fast it wrote, the
-- plan's usage windows, and why a child session runs the model it runs.

CREATE TABLE model_turns (       -- one model's share of one turn, as the harness reported it
  id INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL,
  harness TEXT NOT NULL,         -- Harness
  model TEXT NOT NULL,           -- the id the harness reported (Claude: the API model id; OpenCode: providerID/modelID)
  input_tokens INTEGER NOT NULL,
  output_tokens INTEGER NOT NULL,
  cache_read_tokens INTEGER NOT NULL,
  cache_write_tokens INTEGER NOT NULL,
  cost_usd REAL,                 -- NULL: the harness reports no cost
  timed_output_tokens INTEGER NOT NULL, -- output tokens of the responses whose generation was timed
  generation_ms INTEGER,         -- how long those responses took to write; NULL: none was timed
  recorded_at TEXT NOT NULL
);
CREATE INDEX model_turns_model ON model_turns (harness, model);

CREATE TABLE model_prices (      -- list prices a provider publishes (OpenCode's model metadata), US$ per million tokens
  harness TEXT NOT NULL,
  model TEXT NOT NULL,
  input_per_m REAL NOT NULL,
  output_per_m REAL NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (harness, model)
);

CREATE TABLE model_aliases (     -- a model name a harness accepts and the model id it resolves to (Claude Code: sonnet → claude-sonnet-…)
  harness TEXT NOT NULL,
  alias TEXT NOT NULL,
  model TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (harness, alias)
);

CREATE TABLE usage_windows (     -- the latest reported state of each plan usage window
  kind TEXT PRIMARY KEY,         -- UsageWindowKind
  used_percent REAL,             -- 0..100
  resets_at TEXT,                -- RFC 3339
  status TEXT,                   -- LimitStatus; NULL when the report had none (plan usage)
  is_using_overage INTEGER,
  updated_at TEXT NOT NULL
);

-- Who chose a child's model (ModelSource), and for `routed` the window and share of it used that triggered it.
ALTER TABLE child_sessions ADD COLUMN model_source TEXT;
ALTER TABLE child_sessions ADD COLUMN routed_window TEXT;
ALTER TABLE child_sessions ADD COLUMN routed_percent REAL;
