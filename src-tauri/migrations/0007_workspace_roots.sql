-- Durable cross-platform workspace root configuration.
-- `path` is the resolved display path; `path_key` is used only for equality.
ALTER TABLE workspace_roots ADD COLUMN path_key TEXT NOT NULL DEFAULT '';
ALTER TABLE workspace_roots ADD COLUMN platform TEXT NOT NULL DEFAULT 'other'
    CHECK (platform IN ('windows', 'macos', 'linux', 'other'));
ALTER TABLE workspace_roots ADD COLUMN scan_depth INTEGER NOT NULL DEFAULT 3
    CHECK (scan_depth BETWEEN 1 AND 12);
ALTER TABLE workspace_roots ADD COLUMN follow_symlinks INTEGER NOT NULL DEFAULT 0
    CHECK (follow_symlinks IN (0, 1));
ALTER TABLE workspace_roots ADD COLUMN exclude_patterns_json TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(exclude_patterns_json));
ALTER TABLE workspace_roots ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1
    CHECK (enabled IN (0, 1));
ALTER TABLE workspace_roots ADD COLUMN last_scanned_at INTEGER;

UPDATE workspace_roots SET path_key = path WHERE path_key = '';

CREATE UNIQUE INDEX idx_workspace_roots_path_key
    ON workspace_roots(path_key) WHERE path_key <> '';
CREATE INDEX idx_workspace_roots_enabled_type ON workspace_roots(enabled, root_type);
