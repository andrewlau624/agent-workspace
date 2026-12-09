-- The command the user last ran from "Run…" in a terminal of each repo (`TerminalCommandService`), offered again next
-- time. Keyed by the place's repo (`owner/name`, or the folder's path outside git).
CREATE TABLE terminal_commands (
  repo TEXT PRIMARY KEY,
  command TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
