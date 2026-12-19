use super::error::{RepositoryError, RepositoryResult};
use super::migrations::{migrate, migrate_with_backup, migration_plan, MigrationPlan};
use super::models::{
    AppSetting, AuditEntry, AuditPage, AuditQuery, GitAuthMethod, GitIdentity, Project,
    ProjectIndexEntry, ProjectIndexStats, ProjectMetadataUpdate, ProjectPage, ProjectPair,
    ProjectQuery, ProjectSort, RemoteBinding, RemoveProjectPairPreview, SigningMethod,
    StoredManifestEntry, StoredSyncManifest, SyncDirection, SyncProfile, Task, TaskStatus,
    TaskTransition, ToolHealthStatus, ToolInstallation, WorkspaceRoot,
};
use super::redaction::{redact_for_storage, redact_json_for_storage};
use super::traits::{
    GitIdentityRepository, PairingRepository, ProjectRepository, RemoteBindingRepository,
    SettingsRepository, SyncManifestRepository, TaskRepository, ToolInstallationRepository,
    WorkspaceRootRepository,
};
use rusqlite::types::{Type, Value as SqlValue};
use rusqlite::{
    backup::NO_PROGRESS, params, params_from_iter, Connection, OptionalExtension, Row,
    TransactionBehavior, MAIN_DB,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard};
use uuid::Uuid;

/// Thread-safe SQLite implementation shared by the first repository traits.
/// The database path is always supplied by the application directory resolver.
pub struct SqliteRepository {
    connection: Mutex<Connection>,
}

impl SqliteRepository {
    pub fn open(path: impl AsRef<Path>) -> RepositoryResult<Self> {
        let path = path.as_ref();
        let default_backup_directory = path
            .parent()
            .map(|parent| parent.join("backups/migrations"));
        Self::open_internal(path, default_backup_directory.as_deref())
            .map(|(repository, _)| repository)
    }

    /// Opens and migrates a database, creating an integrity-checked snapshot
    /// first when an existing schema needs upgrading.
    pub fn open_with_migration_backup(
        path: impl AsRef<Path>,
        backup_directory: impl AsRef<Path>,
    ) -> RepositoryResult<(Self, Option<PathBuf>)> {
        Self::open_internal(path.as_ref(), Some(backup_directory.as_ref()))
    }

    fn open_internal(
        path: &Path,
        backup_directory: Option<&Path>,
    ) -> RepositoryResult<(Self, Option<PathBuf>)> {
        let existed = path.exists();
        let mut connection = Connection::open(path).map_err(RepositoryError::database)?;
        if existed {
            verify_integrity(&connection)?;
        }
        let backup_path = migrate_with_backup(&mut connection, |plan| {
            if !plan.requires_backup() {
                return Ok(None);
            }
            let directory = backup_directory.ok_or_else(|| {
                RepositoryError::conflict(
                    "A backup directory is required before database migration.",
                )
            })?;
            std::fs::create_dir_all(directory).map_err(RepositoryError::database)?;
            let destination = directory.join(format!(
                "vibegui-schema-{}-pre-upgrade-{}.sqlite3",
                plan.current_version,
                Uuid::new_v4()
            ));
            let reader =
                Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(RepositoryError::database)?;
            publish_backup(&reader, &destination, Some(plan.current_version))?;
            Ok(Some(destination))
        })?;
        verify_integrity(&connection)?;
        Ok((
            Self {
                connection: Mutex::new(connection),
            },
            backup_path,
        ))
    }

    pub fn in_memory() -> RepositoryResult<Self> {
        let mut connection = Connection::open_in_memory().map_err(RepositoryError::database)?;
        migrate(&mut connection)?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn with_connection<T>(
        &self,
        operation: impl FnOnce(&Connection) -> RepositoryResult<T>,
    ) -> RepositoryResult<T> {
        let connection = self.lock()?;
        operation(&connection)
    }

    /// Runs SQLite's full integrity check and rejects a damaged local index.
    pub fn verify_integrity(&self) -> RepositoryResult<()> {
        let connection = self.lock()?;
        verify_integrity(&connection)
    }

    /// Returns the pending migration set without changing the database.
    pub fn migration_plan(&self) -> RepositoryResult<MigrationPlan> {
        let connection = self.lock()?;
        migration_plan(&connection)
    }

    /// Creates a consistent online backup without copying a live WAL file set.
    pub fn backup_to(&self, destination: impl AsRef<Path>) -> RepositoryResult<PathBuf> {
        let destination = destination.as_ref();
        if destination.exists() {
            return Err(RepositoryError::conflict(
                "The database backup destination already exists.",
            ));
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(RepositoryError::database)?;
        }
        let connection = self.lock()?;
        publish_backup(&connection, destination, None)?;
        Ok(destination.to_path_buf())
    }

    fn lock(&self) -> RepositoryResult<MutexGuard<'_, Connection>> {
        self.connection
            .lock()
            .map_err(|_| RepositoryError::database("SQLite connection lock was poisoned"))
    }
}

fn publish_backup(
    connection: &Connection,
    destination: &Path,
    expected_schema: Option<i64>,
) -> RepositoryResult<()> {
    let directory = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging = tempfile::tempdir_in(directory).map_err(RepositoryError::database)?;
    let staged =
        tempfile::NamedTempFile::new_in(staging.path()).map_err(RepositoryError::database)?;
    // The staged file is private on Unix, and unlike the final filename it
    // cannot be mistaken for a completed backup if copying or validation fails.
    connection
        .backup(MAIN_DB, staged.path(), NO_PROGRESS)
        .map_err(RepositoryError::database)?;
    {
        // SQLite backup can inherit WAL mode from the source. Finalize and
        // validate the private copy in DELETE mode so it stands alone.
        let backup = Connection::open(staged.path()).map_err(RepositoryError::database)?;
        let mode: String = backup
            .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
            .map_err(RepositoryError::database)?;
        if !mode.eq_ignore_ascii_case("delete") {
            return Err(RepositoryError::database(
                "Could not finalize a standalone database backup",
            ));
        }
        verify_integrity(&backup)?;
        if let Some(expected) = expected_schema {
            if migration_plan(&backup)?.current_version != expected {
                return Err(RepositoryError::conflict(
                    "Schema changed during backup; close other VibeHub instances before upgrading.",
                ));
            }
        }
    }
    staged
        .as_file()
        .sync_all()
        .map_err(RepositoryError::database)?;
    staged.persist_noclobber(destination).map_err(|err| {
        if err.error.kind() == std::io::ErrorKind::AlreadyExists {
            RepositoryError::conflict("The database backup destination already exists.")
        } else {
            RepositoryError::database(err.error)
        }
    })?;
    Ok(())
}

fn verify_integrity(connection: &Connection) -> RepositoryResult<()> {
    let result = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
        .map_err(RepositoryError::database)?;
    if result.eq_ignore_ascii_case("ok") {
        Ok(())
    } else {
        Err(RepositoryError::database(format!(
            "SQLite integrity check failed: {result}"
        )))
    }
}

impl SettingsRepository for SqliteRepository {
    fn upsert_setting(&self, setting: &AppSetting) -> RepositoryResult<()> {
        validate_non_empty(&setting.key, "Setting key must not be empty.")?;
        validate_utc_timestamp(&setting.updated_at)?;
        let redacted = redact_json_for_storage(&setting.value);
        if redacted != setting.value {
            return Err(RepositoryError::invalid(
                "Sensitive values cannot be stored in application settings.",
            ));
        }
        let value_json =
            serde_json::to_string(&setting.value).map_err(RepositoryError::database)?;
        self.lock()?
            .execute(
                "INSERT INTO app_settings(key, value_json, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                    value_json = excluded.value_json,
                    updated_at = excluded.updated_at",
                params![setting.key, value_json, setting.updated_at],
            )
            .map_err(RepositoryError::database)?;
        Ok(())
    }

    fn get_setting(&self, key: &str) -> RepositoryResult<Option<AppSetting>> {
        self.lock()?
            .query_row(
                "SELECT key, value_json, updated_at FROM app_settings WHERE key = ?1",
                params![key],
                setting_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn list_settings(&self) -> RepositoryResult<Vec<AppSetting>> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT key, value_json, updated_at FROM app_settings ORDER BY key")
            .map_err(RepositoryError::database)?;
        let settings = statement
            .query_map([], setting_from_row)
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(settings)
    }

    fn delete_setting(&self, key: &str) -> RepositoryResult<bool> {
        self.lock()?
            .execute("DELETE FROM app_settings WHERE key = ?1", params![key])
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }
}

impl ToolInstallationRepository for SqliteRepository {
    fn upsert_tool(&self, tool: &ToolInstallation) -> RepositoryResult<()> {
        validate_non_empty(&tool.id, "Tool installation ID must not be empty.")?;
        validate_utc_timestamp(&tool.last_checked_at)?;
        let capabilities =
            serde_json::to_string(&tool.capabilities).map_err(RepositoryError::database)?;
        self.lock()?
            .execute(
                "INSERT INTO tool_installations(
                    id, tool_name, executable_path, version, protocol_version,
                    capabilities_json, health_status, last_checked_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                    tool_name = excluded.tool_name,
                    executable_path = excluded.executable_path,
                    version = excluded.version,
                    protocol_version = excluded.protocol_version,
                    capabilities_json = excluded.capabilities_json,
                    health_status = excluded.health_status,
                    last_checked_at = excluded.last_checked_at",
                params![
                    tool.id,
                    tool.tool_name,
                    tool.executable_path,
                    tool.version,
                    tool.protocol_version,
                    capabilities,
                    tool.health_status.to_string(),
                    tool.last_checked_at,
                ],
            )
            .map_err(RepositoryError::database)?;
        Ok(())
    }

    fn get_tool(&self, id: &str) -> RepositoryResult<Option<ToolInstallation>> {
        self.lock()?
            .query_row(
                "SELECT id, tool_name, executable_path, version, protocol_version,
                        capabilities_json, health_status, last_checked_at
                 FROM tool_installations WHERE id = ?1",
                params![id],
                tool_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn list_tools(&self) -> RepositoryResult<Vec<ToolInstallation>> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id, tool_name, executable_path, version, protocol_version,
                        capabilities_json, health_status, last_checked_at
                 FROM tool_installations ORDER BY tool_name, executable_path",
            )
            .map_err(RepositoryError::database)?;
        let tools = statement
            .query_map([], tool_from_row)
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(tools)
    }

    fn delete_tool(&self, id: &str) -> RepositoryResult<bool> {
        self.lock()?
            .execute("DELETE FROM tool_installations WHERE id = ?1", params![id])
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }
}

impl WorkspaceRootRepository for SqliteRepository {
    fn create_workspace_root(&self, root: &WorkspaceRoot) -> RepositoryResult<()> {
        validate_workspace_root(root)?;
        let excludes =
            serde_json::to_string(&root.exclude_patterns).map_err(RepositoryError::database)?;
        self.lock()?
            .execute(
                "INSERT INTO workspace_roots(
                    id, path, path_key, display_name, root_type, platform, scan_depth,
                    follow_symlinks, exclude_patterns_json, enabled, last_scanned_at,
                    created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    root.id,
                    root.path,
                    root.path_key,
                    root.display_name,
                    root.root_type,
                    root.platform,
                    root.scan_depth,
                    root.follow_symlinks,
                    excludes,
                    root.enabled,
                    root.last_scanned_at.map(|value| value as i64),
                    root.created_at,
                    root.updated_at,
                ],
            )
            .map_err(RepositoryError::database)?;
        Ok(())
    }

