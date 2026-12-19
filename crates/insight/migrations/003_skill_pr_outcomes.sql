-- What `skills outcomes` knows for good about a pull request, so it is not asked again every pass:
-- merged and closed pull requests cannot change state, and a missing one stays missing.
CREATE TABLE skill_pr_outcomes (
  pr_url TEXT PRIMARY KEY,
  verdict TEXT NOT NULL,            -- PrVerdict
  checked_at TEXT NOT NULL
);
