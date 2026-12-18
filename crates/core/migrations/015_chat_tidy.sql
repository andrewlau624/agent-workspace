-- When the user last sent the chat a message (the composer, `cockpit sessions send`, an answer's follow-up note);
-- NULL: never, or before it was kept. Chat tidy reads it: a side chat the user never wrote to is merged-and-untouched.
ALTER TABLE sessions ADD COLUMN user_sent_at TEXT;
-- Chats that exist now were not tracked, so none of them reads as "never written to": only chats started after this are.
UPDATE sessions SET user_sent_at = started_at;
-- Who archived the chat (`ArchivedBy`) and, for a rule, why (`ArchiveReason`). Set and cleared with `archived_at`.
ALTER TABLE sessions ADD COLUMN archived_by TEXT;
ALTER TABLE sessions ADD COLUMN archive_reason TEXT;
-- Until now only the user archived.
UPDATE sessions SET archived_by = 'user' WHERE archived_at IS NOT NULL;
