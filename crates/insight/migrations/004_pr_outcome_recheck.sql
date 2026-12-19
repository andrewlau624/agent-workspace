-- A merged pull request is read again for a while (a revert shows up days after the merge), a missing one is retried
-- with a growing delay (a 404 can be lost access), and what was read is kept so a later session that links the same
-- pull request still gets its signals without asking GitHub.
ALTER TABLE skill_pr_outcomes ADD COLUMN settled_at TEXT;   -- when the verdict first became this one
ALTER TABLE skill_pr_outcomes ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;  -- consecutive 404s (verdict missing)
ALTER TABLE skill_pr_outcomes ADD COLUMN outcome TEXT;      -- the PrOutcome as JSON; NULL on rows from before: read once more
UPDATE skill_pr_outcomes SET settled_at = checked_at;
