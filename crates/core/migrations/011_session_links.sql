-- The pull requests a session acted on (opened, pushed to, commented on): from the `pr-link` records Claude Code writes
-- into its transcript, or linked by the user (`crate::session_links`). A chat that started in a scratch folder and
-- `cd`'d into a clone is tied to its PRs by these.
CREATE TABLE session_pr_links (
  session_id TEXT NOT NULL,
  repo TEXT NOT NULL,           -- owner/name
  number INTEGER NOT NULL,
  url TEXT NOT NULL,            -- the pull request's canonical URL (`crate::refs::Ref::url`)
  source TEXT NOT NULL,         -- LinkSource
  first_seen_at TEXT NOT NULL,  -- the record's timestamp, else when it was linked
  detached_at TEXT,             -- the user took it off the session: it no longer counts, and a transcript re-read does not bring it back
  PRIMARY KEY (session_id, repo, number)
);
CREATE INDEX session_pr_links_pr ON session_pr_links (repo, number);
