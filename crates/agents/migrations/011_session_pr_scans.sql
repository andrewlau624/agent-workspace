-- How far each session's transcript was read for `pr-link` records (`crate::session_pr`), so a pass reads only what was
-- appended. The links themselves are core's `session_pr_links` (`cockpit_core::session_links`).
CREATE TABLE session_pr_scans (
  session_id TEXT PRIMARY KEY,
  transcript_path TEXT NOT NULL,
  offset INTEGER NOT NULL       -- bytes read, always at a line's end
);
