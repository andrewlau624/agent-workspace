CREATE TABLE session_launches (  -- what each session was started with (launch::LaunchRecord); reopen and fork start from it
  session_id TEXT PRIMARY KEY,   -- sessions.id
  record TEXT NOT NULL,          -- JSON LaunchRecord
  created_at TEXT NOT NULL
);
