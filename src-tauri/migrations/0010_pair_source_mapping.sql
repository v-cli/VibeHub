-- A Pair may publish either the whole Private Project or one safe relative subtree.
-- This keeps physical workspace layout independent from logical repository names and
-- supports one source project split across multiple Git repositories without nesting
-- those repositories under the private source.
ALTER TABLE project_pairs ADD COLUMN source_subpath TEXT;

-- Empty strings are normalized to NULL by the application. SQLite cannot safely
-- validate every cross-platform path form, so the service/repository layer rejects
-- absolute paths, parent traversal, dot components, and platform prefixes.
CREATE INDEX idx_project_pairs_private_subpath
    ON project_pairs(private_project_id, source_subpath);
