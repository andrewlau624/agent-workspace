-- A connected source's own state as its service last reported it ("In Progress" for a Linear issue).
-- GitHub issues and pull requests keep theirs on their tracked work_items row instead.
ALTER TABLE project_resources ADD COLUMN state TEXT;
