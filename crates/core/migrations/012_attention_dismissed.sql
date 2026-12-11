-- Items the user cleared from the feed (cockpit_core::attention::AttentionService::dismiss): each stays out of it
-- until it happens again, i.e. while its created_at is not newer than dismissed_at.
CREATE TABLE attention_dismissed (
  key TEXT PRIMARY KEY,          -- AttentionItem.key
  dismissed_at TEXT NOT NULL
);
