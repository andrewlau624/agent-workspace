-- A repo the app started polling on the user's behalf because a chat opened or pushed to one of its pull requests
-- (`RepoService::follow`), rather than one the user linked. NULL for linked ones.
ALTER TABLE github_repos ADD COLUMN followed_at TEXT;
