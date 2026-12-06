-- Entries are recorded as approved: there is no review step and no inbox digest.
UPDATE brag_entries SET status = 'approved' WHERE status = 'candidate';
ALTER TABLE brag_entries ADD COLUMN edited_at TEXT;  -- set when the user rewords an entry; such an entry is never refreshed
DROP TABLE brag_digests;
