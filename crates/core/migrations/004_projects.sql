-- A work item is a project: an editable title, a description, a pin, resources, notes.
ALTER TABLE work_items ADD COLUMN description TEXT NOT NULL DEFAULT '';
ALTER TABLE work_items ADD COLUMN pinned_at TEXT;
ALTER TABLE work_items ADD COLUMN title_edited_at TEXT;   -- set by a user rename; GitHub sync then leaves the title alone

CREATE TABLE project_resources (  -- what a project points at
  id TEXT PRIMARY KEY,
  work_item_id TEXT NOT NULL REFERENCES work_items(id),
  kind TEXT NOT NULL,             -- ResourceKind: folder | file | url | github | repo
  value TEXT NOT NULL,            -- absolute path, URL, or issue/PR URL
  label TEXT,
  is_primary INTEGER NOT NULL DEFAULT 0,  -- folder / repo: the default cwd of new sessions
  ref_id TEXT,                    -- github: the tracked work_items row of the linked issue or PR
  created_at TEXT NOT NULL,
  UNIQUE (work_item_id, kind, value)
);
CREATE INDEX project_resources_ref ON project_resources(ref_id);

-- Notes and documents: artifacts the user writes as well as the ones agents publish.
ALTER TABLE artifacts ADD COLUMN origin TEXT NOT NULL DEFAULT 'agent';   -- ArtifactOrigin
ALTER TABLE artifacts ADD COLUMN updated_at TEXT;
UPDATE artifacts SET updated_at = created_at;

-- Names read from the harness's own records, kept so search and lists need no transcript read.
ALTER TABLE sessions ADD COLUMN first_prompt TEXT;
ALTER TABLE sessions ADD COLUMN harness_title TEXT;
