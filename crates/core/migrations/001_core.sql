CREATE TABLE events (            -- raw hook events, append-only
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts TEXT NOT NULL,              -- RFC3339 UTC
  harness TEXT NOT NULL,
  session_id TEXT NOT NULL,
  name TEXT NOT NULL,            -- hook event name, e.g. UserPromptSubmit
  cwd TEXT,
  payload TEXT NOT NULL          -- full event JSON
);
CREATE INDEX events_session ON events(session_id, id);
CREATE INDEX events_name ON events(name, id);

CREATE TABLE work_items (
  id TEXT PRIMARY KEY,
  source TEXT NOT NULL,          -- WorkItemSource
  kind TEXT,                     -- issue | pr | NULL for manual
  title TEXT NOT NULL,
  url TEXT UNIQUE,
  repo TEXT,                     -- owner/name
  number INTEGER,
  status TEXT NOT NULL,          -- open | closed | merged | done
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE workspaces (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,            -- WorkspaceKind
  path TEXT,
  repo TEXT,
  branch TEXT,
  work_item_id TEXT REFERENCES work_items(id),
  created_at TEXT NOT NULL
);

CREATE TABLE sessions (
  id TEXT PRIMARY KEY,           -- the harness's own session id
  harness TEXT NOT NULL,
  origin TEXT NOT NULL,
  state TEXT NOT NULL,
  cwd TEXT,
  repo TEXT,
  branch TEXT,
  title TEXT,
  model TEXT,
  transcript_path TEXT,
  work_item_id TEXT REFERENCES work_items(id),
  workspace_id TEXT REFERENCES workspaces(id),
  summary TEXT,
  started_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  ended_at TEXT
);
CREATE INDEX sessions_state ON sessions(state, updated_at);

CREATE TABLE inbox_items (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,            -- InboxKind
  state TEXT NOT NULL,           -- InboxState
  session_id TEXT,
  work_item_id TEXT,
  title TEXT NOT NULL,
  body TEXT NOT NULL DEFAULT '',
  payload TEXT NOT NULL DEFAULT '{}',  -- kind-specific JSON (options, schema, diff, ref ids)
  answer TEXT,                   -- JSON once answered
  notified_at TEXT,              -- set when a macOS notification was sent
  created_at TEXT NOT NULL,
  answered_at TEXT
);
CREATE INDEX inbox_state ON inbox_items(state, created_at);

CREATE TABLE artifacts (
  id TEXT PRIMARY KEY,
  work_item_id TEXT,
  session_id TEXT,
  title TEXT NOT NULL,
  kind TEXT NOT NULL,            -- markdown | mermaid
  path TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);

CREATE TABLE errors (            -- failures that must not break a host session (hooks)
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts TEXT NOT NULL, origin TEXT NOT NULL, message TEXT NOT NULL
);
