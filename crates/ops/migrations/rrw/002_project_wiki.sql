-- The wiki belongs to a project (work item), not to a repository. Nothing was released with the
-- repository-keyed tables, so they are replaced. A page's body is an artifact of kind `wiki`.
DROP TABLE IF EXISTS wiki_pages;
DROP TABLE IF EXISTS wikis;

CREATE TABLE wikis (
  work_item_id TEXT PRIMARY KEY REFERENCES work_items (id) ON DELETE CASCADE,
  synced_at TEXT,
  status TEXT NOT NULL,
  error TEXT,
  cost_usd REAL NOT NULL DEFAULT 0
);

CREATE TABLE wiki_pages (
  work_item_id TEXT NOT NULL REFERENCES wikis (work_item_id) ON DELETE CASCADE,
  slug TEXT NOT NULL,
  title TEXT NOT NULL,
  parent_slug TEXT,
  position INTEGER NOT NULL DEFAULT 0,
  purpose TEXT NOT NULL DEFAULT '',
  -- JSON list: `<repo label>/<path>`, `note:<slug>`, `sessions`, `prs`.
  sources TEXT NOT NULL DEFAULT '[]',
  -- JSON map, source key -> its version when the page was written (repo commit, note updated_at, fingerprint).
  source_state TEXT NOT NULL DEFAULT '{}',
  -- The artifact (kind `wiki`) holding the body; NULL until the page was written.
  artifact_id TEXT,
  updated_at TEXT,
  PRIMARY KEY (work_item_id, slug)
);
