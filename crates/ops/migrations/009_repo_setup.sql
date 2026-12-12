-- Each repo's setup recipe (`RepoSetupService`), keyed by the repo as `Workspace::repo` names it (`owner/name`, else
-- the clone's folder name). `run` steps are run by the app in every worktree it makes; `tell` steps go to the agent.
CREATE TABLE repo_setup_steps (
  repo TEXT NOT NULL,
  position INTEGER NOT NULL,
  kind TEXT NOT NULL,
  text TEXT NOT NULL,
  PRIMARY KEY (repo, position)
);

-- The run of a repo's `run` steps in one worktree the app made: queued when the worktree is made, run by the app's
-- background loop, retried on request. `output` is the tail of what the steps printed.
CREATE TABLE worktree_setups (
  workspace_id TEXT PRIMARY KEY,
  repo TEXT NOT NULL,
  path TEXT NOT NULL,
  work_item_id TEXT,
  state TEXT NOT NULL,
  output TEXT NOT NULL DEFAULT '',
  queued_at TEXT NOT NULL,
  started_at TEXT,
  finished_at TEXT
);
