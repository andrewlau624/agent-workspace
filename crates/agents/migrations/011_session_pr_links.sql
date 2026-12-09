-- The pull requests a session opened or pushed to, from the `pr-link` records Claude Code writes into its transcript
-- (`crate::session_pr`). A chat that started in a scratch folder and `cd`'d into a clone is tied to its PRs by these.

CREATE TABLE session_pr_links (
  session_id TEXT NOT NULL,
  repo TEXT NOT NULL,           -- owner/name
  number INTEGER NOT NULL,
  url TEXT NOT NULL,            -- the pull request's canonical URL (`cockpit_core::refs::Ref::url`)
  first_seen_at TEXT NOT NULL,  -- the record's timestamp, else when it was read
  PRIMARY KEY (session_id, repo, number)
);
CREATE INDEX session_pr_links_pr ON session_pr_links (repo, number);

-- How far each session's transcript was read for `pr-link` records, so a pass reads only what was appended.
CREATE TABLE session_pr_scans (
  session_id TEXT PRIMARY KEY,
  transcript_path TEXT NOT NULL,
  offset INTEGER NOT NULL       -- bytes read, always at a line's end
);
