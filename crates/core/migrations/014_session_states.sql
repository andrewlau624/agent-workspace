-- What started each session (`StartedBy`); NULL on sessions recorded before it was kept (shown as unknown, never guessed).
ALTER TABLE sessions ADD COLUMN started_by TEXT;
-- The app closed the session's resting process to save memory (`SleepCause`: idle | cap) and when; it reopens on the
-- next send. Cleared once the session works again (`SessionService::seen`) or stops (`SessionLifecycle::stop`).
ALTER TABLE sessions ADD COLUMN sleep_cause TEXT;
ALTER TABLE sessions ADD COLUMN slept_at TEXT;
