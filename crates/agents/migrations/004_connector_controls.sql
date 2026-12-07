ALTER TABLE connector_names ADD COLUMN target TEXT NOT NULL DEFAULT '';        -- the command or URL as the CLI listed it (secrets masked)
ALTER TABLE connector_names ADD COLUMN transport TEXT NOT NULL DEFAULT 'stdio'; -- ConnectorTransport

CREATE TABLE connector_tools (   -- a connector's tools as a hosted session last reported them (`claude mcp list` prints none)
  name TEXT PRIMARY KEY,
  tools TEXT NOT NULL,           -- JSON ConnectorTool[]
  seen_at TEXT NOT NULL,
  session_id TEXT,
  added TEXT NOT NULL DEFAULT '[]',    -- JSON string[]: tool names new since the snapshot before
  removed TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE connector_policy (  -- which connectors and tools are switched off, per level
  kind TEXT NOT NULL,            -- global | project | profile
  target_id TEXT NOT NULL DEFAULT '',  -- work item id or profile id; '' for global
  policy TEXT NOT NULL,          -- JSON ConnectorPolicy
  updated_at TEXT NOT NULL,
  PRIMARY KEY (kind, target_id)
);

CREATE TABLE session_connectors (-- what a session was started without; applied again when it is reopened
  session_id TEXT PRIMARY KEY,
  off TEXT NOT NULL DEFAULT '[]',        -- JSON string[]: connector names not started
  tools_off TEXT NOT NULL DEFAULT '[]',  -- JSON string[]: full tool names removed
  updated_at TEXT NOT NULL
);

CREATE TABLE connector_calls (   -- one row per connector tool call seen in a hosted session
  id TEXT PRIMARY KEY,           -- the tool call's id
  session_id TEXT NOT NULL,
  server TEXT NOT NULL,          -- the tool-name form of the connector (claude_ai_Linear), or github
  tool TEXT NOT NULL,
  at TEXT NOT NULL,
  ok INTEGER                     -- NULL until its result is seen
);
CREATE INDEX connector_calls_server ON connector_calls (server, at);
CREATE INDEX connector_calls_session ON connector_calls (session_id);

CREATE TABLE connector_memory (  -- what one copy of a local connector was last measured at
  name TEXT PRIMARY KEY,
  per_session_mb REAL NOT NULL,
  measured_at TEXT NOT NULL
);

ALTER TABLE agent_profiles ADD COLUMN read_only INTEGER NOT NULL DEFAULT 0;  -- no file changes at all, Bash included (OS sandbox)
UPDATE agent_profiles SET read_only = 1 WHERE builtin_key IN ('reviewer', 'explainer');
