-- The Linear tickets of a chat outside projects (`ProjectSources::chat_tickets`): named in its title or summary, or in
-- the branches of its places and of the pull requests it opened. A project's tickets are its resources instead.
CREATE TABLE session_tickets (
  session_id TEXT NOT NULL,
  identifier TEXT NOT NULL,   -- ENG-123
  url TEXT,                   -- NULL: Linear did not know it when it was asked
  title TEXT,
  state TEXT,                 -- as Linear names it
  asked_at TEXT NOT NULL,     -- each identifier is asked about once per chat
  PRIMARY KEY (session_id, identifier)
);
