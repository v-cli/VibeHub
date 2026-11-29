-- Project pairing and sync profile revision support.
-- Existing v1 tables already contain the main payload. This additive migration
-- gives every profile a monotonic revision so stale diff/confirmation plans can
-- be rejected after policy changes.
ALTER TABLE sync_profiles ADD COLUMN version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1);

-- TODO 02 owns the complete WorkspaceRoot shape. The current integration
-- baseline does not yet persist root type, but pairing cannot safely infer it
-- from `_GitOps_*` names, so add the minimum authoritative discriminator.
ALTER TABLE workspace_roots ADD COLUMN root_type TEXT NOT NULL DEFAULT 'private'
    CHECK (root_type IN ('private', 'git', 'snapshot', 'archive'));

CREATE INDEX idx_project_pairs_private ON project_pairs(private_project_id);
CREATE INDEX idx_project_pairs_git ON project_pairs(git_project_id);
CREATE INDEX idx_project_pairs_profile ON project_pairs(sync_profile_id);
CREATE INDEX idx_project_pairs_identity ON project_pairs(default_git_identity_id);
