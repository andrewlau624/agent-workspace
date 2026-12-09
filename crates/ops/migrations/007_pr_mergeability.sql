-- A pull request's mergeability as GitHub's GraphQL reports it, synced with its review state.
ALTER TABLE work_items ADD COLUMN is_draft INTEGER NOT NULL DEFAULT 0;
ALTER TABLE work_items ADD COLUMN mergeable TEXT;      -- Mergeable: mergeable | conflicting | unknown; NULL: not known
ALTER TABLE work_items ADD COLUMN merge_state TEXT;    -- MergeState (mergeStateStatus): behind | blocked | clean | dirty | draft | has_hooks | unknown | unstable
