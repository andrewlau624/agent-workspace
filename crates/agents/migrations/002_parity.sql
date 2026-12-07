CREATE TABLE session_rewinds (   -- a conversation rewound in the app and not continued yet
  session_id TEXT PRIMARY KEY,   -- sessions.id
  resume_at TEXT NOT NULL,       -- uuid of the transcript entry the conversation now ends at
  old_leaf TEXT NOT NULL,        -- uuid of the transcript's last entry when it was rewound; the row holds while the file still ends there
  created_at TEXT NOT NULL
);

CREATE TABLE prompt_history (    -- every prompt sent from the app, for recall in the composer
  id TEXT PRIMARY KEY,
  cwd TEXT NOT NULL,             -- the folder the session works in: history is per project folder
  session_id TEXT,
  text TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX prompt_history_cwd ON prompt_history (cwd, created_at);
