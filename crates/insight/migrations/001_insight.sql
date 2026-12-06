-- Skill telemetry (spec §8) and brag sheet (spec §9). Owned by cockpit-insight.

CREATE TABLE skills (               -- inventory of installed skills, refreshed by `skills ingest|inventory`
  name TEXT PRIMARY KEY,            -- as the Skill tool names it (`plugin:skill` for plugin skills)
  source TEXT NOT NULL,             -- SkillSource
  path TEXT NOT NULL,               -- directory holding SKILL.md
  description TEXT NOT NULL DEFAULT '',
  version TEXT,                     -- git:<sha> or mtime:<hash>
  version_changed_at TEXT,          -- commit date or SKILL.md mtime
  seen_at TEXT NOT NULL
);

CREATE TABLE skill_invocations (
  id TEXT PRIMARY KEY,
  invocation_key TEXT NOT NULL UNIQUE,  -- tool_use id, or slash:<session>:<prompt uuid|n>
  skill TEXT NOT NULL,
  skill_version TEXT,
  trigger TEXT NOT NULL,            -- SkillTrigger
  source TEXT NOT NULL,             -- RecordSource (first writer)
  session_id TEXT NOT NULL,
  harness TEXT NOT NULL,
  cwd TEXT,
  repo TEXT,
  model TEXT,
  args TEXT,
  subagent INTEGER NOT NULL DEFAULT 0,
  prompt_index INTEGER NOT NULL DEFAULT 0,  -- user prompts seen in the session when it ran
  started_at TEXT NOT NULL,
  ended_at TEXT,
  duration_ms INTEGER,
  success INTEGER                   -- NULL until the result is seen
);
CREATE INDEX skill_invocations_skill ON skill_invocations(skill, started_at);
CREATE INDEX skill_invocations_session ON skill_invocations(session_id, started_at);

CREATE TABLE quality_signals (
  id TEXT PRIMARY KEY,
  signal_key TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL,               -- SignalKind
  source TEXT NOT NULL,             -- RecordSource
  session_id TEXT NOT NULL,
  invocation_id TEXT REFERENCES skill_invocations(id),
  skill TEXT,
  detail TEXT,
  ts TEXT NOT NULL
);
CREATE INDEX quality_signals_inv ON quality_signals(invocation_id, kind);
CREATE INDEX quality_signals_session ON quality_signals(session_id, kind, ts);

CREATE TABLE session_stats (        -- per-session facts found in hooks and transcripts
  session_id TEXT PRIMARY KEY,
  cwd TEXT,
  repo TEXT,
  branch TEXT,
  title TEXT,
  model TEXT,
  input_tokens INTEGER NOT NULL DEFAULT 0,
  output_tokens INTEGER NOT NULL DEFAULT 0,
  cache_read_tokens INTEGER NOT NULL DEFAULT 0,
  cache_write_tokens INTEGER NOT NULL DEFAULT 0,
  subagent_count INTEGER NOT NULL DEFAULT 0,
  subagent_tokens INTEGER NOT NULL DEFAULT 0,  -- all token kinds, subagent transcripts only
  prompt_count INTEGER NOT NULL DEFAULT 0,
  prompt_text TEXT NOT NULL DEFAULT '',        -- bounded sample of the user's prompts (discovery misses)
  pr_url TEXT,
  transcript_path TEXT,
  first_ts TEXT,
  last_ts TEXT,
  updated_at TEXT NOT NULL
);

CREATE TABLE transcript_files (     -- ingest bookkeeping: skip unchanged files; tokens are kept per file
  path TEXT PRIMARY KEY,
  session_id TEXT NOT NULL,
  is_subagent INTEGER NOT NULL,
  mtime INTEGER NOT NULL,
  size INTEGER NOT NULL,
  input_tokens INTEGER NOT NULL DEFAULT 0,
  output_tokens INTEGER NOT NULL DEFAULT 0,
  cache_read_tokens INTEGER NOT NULL DEFAULT 0,
  cache_write_tokens INTEGER NOT NULL DEFAULT 0,
  ingested_at TEXT NOT NULL
);
CREATE INDEX transcript_files_session ON transcript_files(session_id);

CREATE TABLE brag_entries (
  id TEXT PRIMARY KEY,
  source_ref TEXT NOT NULL UNIQUE,  -- gh:pr:owner/repo#1, gh:review:..., session:<id>, manual:<id>
  source TEXT NOT NULL,             -- BragSource
  date TEXT NOT NULL,               -- YYYY-MM-DD
  title TEXT NOT NULL,
  problem TEXT NOT NULL DEFAULT '',
  action TEXT NOT NULL DEFAULT '',
  result TEXT NOT NULL DEFAULT '',
  links TEXT NOT NULL DEFAULT '[]', -- JSON array of URLs (evidence)
  tags TEXT NOT NULL DEFAULT '[]',  -- JSON array of BragTag
  repo TEXT,
  confidence REAL NOT NULL,
  credited TEXT NOT NULL,           -- Credited
  status TEXT NOT NULL,             -- BragStatus
  session_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX brag_entries_date ON brag_entries(date, status);

CREATE TABLE brag_jobs (            -- session summaries waiting for `brag process`
  session_id TEXT PRIMARY KEY,
  state TEXT NOT NULL,              -- JobState
  transcript_path TEXT,
  cwd TEXT,
  attempts INTEGER NOT NULL DEFAULT 0,
  error TEXT,
  enqueued_at TEXT NOT NULL,        -- last Stop/SessionEnd seen
  processed_at TEXT
);

CREATE TABLE brag_digests (
  inbox_id TEXT PRIMARY KEY,
  period_start TEXT NOT NULL UNIQUE,
  entry_ids TEXT NOT NULL,          -- JSON array
  created_at TEXT NOT NULL,
  applied_at TEXT
);
