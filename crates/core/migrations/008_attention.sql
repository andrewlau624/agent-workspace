-- The "needs attention" feed is derived from the tables that already hold news (cockpit_core::attention);
-- only what the feed itself knows is stored: when each place was last looked at, and which news got a banner.
CREATE TABLE attention_seen (
  subject TEXT PRIMARY KEY,      -- Subject::key(): "session:<id>", "project:<id>", "automation:<name>", "settings:<section>", "app"
  seen_at TEXT NOT NULL          -- the user last had this place open
);
CREATE TABLE attention_notified (
  key TEXT PRIMARY KEY,          -- AttentionItem.key
  notified_at TEXT NOT NULL      -- a banner was shown for it
);

-- A recorded failure can name where it happened and what to do about it (shown as a Problem).
ALTER TABLE errors ADD COLUMN session_id TEXT;
ALTER TABLE errors ADD COLUMN work_item_id TEXT;
ALTER TABLE errors ADD COLUMN remedy TEXT;     -- JSON Remedy