    fn get_workspace_root(&self, id: &str) -> RepositoryResult<Option<WorkspaceRoot>> {
        self.lock()?
            .query_row(
                &format!("{} WHERE id = ?1", workspace_root_select()),
                params![id],
                workspace_root_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn list_workspace_roots(&self) -> RepositoryResult<Vec<WorkspaceRoot>> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(&format!(
                "{} ORDER BY enabled DESC, display_name COLLATE NOCASE, id",
                workspace_root_select()
            ))
            .map_err(RepositoryError::database)?;
        let roots = statement
            .query_map([], workspace_root_from_row)
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(roots)
    }

    fn update_workspace_root(&self, root: &WorkspaceRoot) -> RepositoryResult<()> {
        validate_workspace_root(root)?;
        let excludes =
            serde_json::to_string(&root.exclude_patterns).map_err(RepositoryError::database)?;
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let previous_path = transaction
            .query_row(
                "SELECT path FROM workspace_roots WHERE id = ?1",
                params![root.id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(RepositoryError::database)?
            .ok_or_else(|| RepositoryError::not_found("Workspace root was not found."))?;

        transaction
            .execute(
                "UPDATE workspace_roots SET path = ?2, path_key = ?3, display_name = ?4,
                    root_type = ?5, platform = ?6, scan_depth = ?7, follow_symlinks = ?8,
                    exclude_patterns_json = ?9, enabled = ?10, last_scanned_at = ?11,
                    updated_at = ?12 WHERE id = ?1",
                params![
                    root.id,
                    root.path,
                    root.path_key,
                    root.display_name,
                    root.root_type,
                    root.platform,
                    root.scan_depth,
                    root.follow_symlinks,
                    excludes,
                    root.enabled,
                    root.last_scanned_at.map(|value| value as i64),
                    root.updated_at,
                ],
            )
            .map_err(RepositoryError::database)?;

        if previous_path != root.path {
            rebase_workspace_project_paths(
                &transaction,
                &root.id,
                Path::new(&previous_path),
                Path::new(&root.path),
                &root.updated_at,
            )?;
        }
        transaction.commit().map_err(RepositoryError::database)
    }

    fn count_projects_for_workspace_root(&self, id: &str) -> RepositoryResult<u64> {
        self.lock()?
            .query_row(
                "SELECT COUNT(*) FROM projects WHERE workspace_root_id = ?1",
                params![id],
                |row| row.get::<_, i64>(0),
            )
            .map(|value| value as u64)
            .map_err(RepositoryError::database)
    }

    fn delete_workspace_root(&self, id: &str) -> RepositoryResult<bool> {
        self.lock()?
            .execute("DELETE FROM workspace_roots WHERE id = ?1", params![id])
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }

    fn set_workspace_last_scanned_at(
        &self,
        id: &str,
        last_scanned_at: u64,
        updated_at: &str,
    ) -> RepositoryResult<bool> {
        validate_utc_timestamp(updated_at)?;
        self.lock()?
            .execute(
                "UPDATE workspace_roots SET last_scanned_at = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, last_scanned_at as i64, updated_at],
            )
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegistrationConflict {
    Duplicate,
    WorkspaceChanged,
}

impl SqliteRepository {
    /// Compare the whole reviewed row within the same write transaction, then
    /// update only index metadata. A concurrent scanner or editor cannot be overwritten.
    pub(crate) fn update_atlas_project_metadata(
        &self,
        expected: &Project,
        update: &ProjectMetadataUpdate,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>> {
        validate_utc_timestamp(updated_at)?;
        let mut conn = self.lock()?;
        let transaction = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        let current = transaction
            .query_row(
                &format!("{} WHERE id = ?1", project_select()),
                [&expected.id],
                project_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)?;
        if expected.hidden || current.as_ref() != Some(expected) {
            return Ok(None);
        }
        let mut after = expected.clone();
        if let Some(name) = &update.name {
            validate_non_empty(name, "Project name must not be empty.")?;
            if name != &after.name {
                // Preserve the new name under the existing scanner's manual-override rule.
                // Neither the registered path nor the original scan key is changed.
                after.manually_configured = true;
                after.name = name.clone();
            }
        }
        if let Some(labels) = &update.labels {
            after.labels = labels.clone();
        }
        if let Some(favorite) = update.favorite {
            after.favorite = favorite;
        }
        after.updated_at = updated_at.into();
        let labels = serde_json::to_string(&after.labels).map_err(RepositoryError::database)?;
        transaction.execute(
            "UPDATE projects SET name = ?2, labels_json = ?3, favorite = ?4, manually_configured = ?5, updated_at = ?6 WHERE id = ?1",
            params![after.id, after.name, labels, after.favorite, after.manually_configured, after.updated_at],
        ).map_err(RepositoryError::database)?;
        transaction.commit().map_err(RepositoryError::database)?;
        Ok(Some(after))
    }

    pub(crate) fn update_atlas_project_visibility(
        &self,
        expected: &Project,
        hidden: bool,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>> {
        validate_utc_timestamp(updated_at)?;
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        let current = tx
            .query_row(
                &format!("{} WHERE id = ?1", project_select()),
                [&expected.id],
                project_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)?;
        if current.as_ref() != Some(expected) || expected.hidden == hidden {
            return Ok(None);
        }
        tx.execute(
            "UPDATE projects SET hidden = ?2, updated_at = ?3 WHERE id = ?1",
            params![expected.id, hidden, updated_at],
        )
        .map_err(RepositoryError::database)?;
        tx.commit().map_err(RepositoryError::database)?;
        let mut after = expected.clone();
        after.hidden = hidden;
        after.updated_at = updated_at.into();
        Ok(Some(after))
    }

    pub(crate) fn atlas_path_registered(&self, path_key: &str) -> RepositoryResult<bool> {
        registered_path(&*self.lock()?, path_key)
    }

    pub(crate) fn atlas_relocation_duplicate(
        &self,
        workspace_id: &str,
        path_key: &str,
    ) -> RepositoryResult<bool> {
        relocation_duplicate(&*self.lock()?, workspace_id, path_key)
    }

    pub(crate) fn relocate_atlas_project(
        &self,
        expected: &Project,
        previous: &WorkspaceRoot,
        destination: &WorkspaceRoot,
        path: &str,
        path_key: &str,
        updated_at: &str,
    ) -> RepositoryResult<Result<Project, RegistrationConflict>> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        let current = tx
            .query_row(
                &format!("{} WHERE id = ?1", project_select()),
                [&expected.id],
                project_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)?;
        let read_root = |id: &str| {
            tx.query_row(
                &format!("{} WHERE id = ?1", workspace_root_select()),
                [id],
                workspace_root_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
        };
        if expected.hidden
            || current.as_ref() != Some(expected)
            || read_root(&previous.id)?.as_ref() != Some(previous)
            || read_root(&destination.id)?.as_ref() != Some(destination)
        {
            return Ok(Err(RegistrationConflict::WorkspaceChanged));
        }
        if relocation_duplicate(&tx, &destination.id, path_key)? {
            return Ok(Err(RegistrationConflict::Duplicate));
        }
        let mut moved = expected.clone();
        moved.workspace_root_id.clone_from(&destination.id);
        moved.path = path.into();
        moved.path_key = path_key.into();
        // Rebind scan identity and invalidate observations of the previous path.
        moved.scan_path_key = path_key.into();
        moved.manually_configured = true;
        moved.missing = false;
        moved.last_modified_at = None;
        moved.last_indexed_at = None;
        moved.size_bytes = None;
        moved.git_status = None;
        moved.vv_status = None;
        moved.remote_status = None;
        moved.updated_at = updated_at.into();
        validate_project(&moved)?;
        tx.execute(
            "UPDATE projects SET workspace_root_id = ?2, path = ?3, path_key = ?4,
             scan_path_key = ?4, manually_configured = 1, missing = 0, updated_at = ?5,
             last_modified_at = NULL, last_indexed_at = NULL, size_bytes = NULL,
             git_status_json = NULL, vv_status_json = NULL, remote_status_json = NULL WHERE id = ?1",
            params![moved.id, moved.workspace_root_id, moved.path, moved.path_key, moved.updated_at],
        ).map_err(RepositoryError::database)?;
        tx.commit().map_err(RepositoryError::database)?;
        Ok(Ok(moved))
    }

    pub(crate) fn register_atlas_project(
        &self,
        project: &Project,
        workspace: &WorkspaceRoot,
    ) -> RepositoryResult<Option<RegistrationConflict>> {
        let mut conn = self.lock()?;
        let transaction = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        let current = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM workspace_roots WHERE id = ?1 AND path = ?2 AND path_key = ?3 AND enabled = 1 AND updated_at = ?4)",
            params![workspace.id, workspace.path, workspace.path_key, workspace.updated_at],
            |row| row.get::<_, bool>(0),
        ).map_err(RepositoryError::database)?;
        if !current || project.workspace_root_id != workspace.id {
            return Ok(Some(RegistrationConflict::WorkspaceChanged));
        }
        if registered_path(&transaction, &project.path_key)? {
            return Ok(Some(RegistrationConflict::Duplicate));
        }
        insert_project(&transaction, project)?;
        transaction.commit().map_err(RepositoryError::database)?;
        Ok(None)
    }
}

fn relocation_duplicate(
    conn: &Connection,
    workspace_id: &str,
    path_key: &str,
) -> RepositoryResult<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE path_key = ?2 OR (workspace_root_id = ?1 AND scan_path_key = ?2))",
        params![workspace_id, path_key],
        |row| row.get(0),
    ).map_err(RepositoryError::database)
}

fn registered_path(conn: &Connection, path_key: &str) -> RepositoryResult<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE path_key = ?1)",
        [path_key],
        |row| row.get(0),
    )
    .map_err(RepositoryError::database)
}

fn insert_project(conn: &Connection, project: &Project) -> RepositoryResult<()> {
    validate_project(project)?;
    let labels = serde_json::to_string(&project.labels).map_err(RepositoryError::database)?;
    let git_status = optional_json(&project.git_status)?;
    let vv_status = optional_json(&project.vv_status)?;
    let remote_status = optional_json(&project.remote_status)?;
    conn.execute(
                "INSERT INTO projects(
                    id, workspace_root_id, name, path, path_key, kind, labels_json,
                    favorite, missing, hidden, manually_configured, scan_path_key,
                    last_modified_at, last_indexed_at, size_bytes, git_status_json,
                    vv_status_json, remote_status_json, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                params![
                    project.id, project.workspace_root_id, project.name, project.path,
                    project.path_key, project.kind, labels, project.favorite, project.missing,
                    project.hidden, project.manually_configured, project.scan_path_key,
                    project.last_modified_at, project.last_indexed_at,
                    project.size_bytes.map(|value| value as i64), git_status, vv_status,
                    remote_status, project.created_at, project.updated_at,
                ],
            )
            .map_err(RepositoryError::database)?;
    Ok(())
}

impl ProjectRepository for SqliteRepository {
    fn create_project(&self, project: &Project) -> RepositoryResult<()> {
        insert_project(&*self.lock()?, project)
    }

