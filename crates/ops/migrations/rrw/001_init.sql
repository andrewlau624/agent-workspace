-- Reviews, recordings and wiki (namespace `ops_rrw`, so its versions never collide with `ops`).
CREATE TABLE reviews (
  id TEXT PRIMARY KEY,
  -- What is reviewed: `pr:owner/name#12` or `dir:/abs/folder@branch`. Findings carry over between reviews of one target.
  target_key TEXT NOT NULL,
  work_item_id TEXT,
  session_id TEXT,
  repo TEXT,
  pr_number INTEGER,
  folder TEXT,
  branch TEXT,
  base_sha TEXT,
  head_sha TEXT,
  incremental INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL,
  summary TEXT,
  error TEXT,
  cost_usd REAL NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  finished_at TEXT
);
CREATE INDEX reviews_target ON reviews (target_key, created_at);

CREATE TABLE review_findings (
  id TEXT PRIMARY KEY,
  review_id TEXT NOT NULL REFERENCES reviews (id) ON DELETE CASCADE,
  target_key TEXT NOT NULL,
  file TEXT NOT NULL,
  line_start INTEGER NOT NULL,
  line_end INTEGER NOT NULL,
  severity TEXT NOT NULL,
  title TEXT NOT NULL,
  explanation TEXT NOT NULL,
  suggested_fix TEXT,
  validated INTEGER NOT NULL DEFAULT 0,
  validation_note TEXT,
  state TEXT NOT NULL,
  state_changed_at TEXT,
  sent_session_id TEXT,
  posted_url TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX review_findings_target ON review_findings (target_key);

CREATE TABLE pr_analyses (
  repo TEXT NOT NULL,
  number INTEGER NOT NULL,
  head_sha TEXT NOT NULL,
  summary TEXT NOT NULL,
  risk TEXT NOT NULL,
  risk_reason TEXT NOT NULL,
  checks TEXT NOT NULL,
  cost_usd REAL NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  PRIMARY KEY (repo, number, head_sha)
);

CREATE TABLE recordings (
  id TEXT PRIMARY KEY,
  work_item_id TEXT,
  session_id TEXT,
  folder TEXT NOT NULL,
  title TEXT NOT NULL,
  status TEXT NOT NULL,
  trigger TEXT NOT NULL,
  plan_source TEXT NOT NULL,
  run_command TEXT,
  url TEXT,
  head_sha TEXT,
  summary TEXT,
  error TEXT,
  cost_usd REAL NOT NULL DEFAULT 0,
  dir TEXT NOT NULL,
  pid INTEGER,
  started_at TEXT NOT NULL,
  finished_at TEXT
);
CREATE INDEX recordings_item ON recordings (work_item_id, started_at);
CREATE INDEX recordings_session ON recordings (session_id, started_at);

CREATE TABLE recording_steps (
  recording_id TEXT NOT NULL REFERENCES recordings (id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  title TEXT NOT NULL,
  instruction TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL,
  started_at TEXT,
  duration_ms INTEGER,
  image TEXT,
  note TEXT,
  PRIMARY KEY (recording_id, idx)
);

-- Per project: how to start it and where it answers.
CREATE TABLE verify_settings (
  work_item_id TEXT PRIMARY KEY,
  run_command TEXT,
  url TEXT,
  updated_at TEXT NOT NULL
);

CREATE TABLE rrw_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE wikis (
  repo_key TEXT PRIMARY KEY,
  folder TEXT NOT NULL,
  commit_sha TEXT,
  synced_at TEXT,
  status TEXT NOT NULL,
  error TEXT,
  cost_usd REAL NOT NULL DEFAULT 0
);

CREATE TABLE wiki_pages (
  repo_key TEXT NOT NULL REFERENCES wikis (repo_key) ON DELETE CASCADE,
  slug TEXT NOT NULL,
  title TEXT NOT NULL,
  parent_slug TEXT,
  position INTEGER NOT NULL DEFAULT 0,
  purpose TEXT NOT NULL DEFAULT '',
  markdown TEXT NOT NULL DEFAULT '',
  sources TEXT NOT NULL DEFAULT '[]',
  commit_sha TEXT,
  updated_at TEXT,
  PRIMARY KEY (repo_key, slug)
);
