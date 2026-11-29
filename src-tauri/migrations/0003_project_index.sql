-- Durable project index fields. Paths remain display values; path_key is the
-- platform-normalized comparison key scoped to one workspace root.
ALTER TABLE projects ADD COLUMN path_key TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN missing INTEGER NOT NULL DEFAULT 0 CHECK (missing IN (0, 1));
ALTER TABLE projects ADD COLUMN size_bytes INTEGER;
ALTER TABLE projects ADD COLUMN git_status_json TEXT CHECK (git_status_json IS NULL OR json_valid(git_status_json));
ALTER TABLE projects ADD COLUMN vv_status_json TEXT CHECK (vv_status_json IS NULL OR json_valid(vv_status_json));
ALTER TABLE projects ADD COLUMN remote_status_json TEXT CHECK (remote_status_json IS NULL OR json_valid(remote_status_json));

UPDATE projects SET path_key = path WHERE path_key = '';

CREATE UNIQUE INDEX idx_projects_root_path_key
    ON projects(workspace_root_id, path_key);
CREATE INDEX idx_projects_root_missing ON projects(workspace_root_id, missing);
CREATE INDEX idx_projects_modified ON projects(last_modified_at DESC);
CREATE INDEX idx_projects_indexed ON projects(last_indexed_at DESC);
