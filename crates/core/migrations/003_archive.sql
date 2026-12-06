-- Archived sessions and work items stay in the database but leave every default list.
ALTER TABLE sessions ADD COLUMN archived_at TEXT;
ALTER TABLE work_items ADD COLUMN archived_at TEXT;
