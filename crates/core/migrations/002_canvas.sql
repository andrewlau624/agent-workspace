ALTER TABLE sessions ADD COLUMN parent_session_id TEXT;   -- set when a session is forked

CREATE TABLE canvas_nodes (      -- one box on a work item's canvas
  id TEXT PRIMARY KEY,
  work_item_id TEXT NOT NULL REFERENCES work_items(id),
  kind TEXT NOT NULL,            -- CanvasNodeKind
  ref_id TEXT,                   -- session id / artifact id for data-backed nodes, NULL for notes and links
  text TEXT NOT NULL DEFAULT '', -- note body or link URL
  x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (work_item_id, kind, ref_id)
);

CREATE TABLE canvas_edges (
  id TEXT PRIMARY KEY,
  work_item_id TEXT NOT NULL REFERENCES work_items(id),
  from_node TEXT NOT NULL REFERENCES canvas_nodes(id) ON DELETE CASCADE,
  to_node TEXT NOT NULL REFERENCES canvas_nodes(id) ON DELETE CASCADE,
  origin TEXT NOT NULL,          -- CanvasEdgeOrigin: auto (from data) | user (drawn by hand)
  created_at TEXT NOT NULL,
  UNIQUE (work_item_id, from_node, to_node)
);
