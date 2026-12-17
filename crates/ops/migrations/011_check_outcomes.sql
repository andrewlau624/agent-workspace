-- Check runs keyed by GitHub's check run id, with their outcome decided once. A name is not unique on a commit:
-- two workflows can each run a job called "build", and one passing must not hide the other failing.
-- `failed` stays and means outcome = 'failed', for the SQL that reads it. The table only mirrors GitHub and is
-- rewritten at every sync, so it is rebuilt empty rather than migrated.
DROP TABLE pr_checks;
CREATE TABLE pr_checks (
  work_item_id TEXT NOT NULL,
  check_id INTEGER NOT NULL,      -- GitHub's id of the check run
  name TEXT NOT NULL,
  status TEXT NOT NULL,           -- queued | in_progress | completed | ...
  conclusion TEXT NOT NULL DEFAULT '',
  outcome TEXT NOT NULL,          -- CheckOutcome
  failed INTEGER NOT NULL DEFAULT 0,
  url TEXT,
  started_at TEXT,
  completed_at TEXT,
  PRIMARY KEY (work_item_id, check_id)
);
