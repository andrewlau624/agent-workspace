-- Check runs and commit statuses, each with an outcome decided once. A name is not unique on a commit (two
-- workflows can each run a job called "build"), and a commit status has an id of its own, so a row is keyed by
-- where it came from and GitHub's id. `failed` stays and means outcome = 'failed', for the SQL that reads it.
CREATE TABLE pr_checks_new (
  work_item_id TEXT NOT NULL,
  source TEXT NOT NULL DEFAULT 'check_run',  -- CheckSource
  check_id INTEGER NOT NULL,                 -- GitHub's id of the check run or status
  name TEXT NOT NULL,
  status TEXT NOT NULL,                      -- queued | in_progress | completed | pending ...
  conclusion TEXT NOT NULL DEFAULT '',
  outcome TEXT NOT NULL,                     -- CheckOutcome
  failed INTEGER NOT NULL DEFAULT 0,
  url TEXT,
  started_at TEXT,
  completed_at TEXT,
  PRIMARY KEY (work_item_id, source, check_id)
);
-- Rows already there keep their place (closed pull requests too). They have no GitHub id, so the row id stands in
-- until the next sync of an open pull request rewrites them. A completed row with a conclusion outside GitHub's
-- documented set becomes 'unrecognized', which is not a pass.
INSERT INTO pr_checks_new (work_item_id, source, check_id, name, status, conclusion, outcome, failed, url, started_at, completed_at)
SELECT work_item_id, 'check_run', rowid, name, status, conclusion,
  CASE
    WHEN status <> 'completed' THEN 'running'
    WHEN conclusion = 'success' THEN 'passed'
    WHEN conclusion IN ('failure', 'timed_out', 'action_required', 'startup_failure') THEN 'failed'
    WHEN conclusion IN ('cancelled', 'skipped', 'neutral', 'stale') THEN conclusion
    ELSE 'unrecognized'
  END,
  CASE WHEN status = 'completed' AND conclusion IN ('failure', 'timed_out', 'action_required', 'startup_failure') THEN 1 ELSE 0 END,
  url, started_at, completed_at
FROM pr_checks;
DROP TABLE pr_checks;
ALTER TABLE pr_checks_new RENAME TO pr_checks;

-- The head commit `merge_state` was read for: a merge state of an older commit says nothing about this one.
ALTER TABLE work_items ADD COLUMN merge_state_sha TEXT;