    fn get_project(&self, id: &str) -> RepositoryResult<Option<Project>> {
        self.lock()?
            .query_row(
                &format!("{} WHERE id = ?1", project_select()),
                params![id],
                project_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn list_projects(&self, query: &ProjectQuery) -> RepositoryResult<ProjectPage> {
        if query.limit == 0 || query.limit > 1000 {
            return Err(RepositoryError::invalid(
                "Project page limit must be between 1 and 1000.",
            ));
        }
        let mut clauses = Vec::new();
        let mut values = Vec::<SqlValue>::new();
        if let Some(hidden) = query.hidden {
            clauses.push("hidden = ?".to_owned());
            values.push(i64::from(hidden).into());
        }
        if let Some(search) = query
            .search
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            clauses.push("(name LIKE ? ESCAPE '\\' OR path LIKE ? ESCAPE '\\')".to_owned());
            let pattern = format!("%{}%", escape_like(search.trim()));
            values.push(pattern.clone().into());
            values.push(pattern.into());
        }
        if let Some(root) = &query.workspace_root_id {
            clauses.push("workspace_root_id = ?".to_owned());
            values.push(root.clone().into());
        }
        if let Some(kind) = &query.kind {
            validate_kind(kind)?;
            clauses.push("kind = ?".to_owned());
            values.push(kind.clone().into());
        }
        if let Some(label) = &query.label {
            clauses.push(
                "EXISTS (SELECT 1 FROM json_each(projects.labels_json) WHERE value = ?)".to_owned(),
            );
            values.push(label.clone().into());
        }
        if let Some(favorite) = query.favorite {
            clauses.push("favorite = ?".to_owned());
            values.push(i64::from(favorite).into());
        }
        if let Some(missing) = query.missing {
            clauses.push("missing = ?".to_owned());
            values.push(i64::from(missing).into());
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let connection = self.lock()?;
        let total = connection
            .query_row(
                &format!("SELECT COUNT(*) FROM projects{where_sql}"),
                params_from_iter(values.iter()),
                |row| row.get::<_, i64>(0),
            )
            .map_err(RepositoryError::database)? as u64;
        let order = match query.sort {
            ProjectSort::Name => "name COLLATE NOCASE",
            ProjectSort::Path => "path COLLATE NOCASE",
            ProjectSort::LastModified => "last_modified_at",
            ProjectSort::LastIndexed => "last_indexed_at",
        };
        let direction = if query.descending { "DESC" } else { "ASC" };
        let availability_order = if query.missing.is_none() {
            // A complete scan intentionally retains disappeared projects as
            // `missing` to preserve pair/history foreign keys. Keep those
            // historical rows searchable, but never let them displace the
            // current scan results from the first page of the unfiltered list.
            "missing ASC, "
        } else {
            ""
        };
        let mut page_values = values;
        page_values.push((query.limit as i64).into());
        page_values.push((query.offset as i64).into());
        let sql = format!(
            "{}{where_sql} ORDER BY {availability_order}{order} {direction}, id ASC LIMIT ? OFFSET ?",
            project_select()
        );
        let mut statement = connection
            .prepare(&sql)
            .map_err(RepositoryError::database)?;
        let items = statement
            .query_map(params_from_iter(page_values.iter()), project_from_row)
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(ProjectPage {
            items,
            total,
            offset: query.offset,
            limit: query.limit,
        })
    }

    fn update_project_metadata(
        &self,
        id: &str,
        update: &ProjectMetadataUpdate,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>> {
        validate_utc_timestamp(updated_at)?;
        if let Some(name) = &update.name {
            validate_non_empty(name, "Project name must not be empty.")?;
        }
        let current = match self.get_project(id)? {
            Some(project) => project,
            None => return Ok(None),
        };
        let name = update.name.as_ref().unwrap_or(&current.name);
        let labels = update.labels.as_ref().unwrap_or(&current.labels);
        let favorite = update.favorite.unwrap_or(current.favorite);
        let labels_json = serde_json::to_string(labels).map_err(RepositoryError::database)?;
        self.lock()?
            .execute(
                "UPDATE projects SET name = ?2, labels_json = ?3, favorite = ?4, updated_at = ?5 WHERE id = ?1",
                params![id, name, labels_json, favorite, updated_at],
            )
            .map_err(RepositoryError::database)?;
        self.get_project(id)
    }

    fn delete_project(&self, id: &str) -> RepositoryResult<bool> {
        self.lock()?
            .execute("DELETE FROM projects WHERE id = ?1", params![id])
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }

    fn update_project_configuration(
        &self,
        id: &str,
        name: &str,
        path: &str,
        path_key: &str,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>> {
        validate_non_empty(name, "Project name must not be empty.")?;
        validate_non_empty(path, "Project path must not be empty.")?;
        validate_non_empty(path_key, "Project path key must not be empty.")?;
        validate_utc_timestamp(updated_at)?;
        let changed = self
            .lock()?
            .execute(
                "UPDATE projects SET name = ?2, path = ?3, path_key = ?4,
             missing = 0, hidden = 0, manually_configured = 1, updated_at = ?5
             WHERE id = ?1",
                params![id, name, path, path_key, updated_at],
            )
            .map_err(RepositoryError::database)?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_project(id)
    }

    fn update_project_kind(
        &self,
        id: &str,
        kind: &str,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>> {
        validate_kind(kind)?;
        validate_utc_timestamp(updated_at)?;
        let changed = self
            .lock()?
            .execute(
                "UPDATE projects SET kind = ?2, last_indexed_at = ?3, updated_at = ?3 WHERE id = ?1",
                params![id, kind, updated_at],
            )
            .map_err(RepositoryError::database)?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_project(id)
    }

    fn set_project_hidden(
        &self,
        id: &str,
        hidden: bool,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>> {
        validate_utc_timestamp(updated_at)?;
        let changed = self.lock()?.execute(
            "UPDATE projects SET hidden = ?2, manually_configured = 1, updated_at = ?3 WHERE id = ?1",
            params![id, hidden, updated_at],
        ).map_err(RepositoryError::database)?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_project(id)
    }

    fn relocate_project(
        &self,
        id: &str,
        workspace_root_id: &str,
        path: &str,
        path_key: &str,
        missing: bool,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>> {
        validate_non_empty(workspace_root_id, "Workspace root ID must not be empty.")?;
        validate_non_empty(path, "Project path must not be empty.")?;
        validate_non_empty(path_key, "Project path key must not be empty.")?;
        validate_utc_timestamp(updated_at)?;
        let changed = self
            .lock()?
            .execute(
                "UPDATE projects SET workspace_root_id = ?2, path = ?3, path_key = ?4,
                    missing = ?5, updated_at = ?6 WHERE id = ?1",
                params![id, workspace_root_id, path, path_key, missing, updated_at],
            )
            .map_err(RepositoryError::database)?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_project(id)
    }

    fn apply_project_index(
        &self,
        workspace_root_id: &str,
        entries: &[ProjectIndexEntry],
        indexed_at: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> RepositoryResult<ProjectIndexStats> {
        validate_non_empty(workspace_root_id, "Workspace root ID must not be empty.")?;
        validate_utc_timestamp(indexed_at)?;
        let mut seen = HashSet::new();
        for entry in entries {
            validate_index_entry(entry, workspace_root_id)?;
            if !seen.insert(entry.path_key.as_str()) {
                return Err(RepositoryError::invalid(
                    "A project scan contains duplicate normalized paths.",
                ));
            }
        }
        if cancelled() {
            return Err(RepositoryError::cancelled());
        }

        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let existing = {
            let mut statement = transaction
                .prepare(
                    "SELECT id, scan_path_key, name, path, kind, last_modified_at, missing,
                            hidden, manually_configured
                     FROM projects WHERE workspace_root_id = ?1",
                )
                .map_err(RepositoryError::database)?;
            let rows = statement
                .query_map(params![workspace_root_id], |row| {
                    let id = row.get::<_, String>(0)?;
                    let path_key = row.get::<_, String>(1)?;
                    Ok((
                        path_key.clone(),
                        (
                            id,
                            path_key,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, Option<String>>(5)?,
                            row.get::<_, bool>(6)?,
                            row.get::<_, bool>(7)?,
                            row.get::<_, bool>(8)?,
                        ),
                    ))
                })
                .map_err(RepositoryError::database)?;
            rows.collect::<Result<HashMap<_, _>, _>>()
                .map_err(RepositoryError::database)?
        };
        let mut stats = ProjectIndexStats::default();
        for entry in entries {
            if cancelled() {
                return Err(RepositoryError::cancelled());
            }
            if let Some((id, _, name, path, kind, modified, was_missing, _, manually_configured)) =
                existing.get(&entry.path_key)
            {
                let changed = (!*manually_configured
                    && (name != &entry.name || path != &entry.path))
                    || kind != &entry.kind
                    || modified != &entry.last_modified_at
                    || *was_missing;
                transaction
                    .execute(
                        "UPDATE projects SET
                         name = CASE WHEN manually_configured = 1 THEN name ELSE ?2 END,
                         path = CASE WHEN manually_configured = 1 THEN path ELSE ?3 END,
                         path_key = CASE WHEN manually_configured = 1 THEN path_key ELSE ?7 END,
                         kind = ?4, last_modified_at = ?5, last_indexed_at = ?6, missing = 0,
                         updated_at = CASE WHEN ?8 THEN ?6 ELSE updated_at END WHERE id = ?1",
                        params![
                            id,
                            entry.name,
                            entry.path,
                            entry.kind,
                            entry.last_modified_at,
                            indexed_at,
                            entry.path_key,
                            changed
                        ],
                    )
                    .map_err(RepositoryError::database)?;
                if changed {
                    stats.updated += 1;
                } else {
                    stats.unchanged += 1;
                }
            } else {
                transaction
                    .execute(
                        "INSERT INTO projects(
                            id, workspace_root_id, name, path, path_key, kind, labels_json,
                            favorite, missing, hidden, manually_configured, scan_path_key,
                            last_modified_at, last_indexed_at, created_at, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, '[]', 0, 0, 0, 0, ?5, ?7, ?8, ?8, ?8)",
                        params![
                            entry.id,
                            workspace_root_id,
                            entry.name,
                            entry.path,
                            entry.path_key,
                            entry.kind,
                            entry.last_modified_at,
                            indexed_at
                        ],
                    )
                    .map_err(RepositoryError::database)?;
                stats.new += 1;
            }
        }
        for (path_key, (id, _, _, _, _, _, was_missing, _, manually_configured)) in &existing {
            if !seen.contains(path_key.as_str()) && !*was_missing && !*manually_configured {
                transaction
                    .execute(
                        "UPDATE projects SET missing = 1, last_indexed_at = ?2, updated_at = ?2 WHERE id = ?1",
                        params![id, indexed_at],
                    )
                    .map_err(RepositoryError::database)?;
                stats.missing += 1;
            }
        }
        if cancelled() {
            return Err(RepositoryError::cancelled());
        }
        transaction.commit().map_err(RepositoryError::database)?;
        Ok(stats)
    }
}

// Atlas Hub catalog references never join against the VR registry.
const ATLAS_HUB_PAIR_SELECT: &str = "SELECT p.id, p.name,
    CASE WHEN source.hidden = 0 THEN source.name END,
    CASE WHEN target.hidden = 0 THEN target.name END,
    profile.name
    FROM project_pairs p
    JOIN projects source ON source.id = p.private_project_id
    JOIN projects target ON target.id = p.git_project_id
    JOIN sync_profiles profile ON profile.id = p.sync_profile_id
    WHERE ((source.id = ?1 AND source.hidden = 0) OR (target.id = ?1 AND target.hidden = 0))";

fn atlas_hub_pair_from_row(
    row: &Row<'_>,
) -> rusqlite::Result<crate::atlas_protocol::HubPairSummary> {
    Ok(crate::atlas_protocol::HubPairSummary {
        id: row.get(0)?,
        name: row.get(1)?,
        private_project: row.get(2)?,
        git_project: row.get(3)?,
        profile: row.get(4)?,
    })
}

#[derive(PartialEq, Eq)]
pub(crate) struct HubUnlinkSnapshot {
    pub(crate) impact: crate::atlas_protocol::HubUnlinkImpact,
    pair: ProjectPair,
    profile: SyncProfile,
    references: Vec<String>,
    manifest: Option<StoredSyncManifest>,
}

impl SqliteRepository {
    pub(crate) fn atlas_hub_pairs(
        &self,
        project_id: &str,
    ) -> RepositoryResult<Option<crate::atlas_protocol::HubPairPage>> {
        use crate::atlas_protocol::{HubPairPage, HUB_PAIR_LIMIT};
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(RepositoryError::database)?;
        let visible: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND hidden = 0)",
                [project_id],
                |row| row.get(0),
            )
            .map_err(RepositoryError::database)?;
        if !visible {
            return Ok(None);
        }
        let sql = format!("{ATLAS_HUB_PAIR_SELECT} ORDER BY p.name COLLATE NOCASE, p.id LIMIT ?2");
        let mut statement = tx.prepare(&sql).map_err(RepositoryError::database)?;
        let mut items = statement
            .query_map(
                params![project_id, HUB_PAIR_LIMIT + 1],
                atlas_hub_pair_from_row,
            )
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        let truncated = items.len() > HUB_PAIR_LIMIT;
        items.truncate(HUB_PAIR_LIMIT);
        Ok(Some(HubPairPage {
            project_id: project_id.into(),
            items,
            truncated,
        }))
    }

    pub(crate) fn atlas_hub_unlink_impact(
        &self,
        project_id: &str,
        hub_pair_id: &str,
    ) -> RepositoryResult<Option<crate::atlas_protocol::HubUnlinkImpact>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(RepositoryError::database)?;
        Self::hub_unlink_impact(&tx, project_id, hub_pair_id)
    }

    fn hub_unlink_impact(
        tx: &rusqlite::Transaction<'_>,
        project_id: &str,
        hub_pair_id: &str,
    ) -> RepositoryResult<Option<crate::atlas_protocol::HubUnlinkImpact>> {
        let Some(pair) = tx
            .query_row(
                &format!("{ATLAS_HUB_PAIR_SELECT} AND p.id = ?2"),
                params![project_id, hub_pair_id],
                atlas_hub_pair_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)?
        else {
            return Ok(None);
        };
        let (manifest_present, manifest_entries, other_profile_references) = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pair_sync_manifests WHERE pair_id = p.id),
                    (SELECT count(*) FROM pair_sync_manifest_entries WHERE pair_id = p.id),
                    (SELECT count(*) FROM project_pairs q WHERE q.sync_profile_id = p.sync_profile_id AND q.id <> p.id)
             FROM project_pairs p WHERE p.id = ?1", [&pair.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).map_err(RepositoryError::database)?;
        Ok(Some(crate::atlas_protocol::HubUnlinkImpact {
            project_id: project_id.into(),
            pair,
            manifest_present,
            manifest_entries,
            other_profile_references,
        }))
    }

    fn hub_unlink_snapshot(
        tx: &rusqlite::Transaction<'_>,
        target: &crate::atlas_protocol::HubUnlinkTarget,
    ) -> RepositoryResult<Option<HubUnlinkSnapshot>> {
        let id = &target.hub_pair_id;
        let Some(impact) = Self::hub_unlink_impact(tx, &target.project_id, id)? else {
            return Ok(None);
        };
        let pair = tx
            .query_row(
                &format!("{} WHERE id = ?1", project_pair_select()),
                [id],
                project_pair_from_row,
            )
            .map_err(RepositoryError::database)?;
        let profile = tx
            .query_row(
                &format!("{} WHERE id = ?1", sync_profile_select()),
                [&pair.sync_profile_id],
                sync_profile_from_row,
            )
            .map_err(RepositoryError::database)?;
        let mut refs = tx
            .prepare(
                "SELECT id FROM project_pairs WHERE sync_profile_id = ?1 AND id <> ?2 ORDER BY id",
            )
            .map_err(RepositoryError::database)?;
        let references = refs
            .query_map(params![profile.id, id], |row| row.get(0))
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        let manifest = read_manifest(tx, id)?;
        Ok(Some(HubUnlinkSnapshot {
            impact,
            pair,
            profile,
            references,
            manifest,
        }))
    }

    pub(crate) fn atlas_hub_unlink_snapshot(
        &self,
        target: &crate::atlas_protocol::HubUnlinkTarget,
    ) -> RepositoryResult<Option<HubUnlinkSnapshot>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(RepositoryError::database)?;
        Self::hub_unlink_snapshot(&tx, target)
    }

    pub(crate) fn atlas_unlink_hub_pair(
        &self,
        expected: &HubUnlinkSnapshot,
    ) -> RepositoryResult<bool> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        if Self::hub_unlink_snapshot(&tx, &expected.impact.target())?.as_ref() != Some(expected) {
            return Ok(false);
        }
        // The existing SQLite foreign keys cascade only to this Pair's manifest
        // and its entries. No legacy command, task, audit or VR write is invoked.
        let changed = tx
            .execute(
                "DELETE FROM project_pairs WHERE id = ?1",
                [&expected.pair.id],
            )
            .map_err(RepositoryError::database)?;
        if changed != 1 || !Self::hub_pair_absent(&tx, &expected.pair.id)? {
            return Err(RepositoryError::invalid(
                "Hub unlink did not remove the reviewed record and manifest.",
            ));
        }
        tx.commit().map_err(RepositoryError::database)?;
        Ok(true)
    }

    fn hub_pair_absent(conn: &rusqlite::Connection, id: &str) -> RepositoryResult<bool> {
        conn.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM project_pairs WHERE id = ?1)
                 AND NOT EXISTS(SELECT 1 FROM pair_sync_manifests WHERE pair_id = ?1)
                 AND NOT EXISTS(SELECT 1 FROM pair_sync_manifest_entries WHERE pair_id = ?1)",
            [id],
            |row| row.get(0),
        )
        .map_err(RepositoryError::database)
    }

    pub(crate) fn atlas_hub_unlink_verified(&self, id: &str) -> RepositoryResult<bool> {
        let conn = self.lock()?;
        Self::hub_pair_absent(&conn, id)
    }
}

