-- A session waiting on a pull request's CI checks (`crate::check_watch`, the MCP tool `watch_checks`). The app's GitHub
-- poll reads the checks from the ops crate; when they finish the session is told once and its row is deleted.

CREATE TABLE check_watches (
  session_id TEXT NOT NULL,
  repo TEXT NOT NULL,         -- owner/name
  number INTEGER NOT NULL,
  url TEXT NOT NULL,          -- the pull request's canonical URL (`cockpit_core::refs::Ref::url`)
  created_at TEXT NOT NULL,   -- (re)armed at; only checks read by a sync started after this count
  PRIMARY KEY (session_id, repo, number)
);
