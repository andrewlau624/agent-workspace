-- Proposals are no longer mirrored into the inbox: small ones are applied when they are made, the
-- rest wait on the Learnings page. Close the mirror items that are still open and drop the link.
UPDATE inbox_items SET state = 'dismissed', answered_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE kind = 'learning' AND state = 'open';
ALTER TABLE learn_proposals DROP COLUMN inbox_item_id;
