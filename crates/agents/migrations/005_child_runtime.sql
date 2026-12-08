-- The runtime a child was asked to run on: harness (claude_code | opencode), model, and the
-- image/PDF paths sent with its first prompt (a JSON array). NULL = the profile's or the parent's.
ALTER TABLE child_sessions ADD COLUMN harness TEXT;
ALTER TABLE child_sessions ADD COLUMN model TEXT;
ALTER TABLE child_sessions ADD COLUMN images TEXT;
