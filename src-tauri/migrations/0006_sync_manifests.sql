-- Persisted sync baseline manifests. File bodies are deliberately never stored.
CREATE TABLE pair_sync_manifests (
    pair_id TEXT PRIMARY KEY NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    source_version_hash TEXT NOT NULL,
    target_version_hash TEXT NOT NULL,
    profile_version_hash TEXT NOT NULL,
    identity_version_hash TEXT NOT NULL,
    last_synced_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (pair_id) REFERENCES project_pairs(id) ON DELETE CASCADE
) STRICT;

CREATE TABLE pair_sync_manifest_entries (
    pair_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    size_bytes INTEGER CHECK (size_bytes IS NULL OR size_bytes >= 0),
    mtime_ms INTEGER CHECK (mtime_ms IS NULL OR mtime_ms >= 0),
    content_hash TEXT,
    source_hash TEXT,
    target_hash TEXT,
    last_synced_at TEXT NOT NULL,
    PRIMARY KEY (pair_id, relative_path),
    FOREIGN KEY (pair_id) REFERENCES pair_sync_manifests(pair_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX idx_pair_sync_manifest_entries_pair_path
    ON pair_sync_manifest_entries(pair_id, relative_path);
