-- User-managed project presentation and scan identity.
-- Hidden rows remain indexed so Refresh cannot re-add them to the visible list.
ALTER TABLE projects ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0
    CHECK (hidden IN (0, 1));
ALTER TABLE projects ADD COLUMN manually_configured INTEGER NOT NULL DEFAULT 0
    CHECK (manually_configured IN (0, 1));
ALTER TABLE projects ADD COLUMN scan_path_key TEXT NOT NULL DEFAULT '';

UPDATE projects SET scan_path_key = path_key WHERE scan_path_key = '';

CREATE INDEX idx_projects_visible ON projects(hidden, missing);
CREATE INDEX idx_projects_root_scan_path
    ON projects(workspace_root_id, scan_path_key);
