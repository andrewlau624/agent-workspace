CREATE TABLE session_settings (  -- per-session choices and facts the sessions row has no column for
  session_id TEXT PRIMARY KEY,   -- sessions.id (the model choice lives in sessions.model)
  permission_mode TEXT,          -- PermissionMode; applied when the session is reopened
  effort TEXT,                   -- Effort; applied when the session is reopened
  cost_usd REAL,                 -- session total last reported by the SDK (`result.total_cost_usd`)
  context_window INTEGER,        -- the session's context window size, last reported by the SDK
  updated_at TEXT NOT NULL
);
