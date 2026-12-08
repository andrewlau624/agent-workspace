-- Which tables changed, so the app refreshes only the views that read them. One row per table (`topic` = table name),
-- bumped by AFTER INSERT/UPDATE/DELETE triggers that `db::Db::migrate` installs on every table of every namespace
-- (cockpit_core::changes). Triggers, because hooks and an installed CLI write from other processes, possibly older builds.
CREATE TABLE changes (
  topic   TEXT PRIMARY KEY,
  version INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
