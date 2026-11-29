-- Git identity metadata and remote bindings. Credential values are stored only
-- by the OS keyring; SQLite receives opaque references.

CREATE TABLE git_identities (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    provider TEXT NOT NULL,
    host TEXT NOT NULL,
    username TEXT,
    email TEXT,
    auth_method TEXT NOT NULL CHECK (auth_method IN ('ssh', 'https_helper', 'token_reference')),
    credential_reference TEXT,
    ssh_host_alias TEXT,
    commit_author_name TEXT,
    commit_author_email TEXT,
    signing_method TEXT NOT NULL DEFAULT 'none' CHECK (signing_method IN ('none', 'ssh', 'gpg')),
    signing_key_reference TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (credential_reference IS NULL OR credential_reference NOT LIKE '%://%'),
    CHECK (auth_method = 'token_reference' OR credential_reference IS NULL),
    CHECK (signing_method != 'none' OR signing_key_reference IS NULL)
) STRICT;

CREATE TABLE remote_bindings (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL,
    name TEXT NOT NULL,
    provider TEXT NOT NULL,
    url TEXT NOT NULL,
    branch TEXT,
    git_identity_id TEXT,
    is_default INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
    last_fetch_at TEXT,
    last_push_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (project_id, name),
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
    FOREIGN KEY (git_identity_id) REFERENCES git_identities(id) ON DELETE RESTRICT
) STRICT;

CREATE INDEX idx_remote_bindings_project ON remote_bindings(project_id);
CREATE INDEX idx_remote_bindings_identity ON remote_bindings(git_identity_id);
CREATE UNIQUE INDEX idx_remote_bindings_default
    ON remote_bindings(project_id) WHERE is_default = 1;
