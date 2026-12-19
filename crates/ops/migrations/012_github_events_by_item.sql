-- The attention feed asks, per pull request or issue, for the newest review or comment event
-- (`attention/sources.rs`): by item and kind, newest first, without scanning the log.
CREATE INDEX github_events_item ON github_events(work_item_id, kind, occurred_at);
