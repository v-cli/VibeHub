-- VibeHub local index schema v1.
-- All timestamps are UTC RFC3339 text (for example 2026-08-15T12:34:56Z).
-- Secrets, credential values, private keys, and raw stdout/stderr are deliberately absent.

CREATE TABLE app_settings (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL CHECK (json_valid(value_json)),
    updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE workspace_roots (
    id TEXT PRIMARY KEY NOT NULL,
    path TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE projects (
    id TEXT PRIMARY KEY NOT NULL,
    workspace_root_id TEXT NOT NULL,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('plain', 'git', 'vv', 'git_and_vv')),
    labels_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(labels_json)),
    favorite INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    last_modified_at TEXT,
    last_indexed_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (workspace_root_id) REFERENCES workspace_roots(id) ON DELETE CASCADE
) STRICT;

CREATE TABLE sync_profiles (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    include_rules_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(include_rules_json)),
    exclude_rules_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(exclude_rules_json)),
    sensitive_rules_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(sensitive_rules_json)),
    delete_policy TEXT NOT NULL,
    symlink_policy TEXT NOT NULL,
    line_ending_policy TEXT NOT NULL,
    permission_policy TEXT NOT NULL,
    pre_hooks_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(pre_hooks_json)),
    post_hooks_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(post_hooks_json)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE project_pairs (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    private_project_id TEXT NOT NULL,
    git_project_id TEXT NOT NULL,
    sync_direction TEXT NOT NULL CHECK (sync_direction IN ('private_to_git', 'bidirectional')),
    sync_profile_id TEXT NOT NULL,
    default_git_identity_id TEXT,
    auto_snapshot_before_sync INTEGER NOT NULL DEFAULT 1 CHECK (auto_snapshot_before_sync IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (private_project_id, git_project_id),
    FOREIGN KEY (private_project_id) REFERENCES projects(id) ON DELETE CASCADE,
    FOREIGN KEY (git_project_id) REFERENCES projects(id) ON DELETE CASCADE,
    FOREIGN KEY (sync_profile_id) REFERENCES sync_profiles(id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE tool_installations (
    id TEXT PRIMARY KEY NOT NULL,
    tool_name TEXT NOT NULL,
    executable_path TEXT NOT NULL,
    version TEXT,
    protocol_version TEXT,
    capabilities_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(capabilities_json)),
    health_status TEXT NOT NULL CHECK (health_status IN ('unknown', 'healthy', 'missing', 'untrusted', 'legacy', 'incompatible', 'error')),
    last_checked_at TEXT NOT NULL,
    UNIQUE (tool_name, executable_path)
) STRICT;

CREATE TABLE tasks (
    id TEXT PRIMARY KEY NOT NULL,
    request_id TEXT NOT NULL UNIQUE,
    task_type TEXT NOT NULL,
    project_id TEXT,
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'waiting_confirmation', 'succeeded', 'failed', 'cancelled')),
    risk_level TEXT NOT NULL,
    progress REAL NOT NULL DEFAULT 0 CHECK (progress >= 0 AND progress <= 1),
    command_preview TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    error_code TEXT,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE SET NULL
) STRICT;

CREATE TABLE audit_entries (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT,
    event_type TEXT NOT NULL,
    summary TEXT NOT NULL,
    details_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(details_json)),
    created_at TEXT NOT NULL,
    FOREIGN KEY (task_id) REFERENCES tasks(id) ON DELETE SET NULL
) STRICT;

CREATE INDEX idx_projects_workspace_root ON projects(workspace_root_id);
CREATE INDEX idx_tasks_status_created ON tasks(status, created_at);
CREATE INDEX idx_audit_entries_task_created ON audit_entries(task_id, created_at);