mod hub_create;
mod hub_profiles;
pub(crate) use hub_create::{HubCreateSnapshot, HubEditSnapshot};

fn insert_project_pair(
    transaction: &rusqlite::Transaction<'_>,
    pair: &ProjectPair,
) -> RepositoryResult<()> {
    transaction
            .execute(
                "INSERT INTO project_pairs(id, name, private_project_id, source_subpath, git_project_id,
                sync_direction, sync_profile_id, default_git_identity_id,
                auto_snapshot_before_sync, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    pair.id,
                    pair.name,
                    pair.private_project_id,
                    pair.source_subpath,
                    pair.git_project_id,
                    pair.sync_direction.to_string(),
                    pair.sync_profile_id,
                    pair.default_git_identity_id,
                    pair.auto_snapshot_before_sync,
                    pair.created_at,
                    pair.updated_at
                ],
            )
            .map_err(RepositoryError::database)?;
    insert_lightweight_audit(
        transaction,
        "project_pair.created",
        "Project pair created.",
        serde_json::json!({"pairId": pair.id}),
        &pair.updated_at,
    )
}

fn write_project_pair_update(
    transaction: &rusqlite::Transaction<'_>,
    pair: &ProjectPair,
) -> RepositoryResult<()> {
    let count = transaction.execute(
        "UPDATE project_pairs SET name=?2, private_project_id=?3, source_subpath=?4, git_project_id=?5,
         sync_direction=?6, sync_profile_id=?7, default_git_identity_id=?8,
         auto_snapshot_before_sync=?9, updated_at=?10 WHERE id=?1",
        params![pair.id, pair.name, pair.private_project_id, pair.source_subpath, pair.git_project_id,
            pair.sync_direction.to_string(), pair.sync_profile_id, pair.default_git_identity_id,
            pair.auto_snapshot_before_sync, pair.updated_at],
    ).map_err(RepositoryError::database)?;
    if count != 1 {
        return Err(RepositoryError::not_found("Project pair was not found."));
    }
    insert_lightweight_audit(
        transaction,
        "project_pair.updated",
        "Project pair updated.",
        serde_json::json!({"pairId": pair.id}),
        &pair.updated_at,
    )
}

impl PairingRepository for SqliteRepository {
    fn create_project_pair(&self, pair: &ProjectPair) -> RepositoryResult<()> {
        validate_project_pair(pair)?;
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        validate_pair_references(&transaction, pair)?;
        insert_project_pair(&transaction, pair)?;
        transaction.commit().map_err(RepositoryError::database)
    }

    fn update_project_pair(&self, pair: &ProjectPair) -> RepositoryResult<()> {
        validate_project_pair(pair)?;
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        validate_pair_references(&transaction, pair)?;
        write_project_pair_update(&transaction, pair)?;
        transaction.commit().map_err(RepositoryError::database)
    }

