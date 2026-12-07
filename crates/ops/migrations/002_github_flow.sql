-- What GitHub says about an issue or pull request, kept on its work item at every sync.
-- `status` stays the project's own state (the user can mark it done or reopen it);
-- `upstream_state` is the issue's or PR's state on GitHub.
ALTER TABLE work_items ADD COLUMN upstream_state TEXT;     -- UpstreamState: open | closed | merged
ALTER TABLE work_items ADD COLUMN role TEXT;               -- WorkItemRole: author | assignee | review | linked
ALTER TABLE work_items ADD COLUMN author TEXT;
ALTER TABLE work_items ADD COLUMN body TEXT;               -- the ticket text
ALTER TABLE work_items ADD COLUMN head_ref TEXT;           -- a PR's head branch
ALTER TABLE work_items ADD COLUMN head_sha TEXT;
ALTER TABLE work_items ADD COLUMN head_repo TEXT;          -- owner/name holding the head branch (a fork's differs from repo)
ALTER TABLE work_items ADD COLUMN base_ref TEXT;
ALTER TABLE work_items ADD COLUMN review_decision TEXT;    -- approved | changes_requested | review_required
ALTER TABLE work_items ADD COLUMN unresolved_threads INTEGER;  -- NULL: not known
ALTER TABLE work_items ADD COLUMN seen_at TEXT;            -- activity up to here was looked at
ALTER TABLE work_items ADD COLUMN closed_at TEXT;
UPDATE work_items SET upstream_state = status WHERE source = 'github' AND status IN ('open', 'closed', 'merged');

CREATE TABLE pr_checks (          -- the current check runs of a PR's head commit, replaced at every sync
  work_item_id TEXT NOT NULL,
  name TEXT NOT NULL,
  status TEXT NOT NULL,           -- queued | in_progress | completed
  conclusion TEXT NOT NULL DEFAULT '',
  failed INTEGER NOT NULL DEFAULT 0,
  url TEXT,
  started_at TEXT,
  completed_at TEXT,
  PRIMARY KEY (work_item_id, name)
);

-- A linked repository: polled on GitHub, and cloned at `path` so worktrees can be cut from it.
ALTER TABLE github_repos ADD COLUMN path TEXT;
ALTER TABLE github_repos ADD COLUMN added_at TEXT;
ALTER TABLE github_repos ADD COLUMN removed_at TEXT;       -- unlinked by the user: not re-imported from config.toml
ALTER TABLE github_repos ADD COLUMN last_synced_at TEXT;   -- last attempt
ALTER TABLE github_repos ADD COLUMN last_ok_at TEXT;
ALTER TABLE github_repos ADD COLUMN last_error TEXT;       -- NULL when the last sync worked
