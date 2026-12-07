-- The unseen dot: a session changed (finished, blocked, failed, published an artifact) since the user last opened it.
ALTER TABLE sessions ADD COLUMN seen_at TEXT;     -- when the user last opened it
ALTER TABLE sessions ADD COLUMN changed_at TEXT;  -- when it last changed on its own; NULL until it does

-- A turn ended (finished, blocked, failed): news until the session is opened. A trigger, because the state is written by
-- the app and by `cockpit hook` (an installed CLI may be older than the app); `seen_at` is forgotten since timestamps are
-- whole seconds and comparing the two alone would miss a change in the second it was last seen.
CREATE TRIGGER sessions_turn_ended AFTER UPDATE OF state ON sessions
WHEN NEW.state <> 'working' AND (OLD.state = 'working' OR (NEW.state = 'failed' AND OLD.state <> 'failed'))
BEGIN
  UPDATE sessions SET changed_at = NEW.updated_at, seen_at = NULL WHERE id = NEW.id;
END;