    fn get_project_pair(&self, id: &str) -> RepositoryResult<Option<ProjectPair>> {
        self.lock()?
            .query_row(
                &format!("{} WHERE id=?1", project_pair_select()),
                params![id],
                project_pair_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn list_project_pairs(&self) -> RepositoryResult<Vec<ProjectPair>> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(&format!(
                "{} ORDER BY name COLLATE NOCASE, id",
                project_pair_select()
            ))
            .map_err(RepositoryError::database)?;
        let rows = statement
            .query_map([], project_pair_from_row)
            .map_err(RepositoryError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)
    }

    fn preview_remove_project_pair(
        &self,
        id: &str,
    ) -> RepositoryResult<Option<RemoveProjectPairPreview>> {
        self.lock()?
            .query_row(
                "SELECT id, name, private_project_id, git_project_id, sync_profile_id
             FROM project_pairs WHERE id=?1",
                params![id],
                |row| {
                    Ok(RemoveProjectPairPreview {
                        pair_id: row.get(0)?,
                        pair_name: row.get(1)?,
                        private_project_id: row.get(2)?,
                        git_project_id: row.get(3)?,
                        sync_profile_id: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn remove_project_pair(&self, id: &str) -> RepositoryResult<bool> {
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let pair = transaction
            .query_row(
                "SELECT id, updated_at FROM project_pairs WHERE id=?1",
                params![id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(RepositoryError::database)?;
        let Some((pair_id, timestamp)) = pair else {
            return Ok(false);
        };
        transaction
            .execute("DELETE FROM project_pairs WHERE id=?1", params![id])
            .map_err(RepositoryError::database)?;
        insert_lightweight_audit(
            &transaction,
            "project_pair.removed",
            "Project pair removed.",
            serde_json::json!({"pairId": pair_id}),
            &timestamp,
        )?;
        transaction.commit().map_err(RepositoryError::database)?;
        Ok(true)
    }

    fn create_sync_profile(&self, profile: &SyncProfile) -> RepositoryResult<()> {
        validate_sync_profile(profile)?;
        if profile.version != 1 {
            return Err(RepositoryError::invalid(
                "A new sync profile must start at version one.",
            ));
        }
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        insert_sync_profile_with_audit(&transaction, profile)?;
        transaction.commit().map_err(RepositoryError::database)
    }

    fn update_sync_profile(&self, profile: &SyncProfile) -> RepositoryResult<SyncProfile> {
        validate_sync_profile(profile)?;
        let next_version = profile
            .version
            .checked_add(1)
            .ok_or_else(|| RepositoryError::conflict("Sync profile version is exhausted."))?;
        let payload = sync_profile_json(profile)?;
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let count = transaction
            .execute(
                "UPDATE sync_profiles SET name=?2, include_rules_json=?3, exclude_rules_json=?4,
                sensitive_rules_json=?5, required_rules_json=?6, preserved_rules_json=?7,
                forbidden_rules_json=?8, delete_policy=?9, symlink_policy=?10,
                line_ending_policy=?11, permission_policy=?12, pre_hooks_json=?13,
                post_hooks_json=?14, version=?15, updated_at=?16 WHERE id=?1 AND version=?17",
                params![
                    profile.id,
                    profile.name,
                    payload[0],
                    payload[1],
                    payload[2],
                    payload[3],
                    payload[4],
                    payload[5],
                    profile.delete_policy,
                    profile.symlink_policy,
                    profile.line_ending_policy,
                    profile.permission_policy,
                    payload[6],
                    payload[7],
                    next_version,
                    profile.updated_at,
                    profile.version
                ],
            )
            .map_err(RepositoryError::database)?;
        if count == 0 {
            let exists = transaction
                .query_row(
                    "SELECT 1 FROM sync_profiles WHERE id=?1",
                    params![profile.id],
                    |_| Ok(()),
                )
                .optional()
                .map_err(RepositoryError::database)?
                .is_some();
            return Err(if exists {
                RepositoryError::conflict("Sync profile changed; reload it before updating.")
            } else {
                RepositoryError::not_found("Sync profile was not found.")
            });
        }
        insert_lightweight_audit(
            &transaction,
            "sync_profile.updated",
            "Sync profile updated.",
            serde_json::json!({"profileId": profile.id, "version": next_version}),
            &profile.updated_at,
        )?;
        transaction.commit().map_err(RepositoryError::database)?;
        let mut updated = profile.clone();
        updated.version = next_version;
        Ok(updated)
    }

    fn get_sync_profile(&self, id: &str) -> RepositoryResult<Option<SyncProfile>> {
        self.lock()?
            .query_row(
                &format!("{} WHERE id=?1", sync_profile_select()),
                params![id],
                sync_profile_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn list_sync_profiles(&self) -> RepositoryResult<Vec<SyncProfile>> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(&format!(
                "{} ORDER BY name COLLATE NOCASE, id",
                sync_profile_select()
            ))
            .map_err(RepositoryError::database)?;
        let rows = statement
            .query_map([], sync_profile_from_row)
            .map_err(RepositoryError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)
    }

    fn remove_sync_profile(&self, id: &str) -> RepositoryResult<bool> {
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let profile = transaction
            .query_row(
                "SELECT id, updated_at FROM sync_profiles WHERE id=?1",
                params![id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(RepositoryError::database)?;
        let Some((profile_id, timestamp)) = profile else {
            return Ok(false);
        };
        let uses: u64 = transaction
            .query_row(
                "SELECT count(*) FROM project_pairs WHERE sync_profile_id=?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(RepositoryError::database)?;
        if uses > 0 {
            return Err(RepositoryError::conflict(
                "Sync profile is still used by a project pair.",
            ));
        }
        transaction
            .execute("DELETE FROM sync_profiles WHERE id=?1", params![id])
            .map_err(RepositoryError::database)?;
        insert_lightweight_audit(
            &transaction,
            "sync_profile.removed",
            "Sync profile removed.",
            serde_json::json!({"profileId": profile_id}),
            &timestamp,
        )?;
        transaction.commit().map_err(RepositoryError::database)?;
        Ok(true)
    }

    fn count_project_pairs_for_identity(&self, id: &str) -> RepositoryResult<u64> {
        self.lock()?
            .query_row(
                "SELECT count(*) FROM project_pairs WHERE default_git_identity_id=?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(RepositoryError::database)
    }
}

fn read_manifest(
    connection: &rusqlite::Connection,
    pair_id: &str,
) -> RepositoryResult<Option<StoredSyncManifest>> {
    let header = connection
        .query_row(
            "SELECT pair_id, version, source_version_hash, target_version_hash,
                    profile_version_hash, identity_version_hash, last_synced_at, created_at
             FROM pair_sync_manifests WHERE pair_id = ?1",
            params![pair_id],
            |row| {
                Ok(StoredSyncManifest {
                    pair_id: row.get(0)?,
                    version: row.get::<_, i64>(1)? as u64,
                    source_version_hash: row.get(2)?,
                    target_version_hash: row.get(3)?,
                    profile_version_hash: row.get(4)?,
                    identity_version_hash: row.get(5)?,
                    last_synced_at: row.get(6)?,
                    created_at: row.get(7)?,
                    entries: BTreeMap::new(),
                })
            },
        )
        .optional()
        .map_err(RepositoryError::database)?;
    let Some(mut manifest) = header else {
        return Ok(None);
    };
    let mut statement = connection
        .prepare(
            "SELECT relative_path, size_bytes, mtime_ms, content_hash, source_hash,
                    target_hash, last_synced_at FROM pair_sync_manifest_entries
             WHERE pair_id = ?1 ORDER BY relative_path",
        )
        .map_err(RepositoryError::database)?;
    let rows = statement
        .query_map(params![pair_id], |row| {
            Ok(StoredManifestEntry {
                relative_path: row.get(0)?,
                size: row.get::<_, Option<i64>>(1)?.map(|value| value as u64),
                mtime_ms: row.get::<_, Option<i64>>(2)?.map(|value| value as u64),
                content_hash: row.get(3)?,
                source_hash: row.get(4)?,
                target_hash: row.get(5)?,
                last_synced_at: row.get(6)?,
            })
        })
        .map_err(RepositoryError::database)?;
    for entry in rows {
        let entry = entry.map_err(RepositoryError::database)?;
        manifest.entries.insert(entry.relative_path.clone(), entry);
    }
    Ok(Some(manifest))
}
fn validate_manifest(manifest: &StoredSyncManifest) -> RepositoryResult<()> {
    validate_non_empty(&manifest.pair_id, "Manifest pair ID must not be empty.")?;
    if manifest.version == 0 {
        return Err(RepositoryError::invalid(
            "Manifest version must be positive.",
        ));
    }
    validate_utc_timestamp(&manifest.last_synced_at)?;
    validate_utc_timestamp(&manifest.created_at)?;
    if manifest.version > i64::MAX as u64 {
        return Err(RepositoryError::invalid(
            "Manifest version exceeds SQLite integer range.",
        ));
    }
    Ok(())
}
fn write_manifest(
    connection: &rusqlite::Connection,
    manifest: &StoredSyncManifest,
) -> RepositoryResult<()> {
    connection
        .execute(
            "INSERT INTO pair_sync_manifests(pair_id, version, source_version_hash,
                target_version_hash, profile_version_hash, identity_version_hash,
                last_synced_at, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(pair_id) DO UPDATE SET version=excluded.version,
                source_version_hash=excluded.source_version_hash,
                target_version_hash=excluded.target_version_hash,
                profile_version_hash=excluded.profile_version_hash,
                identity_version_hash=excluded.identity_version_hash,
                last_synced_at=excluded.last_synced_at, created_at=excluded.created_at",
            params![
                manifest.pair_id,
                manifest.version as i64,
                manifest.source_version_hash,
                manifest.target_version_hash,
                manifest.profile_version_hash,
                manifest.identity_version_hash,
                manifest.last_synced_at,
                manifest.created_at
            ],
        )
        .map_err(RepositoryError::database)?;
    connection
        .execute(
            "DELETE FROM pair_sync_manifest_entries WHERE pair_id=?1",
            params![manifest.pair_id],
        )
        .map_err(RepositoryError::database)?;
    for entry in manifest.entries.values() {
        if entry.relative_path.starts_with('/')
            || entry.relative_path.split('/').any(|part| part == "..")
        {
            return Err(RepositoryError::invalid(
                "Manifest paths must be safe relative paths.",
            ));
        }
        validate_utc_timestamp(&entry.last_synced_at)?;
        connection
            .execute(
                "INSERT INTO pair_sync_manifest_entries(pair_id, relative_path, size_bytes,
                    mtime_ms, content_hash, source_hash, target_hash, last_synced_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    manifest.pair_id,
                    entry.relative_path,
                    entry.size.map(|v| v as i64),
                    entry.mtime_ms.map(|v| v as i64),
                    entry.content_hash,
                    entry.source_hash,
                    entry.target_hash,
                    entry.last_synced_at
                ],
            )
            .map_err(RepositoryError::database)?;
    }
    Ok(())
}
impl SyncManifestRepository for SqliteRepository {
    fn get_sync_manifest(&self, pair_id: &str) -> RepositoryResult<Option<StoredSyncManifest>> {
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let manifest = read_manifest(&transaction, pair_id)?;
        transaction.commit().map_err(RepositoryError::database)?;
        Ok(manifest)
    }
    fn save_sync_manifest(&self, manifest: &StoredSyncManifest) -> RepositoryResult<()> {
        validate_manifest(manifest)?;
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        write_manifest(&transaction, manifest)?;
        transaction.commit().map_err(RepositoryError::database)
    }
    fn compare_and_save_sync_manifest(
        &self,
        expected: Option<&StoredSyncManifest>,
        manifest: &StoredSyncManifest,
    ) -> RepositoryResult<bool> {
        validate_manifest(manifest)?;
        if expected.is_some_and(|old| old.pair_id != manifest.pair_id)
            || expected.map_or(0, |old| old.version).checked_add(1) != Some(manifest.version)
        {
            return Err(RepositoryError::invalid(
                "Manifest successor does not match original binding/version.",
            ));
        }
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        if read_manifest(&transaction, &manifest.pair_id)?.as_ref() != expected {
            return Ok(false);
        }
        write_manifest(&transaction, manifest)?;
        transaction.commit().map_err(RepositoryError::database)?;
        Ok(true)
    }
}

impl GitIdentityRepository for SqliteRepository {
    fn create_git_identity(&self, identity: &GitIdentity) -> RepositoryResult<()> {
        validate_git_identity(identity)?;
        self.lock()?
            .execute(
                "INSERT INTO git_identities(
                id, name, provider, host, username, email, auth_method, credential_reference,
                ssh_host_alias, commit_author_name, commit_author_email, signing_method,
                signing_key_reference, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    identity.id,
                    identity.name,
                    identity.provider,
                    identity.host,
                    identity.username,
                    identity.email,
                    identity.auth_method.to_string(),
                    identity.credential_reference,
                    identity.ssh_host_alias,
                    identity.commit_author_name,
                    identity.commit_author_email,
                    identity.signing_method.to_string(),
                    identity.signing_key_reference,
                    identity.created_at,
                    identity.updated_at
                ],
            )
            .map_err(RepositoryError::database)?;
        Ok(())
    }

    fn update_git_identity(&self, identity: &GitIdentity) -> RepositoryResult<()> {
        validate_git_identity(identity)?;
        let count = self
            .lock()?
            .execute(
                "UPDATE git_identities SET name=?2, provider=?3, host=?4, username=?5, email=?6,
                auth_method=?7, credential_reference=?8, ssh_host_alias=?9,
                commit_author_name=?10, commit_author_email=?11, signing_method=?12,
                signing_key_reference=?13, updated_at=?14 WHERE id=?1",
                params![
                    identity.id,
                    identity.name,
                    identity.provider,
                    identity.host,
                    identity.username,
                    identity.email,
                    identity.auth_method.to_string(),
                    identity.credential_reference,
                    identity.ssh_host_alias,
                    identity.commit_author_name,
                    identity.commit_author_email,
                    identity.signing_method.to_string(),
                    identity.signing_key_reference,
                    identity.updated_at
                ],
            )
            .map_err(RepositoryError::database)?;
        if count == 0 {
            return Err(RepositoryError::not_found("Git identity was not found."));
        }
        Ok(())
    }

    fn get_git_identity(&self, id: &str) -> RepositoryResult<Option<GitIdentity>> {
        self.lock()?.query_row(
            "SELECT id, name, provider, host, username, email, auth_method, credential_reference,
                ssh_host_alias, commit_author_name, commit_author_email, signing_method,
                signing_key_reference, created_at, updated_at FROM git_identities WHERE id=?1",
            params![id], git_identity_from_row,
        ).optional().map_err(RepositoryError::database)
    }

    fn list_git_identities(&self) -> RepositoryResult<Vec<GitIdentity>> {
        let connection = self.lock()?;
        let mut statement = connection.prepare(
            "SELECT id, name, provider, host, username, email, auth_method, credential_reference,
                ssh_host_alias, commit_author_name, commit_author_email, signing_method,
                signing_key_reference, created_at, updated_at FROM git_identities ORDER BY name, id"
        ).map_err(RepositoryError::database)?;
        let rows = statement
            .query_map([], git_identity_from_row)
            .map_err(RepositoryError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)
    }

    fn delete_git_identity(&self, id: &str) -> RepositoryResult<bool> {
        if self.count_remote_bindings_for_identity(id)? > 0 {
            return Err(RepositoryError::conflict(
                "Git identity is still used by a remote binding.",
            ));
        }
        if self.count_project_pairs_for_identity(id)? > 0 {
            return Err(RepositoryError::conflict(
                "Git identity is still used as a project pair default.",
            ));
        }
        self.lock()?
            .execute("DELETE FROM git_identities WHERE id=?1", params![id])
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }

    fn count_remote_bindings_for_identity(&self, id: &str) -> RepositoryResult<u64> {
        self.lock()?
            .query_row(
                "SELECT count(*) FROM remote_bindings WHERE git_identity_id=?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(RepositoryError::database)
    }
}

impl RemoteBindingRepository for SqliteRepository {
    fn upsert_remote_binding(&self, binding: &RemoteBinding) -> RepositoryResult<()> {
        validate_remote_binding(binding)?;
        self.lock()?
            .execute(
                "INSERT INTO remote_bindings(id, project_id, name, provider, url, branch,
                git_identity_id, is_default, last_fetch_at, last_push_at, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
             ON CONFLICT(id) DO UPDATE SET project_id=excluded.project_id, name=excluded.name,
                provider=excluded.provider, url=excluded.url, branch=excluded.branch,
                git_identity_id=excluded.git_identity_id, is_default=excluded.is_default,
                last_fetch_at=excluded.last_fetch_at, last_push_at=excluded.last_push_at,
                updated_at=excluded.updated_at",
                params![
                    binding.id,
                    binding.project_id,
                    binding.name,
                    binding.provider,
                    binding.url,
                    binding.branch,
                    binding.git_identity_id,
                    binding.is_default,
                    binding.last_fetch_at,
                    binding.last_push_at,
                    binding.created_at,
                    binding.updated_at
                ],
            )
            .map_err(RepositoryError::database)?;
        Ok(())
    }

    fn list_remote_bindings(
        &self,
        project_id: Option<&str>,
    ) -> RepositoryResult<Vec<RemoteBinding>> {
        let connection = self.lock()?;
        let sql = "SELECT id, project_id, name, provider, url, branch, git_identity_id,
            is_default, last_fetch_at, last_push_at, created_at, updated_at FROM remote_bindings
            WHERE (?1 IS NULL OR project_id=?1) ORDER BY project_id, is_default DESC, name";
        let mut statement = connection.prepare(sql).map_err(RepositoryError::database)?;
        let rows = statement
            .query_map(params![project_id], remote_binding_from_row)
            .map_err(RepositoryError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)
    }

    fn delete_remote_binding(&self, id: &str) -> RepositoryResult<bool> {
        self.lock()?
            .execute("DELETE FROM remote_bindings WHERE id=?1", params![id])
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }
}

impl TaskRepository for SqliteRepository {
    fn create_task(&self, task: &Task) -> RepositoryResult<()> {
        validate_non_empty(&task.id, "Task ID must not be empty.")?;
        validate_utc_timestamp(&task.created_at)?;
        validate_optional_utc_timestamp(task.started_at.as_deref())?;
        validate_optional_utc_timestamp(task.finished_at.as_deref())?;
        if task.status != TaskStatus::Queued {
            return Err(RepositoryError::invalid(
                "A new task must have queued status.",
            ));
        }
        if !(0.0..=1.0).contains(&task.progress) {
            return Err(RepositoryError::invalid(
                "Task progress must be between zero and one.",
            ));
        }
        let command_preview = redact_for_storage(&task.command_preview);
        self.lock()?
            .execute(
                "INSERT INTO tasks(
                    id, request_id, task_type, project_id, status, risk_level,
                    progress, command_preview, created_at, started_at,
                    finished_at, error_code
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    task.id,
                    task.request_id,
                    task.task_type,
                    task.project_id,
                    task.status.to_string(),
                    task.risk_level,
                    task.progress,
                    command_preview,
                    task.created_at,
                    task.started_at,
                    task.finished_at,
                    task.error_code,
                ],
            )
            .map_err(RepositoryError::database)?;
        Ok(())
    }

    fn get_task(&self, id: &str) -> RepositoryResult<Option<Task>> {
        self.lock()?
            .query_row(
                "SELECT id, request_id, task_type, project_id, status, risk_level,
                        progress, command_preview, created_at, started_at,
                        finished_at, error_code
                 FROM tasks WHERE id = ?1",
                params![id],
                task_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)
    }

    fn list_tasks(&self) -> RepositoryResult<Vec<Task>> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id, request_id, task_type, project_id, status, risk_level,
                        progress, command_preview, created_at, started_at,
                        finished_at, error_code
                 FROM tasks ORDER BY created_at DESC, id",
            )
            .map_err(RepositoryError::database)?;
        let tasks = statement
            .query_map([], task_from_row)
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(tasks)
    }

    fn list_audit_entries(&self, query: &AuditQuery) -> RepositoryResult<AuditPage> {
        let connection = self.lock()?;
        let total = connection
            .query_row(
                "SELECT COUNT(*) FROM audit_entries WHERE (?1 IS NULL OR task_id = ?1)",
                params![query.task_id],
                |row| row.get(0),
            )
            .map_err(RepositoryError::database)?;
        let mut statement = connection
            .prepare(
                "SELECT id, task_id, event_type, summary, details_json, created_at
                 FROM audit_entries
                 WHERE (?1 IS NULL OR task_id = ?1)
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?2",
            )
            .map_err(RepositoryError::database)?;
        let entries = statement
            .query_map(params![query.task_id, query.limit.clamp(1, 500)], |row| {
                let details_json: String = row.get(4)?;
                Ok(AuditEntry {
                    id: row.get(0)?,
                    task_id: row.get(1)?,
                    event_type: row.get(2)?,
                    summary: row.get(3)?,
                    details: parse_json(4, &details_json)?,
                    created_at: row.get(5)?,
                })
            })
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(AuditPage { entries, total })
    }

    fn delete_task(&self, id: &str) -> RepositoryResult<bool> {
        self.lock()?
            .execute("DELETE FROM tasks WHERE id = ?1", params![id])
            .map(|count| count > 0)
            .map_err(RepositoryError::database)
    }

    fn transition_with_audit(
        &self,
        transition: &TaskTransition,
        audit: &AuditEntry,
    ) -> RepositoryResult<()> {
        if !(0.0..=1.0).contains(&transition.progress) {
            return Err(RepositoryError::invalid(
                "Task progress must be between zero and one.",
            ));
        }
        validate_optional_utc_timestamp(transition.started_at.as_deref())?;
        validate_optional_utc_timestamp(transition.finished_at.as_deref())?;
        validate_utc_timestamp(&audit.created_at)?;
        if audit.task_id.as_deref() != Some(transition.task_id.as_str()) {
            return Err(RepositoryError::invalid(
                "Audit task ID must match the transitioned task.",
            ));
        }

        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let current_status = transaction
            .query_row(
                "SELECT status FROM tasks WHERE id = ?1",
                params![transition.task_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(RepositoryError::database)?
            .ok_or_else(|| RepositoryError::not_found("Task was not found."))?;
        let current_status = TaskStatus::from_str(&current_status)
            .map_err(|_| RepositoryError::database("Unknown task status in database"))?;
        if !current_status.can_transition_to(transition.next_status) {
            return Err(RepositoryError::invalid(
                "The requested task status transition is not allowed.",
            ));
        }

        transaction
            .execute(
                "UPDATE tasks SET
                    status = ?2, progress = ?3,
                    started_at = COALESCE(?4, started_at),
                    finished_at = COALESCE(?5, finished_at),
                    error_code = ?6
                 WHERE id = ?1",
                params![
                    transition.task_id,
                    transition.next_status.to_string(),
                    transition.progress,
                    transition.started_at,
                    transition.finished_at,
                    transition.error_code,
                ],
            )
            .map_err(RepositoryError::database)?;

        let summary = redact_for_storage(&audit.summary);
        let details = redact_json_for_storage(&audit.details);
        let details_json = serde_json::to_string(&details).map_err(RepositoryError::database)?;
        transaction
            .execute(
                "INSERT INTO audit_entries(
                    id, task_id, event_type, summary, details_json, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    audit.id,
                    audit.task_id,
                    audit.event_type,
                    summary,
                    details_json,
                    audit.created_at,
                ],
            )
            .map_err(RepositoryError::database)?;
        transaction.commit().map_err(RepositoryError::database)
    }
}

fn project_pair_select() -> &'static str {
    "SELECT id, name, private_project_id, source_subpath, git_project_id, sync_direction,
            sync_profile_id, default_git_identity_id, auto_snapshot_before_sync,
            created_at, updated_at FROM project_pairs"
}

fn project_pair_from_row(row: &Row<'_>) -> rusqlite::Result<ProjectPair> {
    let direction: String = row.get(5)?;
    Ok(ProjectPair {
        id: row.get(0)?,
        name: row.get(1)?,
        private_project_id: row.get(2)?,
        source_subpath: row.get(3)?,
        git_project_id: row.get(4)?,
        sync_direction: SyncDirection::from_str(&direction)
            .map_err(|_| invalid_enum(5, "sync direction"))?,
        sync_profile_id: row.get(6)?,
        default_git_identity_id: row.get(7)?,
        auto_snapshot_before_sync: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn sync_profile_select() -> &'static str {
    "SELECT id, name, include_rules_json, exclude_rules_json, sensitive_rules_json,
            required_rules_json, preserved_rules_json, forbidden_rules_json,
            delete_policy, symlink_policy, line_ending_policy, permission_policy,
            pre_hooks_json, post_hooks_json, version, created_at, updated_at
     FROM sync_profiles"
}

fn sync_profile_from_row(row: &Row<'_>) -> rusqlite::Result<SyncProfile> {
    Ok(SyncProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        include_rules: parse_json(2, &row.get::<_, String>(2)?)?,
        exclude_rules: parse_json(3, &row.get::<_, String>(3)?)?,
        sensitive_rules: parse_json(4, &row.get::<_, String>(4)?)?,
        required_rules: parse_json(5, &row.get::<_, String>(5)?)?,
        preserved_rules: parse_json(6, &row.get::<_, String>(6)?)?,
        forbidden_rules: parse_json(7, &row.get::<_, String>(7)?)?,
        delete_policy: row.get(8)?,
        symlink_policy: row.get(9)?,
        line_ending_policy: row.get(10)?,
        permission_policy: row.get(11)?,
        pre_hooks: parse_json(12, &row.get::<_, String>(12)?)?,
        post_hooks: parse_json(13, &row.get::<_, String>(13)?)?,
        version: row.get(14)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
    })
}

fn write_sync_profile_insert(
    connection: &Connection,
    profile: &SyncProfile,
) -> RepositoryResult<()> {
    let payload = sync_profile_json(profile)?;
    connection
        .execute(
            "INSERT INTO sync_profiles(id, name, include_rules_json, exclude_rules_json,
            sensitive_rules_json, required_rules_json, preserved_rules_json, forbidden_rules_json,
            delete_policy, symlink_policy, line_ending_policy, permission_policy,
            pre_hooks_json, post_hooks_json, version, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![
                profile.id,
                profile.name,
                payload[0],
                payload[1],
                payload[2],
                payload[3],
                payload[4],
                payload[5],
                profile.delete_policy,
                profile.symlink_policy,
                profile.line_ending_policy,
                profile.permission_policy,
                payload[6],
                payload[7],
                profile.version,
                profile.created_at,
                profile.updated_at
            ],
        )
        .map(|_| ())
        .map_err(RepositoryError::database)
}

fn sync_profile_json(profile: &SyncProfile) -> RepositoryResult<[String; 8]> {
    Ok([
        serde_json::to_string(&profile.include_rules).map_err(RepositoryError::database)?,
        serde_json::to_string(&profile.exclude_rules).map_err(RepositoryError::database)?,
        serde_json::to_string(&profile.sensitive_rules).map_err(RepositoryError::database)?,
        serde_json::to_string(&profile.required_rules).map_err(RepositoryError::database)?,
        serde_json::to_string(&profile.preserved_rules).map_err(RepositoryError::database)?,
        serde_json::to_string(&profile.forbidden_rules).map_err(RepositoryError::database)?,
        serde_json::to_string(&profile.pre_hooks).map_err(RepositoryError::database)?,
        serde_json::to_string(&profile.post_hooks).map_err(RepositoryError::database)?,
    ])
}

fn validate_project_pair(pair: &ProjectPair) -> RepositoryResult<()> {
    validate_non_empty(&pair.id, "Project pair ID must not be empty.")?;
    validate_non_empty(&pair.name, "Project pair name must not be empty.")?;
    validate_non_empty(
        &pair.private_project_id,
        "Private project ID must not be empty.",
    )?;
    validate_non_empty(&pair.git_project_id, "Git project ID must not be empty.")?;
    if let Some(source_subpath) = pair.source_subpath.as_deref() {
        validate_source_subpath(source_subpath)?;
    }
    validate_non_empty(&pair.sync_profile_id, "Sync profile ID must not be empty.")?;
    if pair.private_project_id == pair.git_project_id {
        return Err(RepositoryError::conflict(
            "A project cannot be paired with itself.",
        ));
    }
    validate_utc_timestamp(&pair.created_at)?;
    validate_utc_timestamp(&pair.updated_at)
}

fn validate_source_subpath(value: &str) -> RepositoryResult<()> {
    let normalized = value.replace('\\', "/");
    let path = std::path::Path::new(&normalized);
    if value.trim().is_empty()
        || value.contains('\\')
        || path.is_absolute()
        || normalized.starts_with('/')
        || normalized.ends_with('/')
        || normalized.contains("//")
        || normalized.contains(':')
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(RepositoryError::invalid(
            "Pair source subpath must be a safe relative path inside the private project.",
        ));
    }
    Ok(())
}

fn validate_pair_references(connection: &Connection, pair: &ProjectPair) -> RepositoryResult<()> {
    let private = load_pair_project(connection, &pair.private_project_id)?
        .ok_or_else(|| RepositoryError::not_found("Private project was not found."))?;
    let git = load_pair_project(connection, &pair.git_project_id)?
        .ok_or_else(|| RepositoryError::not_found("Git project was not found."))?;
    if private.2 != "private" {
        return Err(RepositoryError::conflict(
            "Private project must belong to a private workspace root.",
        ));
    }
    if git.2 != "git" {
        return Err(RepositoryError::conflict(
            "Git project must belong to a git workspace root.",
        ));
    }
    if !matches!(git.1.as_str(), "git" | "git_and_vv") {
        return Err(RepositoryError::conflict(
            "Git-side project is not a verified Git project.",
        ));
    }
    if paths_collide_or_nest(&private.0, &git.0) {
        return Err(RepositoryError::conflict(
            "Paired project paths must be distinct and non-nested.",
        ));
    }
    let profile_exists = connection
        .query_row(
            "SELECT 1 FROM sync_profiles WHERE id=?1",
            params![pair.sync_profile_id],
            |_| Ok(()),
        )
        .optional()
        .map_err(RepositoryError::database)?
        .is_some();
    if !profile_exists {
        return Err(RepositoryError::not_found("Sync profile was not found."));
    }
    if let Some(identity_id) = &pair.default_git_identity_id {
        let identity_exists = connection
            .query_row(
                "SELECT 1 FROM git_identities WHERE id=?1",
                params![identity_id],
                |_| Ok(()),
            )
            .optional()
            .map_err(RepositoryError::database)?
            .is_some();
        if !identity_exists {
            return Err(RepositoryError::not_found(
                "Default Git identity was not found.",
            ));
        }
    }
    Ok(())
}

fn load_pair_project(
    connection: &Connection,
    project_id: &str,
) -> RepositoryResult<Option<(String, String, String)>> {
    connection
        .query_row(
            "SELECT p.path_key, p.kind, w.root_type
         FROM projects p JOIN workspace_roots w ON w.id=p.workspace_root_id WHERE p.id=?1",
            params![project_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(RepositoryError::database)
}

fn paths_collide_or_nest(left: &str, right: &str) -> bool {
    let normalize = |value: &str| {
        let normalized = value.replace('\\', "/").trim_end_matches('/').to_owned();
        if cfg!(windows) {
            normalized.to_lowercase()
        } else {
            normalized
        }
    };
    let left = normalize(left);
    let right = normalize(right);
    left == right
        || left.starts_with(&format!("{right}/"))
        || right.starts_with(&format!("{left}/"))
}

fn insert_sync_profile_with_audit(
    tx: &rusqlite::Transaction<'_>,
    profile: &SyncProfile,
) -> RepositoryResult<()> {
    write_sync_profile_insert(tx, profile)?;
    insert_lightweight_audit(
        tx,
        "sync_profile.created",
        "Sync profile created.",
        serde_json::json!({"profileId": profile.id, "version": profile.version}),
        &profile.updated_at,
    )
}

fn validate_sync_profile(profile: &SyncProfile) -> RepositoryResult<()> {
    validate_non_empty(&profile.id, "Sync profile ID must not be empty.")?;
    validate_non_empty(&profile.name, "Sync profile name must not be empty.")?;
    if profile.version == 0 {
        return Err(RepositoryError::invalid(
            "Sync profile version must be positive.",
        ));
    }
    if profile.delete_policy != "never" {
        return Err(RepositoryError::invalid(
            "MVP sync profiles require delete policy 'never'.",
        ));
    }
    for rule in profile
        .include_rules
        .iter()
        .chain(&profile.exclude_rules)
        .chain(&profile.sensitive_rules)
        .chain(&profile.required_rules)
        .chain(&profile.preserved_rules)
        .chain(&profile.forbidden_rules)
    {
        validate_profile_rule(rule)?;
    }
    crate::services::transform_workflow::validate_controlled_command_ids(&profile.pre_hooks)
        .map_err(|_| {
            RepositoryError::invalid("Hooks must reference known controlled command IDs.")
        })?;
    crate::services::transform_workflow::validate_controlled_command_ids(&profile.post_hooks)
        .map_err(|_| {
            RepositoryError::invalid("Hooks must reference known controlled command IDs.")
        })?;
    validate_utc_timestamp(&profile.created_at)?;
    validate_utc_timestamp(&profile.updated_at)
}

fn validate_profile_rule(rule: &str) -> RepositoryResult<()> {
    let normalized = rule.replace('\\', "/");
    if rule.trim().is_empty()
        || normalized.starts_with('/')
        || normalized.contains("../")
        || normalized == ".."
        || normalized.contains(':')
        || normalized.contains('\0')
        || normalized.len() > 512
    {
        return Err(RepositoryError::invalid(
            "Sync profile rules must be safe portable relative globs.",
        ));
    }
    Ok(())
}

fn insert_lightweight_audit(
    connection: &Connection,
    event_type: &str,
    summary: &str,
    details: serde_json::Value,
    created_at: &str,
) -> RepositoryResult<()> {
    let details = serde_json::to_string(&redact_json_for_storage(&details))
        .map_err(RepositoryError::database)?;
    connection
        .execute(
            "INSERT INTO audit_entries(id, task_id, event_type, summary, details_json, created_at)
         VALUES (?1, NULL, ?2, ?3, ?4, ?5)",
            params![
                Uuid::new_v4().to_string(),
                event_type,
                redact_for_storage(summary),
                details,
                created_at
            ],
        )
        .map(|_| ())
        .map_err(RepositoryError::database)
}

fn workspace_root_select() -> &'static str {
    "SELECT id, path, path_key, display_name, root_type, platform, scan_depth,
            follow_symlinks, exclude_patterns_json, enabled, last_scanned_at,
            created_at, updated_at
     FROM workspace_roots"
}

fn workspace_root_from_row(row: &Row<'_>) -> rusqlite::Result<WorkspaceRoot> {
    let excludes: String = row.get(8)?;
    Ok(WorkspaceRoot {
        id: row.get(0)?,
        path: row.get(1)?,
        path_key: row.get(2)?,
        display_name: row.get(3)?,
        root_type: row.get(4)?,
        platform: row.get(5)?,
        scan_depth: row.get(6)?,
        follow_symlinks: row.get(7)?,
        exclude_patterns: parse_json(8, &excludes)?,
        enabled: row.get(9)?,
        last_scanned_at: row.get::<_, Option<i64>>(10)?.map(|value| value as u64),
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn validate_workspace_root(root: &WorkspaceRoot) -> RepositoryResult<()> {
    validate_non_empty(&root.id, "Workspace root ID must not be empty.")?;
    validate_non_empty(&root.path, "Workspace root path must not be empty.")?;
    validate_non_empty(&root.path_key, "Workspace root path key must not be empty.")?;
    validate_non_empty(&root.display_name, "Workspace root name must not be empty.")?;
    if !matches!(
        root.root_type.as_str(),
        "private" | "git" | "snapshot" | "archive"
    ) {
        return Err(RepositoryError::invalid(
            "Workspace root type is not supported.",
        ));
    }
    if !matches!(
        root.platform.as_str(),
        "windows" | "macos" | "linux" | "other"
    ) {
        return Err(RepositoryError::invalid(
            "Workspace platform is not supported.",
        ));
    }
    if !(1..=12).contains(&root.scan_depth) {
        return Err(RepositoryError::invalid(
            "Workspace scan depth must be between 1 and 12.",
        ));
    }
    if root
        .exclude_patterns
        .iter()
        .any(|pattern| pattern.trim().is_empty() || pattern.contains('\0'))
    {
        return Err(RepositoryError::invalid(
            "Workspace exclude patterns are invalid.",
        ));
    }
    validate_utc_timestamp(&root.created_at)?;
    validate_utc_timestamp(&root.updated_at)
}

fn rebase_workspace_project_paths(
    transaction: &rusqlite::Transaction<'_>,
    workspace_root_id: &str,
    previous_root: &Path,
    new_root: &Path,
    updated_at: &str,
) -> RepositoryResult<()> {
    let projects = {
        let mut statement = transaction
            .prepare("SELECT id, path FROM projects WHERE workspace_root_id = ?1")
            .map_err(RepositoryError::database)?;
        let rows = statement
            .query_map(params![workspace_root_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        rows
    };

    for (id, path) in projects {
        let path = Path::new(&path);
        let Ok(relative) = path.strip_prefix(previous_root) else {
            continue;
        };
        let rebased = new_root.join(relative);
        let display_path = rebased.to_string_lossy().into_owned();
        let path_key = normalized_path_key(&rebased);
        let conflicting_id = transaction
            .query_row(
                "SELECT id FROM projects WHERE workspace_root_id = ?1 AND path_key = ?2",
                params![workspace_root_id, path_key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(RepositoryError::database)?;
        if conflicting_id.as_deref().is_some_and(|other| other != id) {
            // A root can be changed back to an earlier location whose missing
            // historical rows are still retained for foreign keys. Let the
            // next scan revive that destination row rather than violating the
            // scoped unique path index while rebasing the newer row.
            continue;
        }
        let missing = !rebased.exists();
        transaction
            .execute(
                "UPDATE projects SET path = ?2, path_key = ?3, missing = ?4,
                    updated_at = ?5 WHERE id = ?1",
                params![id, display_path, path_key, missing, updated_at],
            )
            .map_err(RepositoryError::database)?;
    }
    Ok(())
}

fn normalized_path_key(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

fn project_select() -> &'static str {
    "SELECT id, workspace_root_id, name, path, path_key, kind, labels_json,
            favorite, missing, hidden, manually_configured, scan_path_key,
            last_modified_at, last_indexed_at, size_bytes, git_status_json,
            vv_status_json, remote_status_json, created_at, updated_at
     FROM projects"
}

fn project_from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    let labels_json: String = row.get(6)?;
    let size_bytes = row.get::<_, Option<i64>>(14)?.map(|value| value as u64);
    Ok(Project {
        id: row.get(0)?,
        workspace_root_id: row.get(1)?,
        name: row.get(2)?,
        path: row.get(3)?,
        path_key: row.get(4)?,
        kind: row.get(5)?,
        labels: parse_json(6, &labels_json)?,
        favorite: row.get(7)?,
        missing: row.get(8)?,
        hidden: row.get(9)?,
        manually_configured: row.get(10)?,
        scan_path_key: row.get(11)?,
        last_modified_at: row.get(12)?,
        last_indexed_at: row.get(13)?,
        size_bytes,
        git_status: parse_optional_json(row, 15)?,
        vv_status: parse_optional_json(row, 16)?,
        remote_status: parse_optional_json(row, 17)?,
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

fn parse_optional_json(
    row: &Row<'_>,
    column: usize,
) -> rusqlite::Result<Option<serde_json::Value>> {
    row.get::<_, Option<String>>(column)?
        .map(|value| parse_json(column, &value))
        .transpose()
}

fn optional_json(value: &Option<serde_json::Value>) -> RepositoryResult<Option<String>> {
    value
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(RepositoryError::database)
}

fn validate_project(project: &Project) -> RepositoryResult<()> {
    validate_non_empty(&project.id, "Project ID must not be empty.")?;
    validate_non_empty(
        &project.workspace_root_id,
        "Workspace root ID must not be empty.",
    )?;
    validate_non_empty(&project.name, "Project name must not be empty.")?;
    validate_non_empty(&project.path, "Project path must not be empty.")?;
    validate_non_empty(&project.path_key, "Project path key must not be empty.")?;
    validate_non_empty(
        &project.scan_path_key,
        "Project scan path key must not be empty.",
    )?;
    validate_kind(&project.kind)?;
    validate_optional_utc_timestamp(project.last_modified_at.as_deref())?;
    validate_optional_utc_timestamp(project.last_indexed_at.as_deref())?;
    validate_utc_timestamp(&project.created_at)?;
    validate_utc_timestamp(&project.updated_at)
}

fn validate_index_entry(entry: &ProjectIndexEntry, root_id: &str) -> RepositoryResult<()> {
    validate_non_empty(&entry.id, "Project ID must not be empty.")?;
    if entry.workspace_root_id != root_id {
        return Err(RepositoryError::invalid(
            "Indexed project workspace root IDs must match the refreshed root.",
        ));
    }
    validate_non_empty(&entry.name, "Project name must not be empty.")?;
    validate_non_empty(&entry.path, "Project path must not be empty.")?;
    validate_non_empty(&entry.path_key, "Project path key must not be empty.")?;
    validate_kind(&entry.kind)?;
    validate_optional_utc_timestamp(entry.last_modified_at.as_deref())
}

fn validate_kind(kind: &str) -> RepositoryResult<()> {
    if matches!(kind, "plain" | "git" | "vv" | "git_and_vv") {
        Ok(())
    } else {
        Err(RepositoryError::invalid("Project kind is not supported."))
    }
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn validate_non_empty(value: &str, message: &'static str) -> RepositoryResult<()> {
    if value.trim().is_empty() {
        Err(RepositoryError::invalid(message))
    } else {
        Ok(())
    }
}

fn validate_optional_utc_timestamp(value: Option<&str>) -> RepositoryResult<()> {
    value.map_or(Ok(()), validate_utc_timestamp)
}

/// Repository timestamps use the canonical UTC RFC3339 form ending in `Z`.
fn validate_utc_timestamp(value: &str) -> RepositoryResult<()> {
    let bytes = value.as_bytes();
    let separators_are_valid = bytes.len() >= 20
        && bytes.get(4) == Some(&b'-')
        && bytes.get(7) == Some(&b'-')
        && bytes.get(10) == Some(&b'T')
        && bytes.get(13) == Some(&b':')
        && bytes.get(16) == Some(&b':')
        && bytes.last() == Some(&b'Z');
    let numeric_fields_are_valid = bytes
        .iter()
        .enumerate()
        .filter(|(index, _)| matches!(index, 0..=3 | 5..=6 | 8..=9 | 11..=12 | 14..=15 | 17..=18))
        .all(|(_, byte)| byte.is_ascii_digit());
    let fraction_is_valid = bytes.len() == 20
        || (bytes.len() > 21
            && bytes.get(19) == Some(&b'.')
            && bytes[20..bytes.len() - 1].iter().all(u8::is_ascii_digit));

    if separators_are_valid && numeric_fields_are_valid && fraction_is_valid {
        Ok(())
    } else {
        Err(RepositoryError::invalid(
            "Timestamps must use UTC RFC3339 format.",
        ))
    }
}

fn validate_git_identity(identity: &GitIdentity) -> RepositoryResult<()> {
    for (value, message) in [
        (&identity.id, "Git identity ID must not be empty."),
        (&identity.name, "Git identity name must not be empty."),
        (
            &identity.provider,
            "Git identity provider must not be empty.",
        ),
        (&identity.host, "Git identity host must not be empty."),
    ] {
        validate_non_empty(value, message)?;
    }
    validate_utc_timestamp(&identity.created_at)?;
    validate_utc_timestamp(&identity.updated_at)?;
    if identity
        .credential_reference
        .as_deref()
        .is_some_and(looks_like_secret_value)
        || identity
            .signing_key_reference
            .as_deref()
            .is_some_and(looks_like_secret_value)
    {
        return Err(RepositoryError::invalid(
            "Credential fields must contain opaque references only.",
        ));
    }
    if identity.auth_method != GitAuthMethod::TokenReference
        && identity.credential_reference.is_some()
    {
        return Err(RepositoryError::invalid(
            "Only token-reference authentication accepts a credential reference.",
        ));
    }
    Ok(())
}

fn validate_remote_binding(binding: &RemoteBinding) -> RepositoryResult<()> {
    validate_non_empty(&binding.id, "Remote binding ID must not be empty.")?;
    validate_non_empty(
        &binding.project_id,
        "Remote binding project ID must not be empty.",
    )?;
    validate_non_empty(&binding.name, "Remote binding name must not be empty.")?;
    validate_utc_timestamp(&binding.created_at)?;
    validate_utc_timestamp(&binding.updated_at)?;
    validate_optional_utc_timestamp(binding.last_fetch_at.as_deref())?;
    validate_optional_utc_timestamp(binding.last_push_at.as_deref())?;
    if binding.url.contains("://")
        && binding.url.split_once("://").is_some_and(|(_, rest)| {
            rest.split(['/', '?', '#'])
                .next()
                .is_some_and(|authority| authority.contains('@'))
        })
    {
        return Err(RepositoryError::invalid(
            "Remote URL must not contain embedded credentials.",
        ));
    }
    Ok(())
}

fn looks_like_secret_value(value: &str) -> bool {
    value.contains("-----BEGIN")
        || value.contains("://")
        || value.to_ascii_lowercase().starts_with("bearer ")
        || ["ghp_", "github_pat_", "glpat-"]
            .iter()
            .any(|prefix| value.starts_with(prefix))
}

fn git_identity_from_row(row: &Row<'_>) -> rusqlite::Result<GitIdentity> {
    let auth_method: String = row.get(6)?;
    let signing_method: String = row.get(11)?;
    Ok(GitIdentity {
        id: row.get(0)?,
        name: row.get(1)?,
        provider: row.get(2)?,
        host: row.get(3)?,
        username: row.get(4)?,
        email: row.get(5)?,
        auth_method: GitAuthMethod::from_str(&auth_method)
            .map_err(|_| invalid_enum(6, "auth method"))?,
        credential_reference: row.get(7)?,
        ssh_host_alias: row.get(8)?,
        commit_author_name: row.get(9)?,
        commit_author_email: row.get(10)?,
        signing_method: SigningMethod::from_str(&signing_method)
            .map_err(|_| invalid_enum(11, "signing method"))?,
        signing_key_reference: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

fn remote_binding_from_row(row: &Row<'_>) -> rusqlite::Result<RemoteBinding> {
    Ok(RemoteBinding {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        provider: row.get(3)?,
        url: row.get(4)?,
        branch: row.get(5)?,
        git_identity_id: row.get(6)?,
        is_default: row.get(7)?,
        last_fetch_at: row.get(8)?,
        last_push_at: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn invalid_enum(column: usize, name: &'static str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        Type::Text,
        std::io::Error::new(std::io::ErrorKind::InvalidData, format!("unknown {name}")).into(),
    )
}

fn setting_from_row(row: &Row<'_>) -> rusqlite::Result<AppSetting> {
    let value_json: String = row.get(1)?;
    Ok(AppSetting {
        key: row.get(0)?,
        value: parse_json(1, &value_json)?,
        updated_at: row.get(2)?,
    })
}

fn tool_from_row(row: &Row<'_>) -> rusqlite::Result<ToolInstallation> {
    let capabilities_json: String = row.get(5)?;
    let health_status: String = row.get(6)?;
    Ok(ToolInstallation {
        id: row.get(0)?,
        tool_name: row.get(1)?,
        executable_path: row.get(2)?,
        version: row.get(3)?,
        protocol_version: row.get(4)?,
        capabilities: parse_json(5, &capabilities_json)?,
        health_status: ToolHealthStatus::from_str(&health_status).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                Type::Text,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "unknown tool health status",
                )
                .into(),
            )
        })?,
        last_checked_at: row.get(7)?,
    })
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    let status: String = row.get(4)?;
    Ok(Task {
        id: row.get(0)?,
        request_id: row.get(1)?,
        task_type: row.get(2)?,
        project_id: row.get(3)?,
        status: TaskStatus::from_str(&status).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                Type::Text,
                std::io::Error::new(std::io::ErrorKind::InvalidData, "unknown task status").into(),
            )
        })?,
        risk_level: row.get(5)?,
        progress: row.get(6)?,
        command_preview: row.get(7)?,
        created_at: row.get(8)?,
        started_at: row.get(9)?,
        finished_at: row.get(10)?,
        error_code: row.get(11)?,
    })
}

fn parse_json<T: serde::de::DeserializeOwned>(column: usize, value: &str) -> rusqlite::Result<T> {
    serde_json::from_str(value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
    })
}
