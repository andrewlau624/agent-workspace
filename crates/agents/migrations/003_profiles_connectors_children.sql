CREATE TABLE agent_profiles (    -- named presets a session can be started from (nothing is written under ~/.claude)
  id TEXT PRIMARY KEY,
  builtin_key TEXT,              -- which starter this row came from (general, reviewer, ...); NULL for the user's own
  name TEXT NOT NULL,
  avatar_emoji TEXT NOT NULL DEFAULT '',
  avatar_color TEXT NOT NULL DEFAULT '',   -- a colour seed the UI turns into a tint
  description TEXT NOT NULL DEFAULT '',
  prompt_append TEXT NOT NULL DEFAULT '',  -- appended to Claude Code's own system prompt
  harness TEXT NOT NULL,         -- Harness
  model TEXT,                    -- NULL = the harness default
  effort TEXT,                   -- Effort; NULL = the harness default
  thinking TEXT,                 -- ThinkingMode; NULL = the app default (adaptive)
  permission_mode TEXT,          -- PermissionMode; NULL = default
  allowed_tools TEXT NOT NULL DEFAULT '[]',     -- JSON string[]: pre-approved tools (SDK allowedTools)
  disallowed_tools TEXT NOT NULL DEFAULT '[]',  -- JSON string[]: removed tools (SDK disallowedTools)
  mcp_servers TEXT,              -- JSON string[] of server names left on; NULL = every configured server
  skills TEXT NOT NULL DEFAULT '[]',            -- JSON string[]: skills the profile is told to prefer
  folder TEXT NOT NULL DEFAULT 'project',       -- FolderBehaviour
  position INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE session_profiles (  -- the profile a session was started from, as it was at that moment
  session_id TEXT PRIMARY KEY,   -- sessions.id
  profile_id TEXT NOT NULL,      -- agent_profiles.id (the profile may since have changed or gone)
  profile_name TEXT NOT NULL,
  applied TEXT NOT NULL,         -- JSON AppliedProfile: what the session was given; reused when it is reopened
  created_at TEXT NOT NULL
);
CREATE INDEX session_profiles_profile ON session_profiles (profile_id, created_at);

CREATE TABLE agent_settings (    -- small app-wide choices of this crate (children.max, children.require_approval, profiles.seeded)
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE connector_names (   -- the MCP server names the Claude CLI last listed; profiles turn "only these" into the rest disallowed
  name TEXT PRIMARY KEY,
  seen_at TEXT NOT NULL
);

CREATE TABLE child_sessions (    -- a session started by another session, in its own worktree
  id TEXT PRIMARY KEY,
  parent_session_id TEXT NOT NULL,
  session_id TEXT,               -- sessions.id once it started
  task TEXT NOT NULL,
  profile_id TEXT,
  state TEXT NOT NULL,           -- ChildState
  workspace_id TEXT,             -- workspaces.id (ops owns the table)
  worktree_path TEXT,
  branch TEXT,
  inbox_item_id TEXT,            -- the decision card that asked for it
  error TEXT,
  worktree_removed_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX child_sessions_parent ON child_sessions (parent_session_id, created_at);
CREATE INDEX child_sessions_session ON child_sessions (session_id);
