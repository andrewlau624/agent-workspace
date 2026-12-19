-- When the user brought the chat back from the Archive. The chat tidy sweep reads it as the user touching the chat:
-- a restored chat is not archived again for its old `updated_at` (nor as merged-and-untouched). NULL: never restored.
ALTER TABLE sessions ADD COLUMN restored_at TEXT;
