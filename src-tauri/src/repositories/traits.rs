use super::error::RepositoryResult;
use super::models::{
    AppSetting, AuditEntry, AuditPage, AuditQuery, GitIdentity, Project, ProjectIndexEntry,
    ProjectIndexStats, ProjectMetadataUpdate, ProjectPage, ProjectPair, ProjectQuery,
    RemoteBinding, RemoveProjectPairPreview, StoredSyncManifest, SyncProfile, Task, TaskTransition,
    ToolInstallation, WorkspaceRoot,
};

pub trait SettingsRepository: Send + Sync {
    fn upsert_setting(&self, setting: &AppSetting) -> RepositoryResult<()>;
    fn get_setting(&self, key: &str) -> RepositoryResult<Option<AppSetting>>;
    fn list_settings(&self) -> RepositoryResult<Vec<AppSetting>>;
    fn delete_setting(&self, key: &str) -> RepositoryResult<bool>;
}

pub trait ToolInstallationRepository: Send + Sync {
    fn upsert_tool(&self, tool: &ToolInstallation) -> RepositoryResult<()>;
    fn get_tool(&self, id: &str) -> RepositoryResult<Option<ToolInstallation>>;
    fn list_tools(&self) -> RepositoryResult<Vec<ToolInstallation>>;
    fn delete_tool(&self, id: &str) -> RepositoryResult<bool>;
}

pub trait WorkspaceRootRepository: Send + Sync {
    fn create_workspace_root(&self, root: &WorkspaceRoot) -> RepositoryResult<()>;
    fn get_workspace_root(&self, id: &str) -> RepositoryResult<Option<WorkspaceRoot>>;
    fn list_workspace_roots(&self) -> RepositoryResult<Vec<WorkspaceRoot>>;
    fn update_workspace_root(&self, root: &WorkspaceRoot) -> RepositoryResult<()>;
    fn count_projects_for_workspace_root(&self, id: &str) -> RepositoryResult<u64>;
    fn delete_workspace_root(&self, id: &str) -> RepositoryResult<bool>;
    fn set_workspace_last_scanned_at(
        &self,
        id: &str,
        last_scanned_at: u64,
        updated_at: &str,
    ) -> RepositoryResult<bool>;
}

pub trait ProjectRepository: Send + Sync {
    fn create_project(&self, project: &Project) -> RepositoryResult<()>;
    fn get_project(&self, id: &str) -> RepositoryResult<Option<Project>>;
    fn list_projects(&self, query: &ProjectQuery) -> RepositoryResult<ProjectPage>;
    fn update_project_metadata(
        &self,
        id: &str,
        update: &ProjectMetadataUpdate,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>>;
    fn delete_project(&self, id: &str) -> RepositoryResult<bool>;
    fn update_project_configuration(
        &self,
        id: &str,
        name: &str,
        path: &str,
        path_key: &str,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>>;
    fn update_project_kind(
        &self,
        id: &str,
        kind: &str,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>>;
    fn set_project_hidden(
        &self,
        id: &str,
        hidden: bool,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>>;
    fn relocate_project(
        &self,
        id: &str,
        workspace_root_id: &str,
        path: &str,
        path_key: &str,
        missing: bool,
        updated_at: &str,
    ) -> RepositoryResult<Option<Project>>;

    /// Atomically applies one complete scan. Entries not present in the scan
    /// become missing instead of being deleted, preserving pair/history FKs.
    fn apply_project_index(
        &self,
        workspace_root_id: &str,
        entries: &[ProjectIndexEntry],
        indexed_at: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> RepositoryResult<ProjectIndexStats>;
}

pub trait PairingRepository: Send + Sync {
    fn create_project_pair(&self, pair: &ProjectPair) -> RepositoryResult<()>;
    fn update_project_pair(&self, pair: &ProjectPair) -> RepositoryResult<()>;
    fn get_project_pair(&self, id: &str) -> RepositoryResult<Option<ProjectPair>>;
    fn list_project_pairs(&self) -> RepositoryResult<Vec<ProjectPair>>;
    fn preview_remove_project_pair(
        &self,
        id: &str,
    ) -> RepositoryResult<Option<RemoveProjectPairPreview>>;
    fn remove_project_pair(&self, id: &str) -> RepositoryResult<bool>;

    fn create_sync_profile(&self, profile: &SyncProfile) -> RepositoryResult<()>;
    /// Updates a profile and atomically increments its stored version. The
    /// caller's version must match the current version (optimistic locking).
    fn update_sync_profile(&self, profile: &SyncProfile) -> RepositoryResult<SyncProfile>;
    fn get_sync_profile(&self, id: &str) -> RepositoryResult<Option<SyncProfile>>;
    fn list_sync_profiles(&self) -> RepositoryResult<Vec<SyncProfile>>;
    fn remove_sync_profile(&self, id: &str) -> RepositoryResult<bool>;
    fn count_project_pairs_for_identity(&self, id: &str) -> RepositoryResult<u64>;
}

pub trait SyncManifestRepository: Send + Sync {
    fn get_sync_manifest(&self, pair_id: &str) -> RepositoryResult<Option<StoredSyncManifest>>;
    /// Replaces the manifest header and entries in one transaction. The caller
    /// supplies the next monotonic version after a successful sync.
    fn save_sync_manifest(&self, manifest: &StoredSyncManifest) -> RepositoryResult<()>;
    /// Atomically compares the complete original state and saves its successor.
    /// False means conflict; implementations must not emulate this with separate calls.
    fn compare_and_save_sync_manifest(
        &self,
        expected: Option<&StoredSyncManifest>,
        manifest: &StoredSyncManifest,
    ) -> RepositoryResult<bool>;
}

pub trait GitIdentityRepository: Send + Sync {
    fn create_git_identity(&self, identity: &GitIdentity) -> RepositoryResult<()>;
    fn update_git_identity(&self, identity: &GitIdentity) -> RepositoryResult<()>;
    fn get_git_identity(&self, id: &str) -> RepositoryResult<Option<GitIdentity>>;
    fn list_git_identities(&self) -> RepositoryResult<Vec<GitIdentity>>;
    fn delete_git_identity(&self, id: &str) -> RepositoryResult<bool>;
    fn count_remote_bindings_for_identity(&self, id: &str) -> RepositoryResult<u64>;
}

pub trait RemoteBindingRepository: Send + Sync {
    fn upsert_remote_binding(&self, binding: &RemoteBinding) -> RepositoryResult<()>;
    fn list_remote_bindings(
        &self,
        project_id: Option<&str>,
    ) -> RepositoryResult<Vec<RemoteBinding>>;
    fn delete_remote_binding(&self, id: &str) -> RepositoryResult<bool>;
}

pub trait TaskRepository: Send + Sync {
    fn create_task(&self, task: &Task) -> RepositoryResult<()>;
    fn get_task(&self, id: &str) -> RepositoryResult<Option<Task>>;
    fn list_tasks(&self) -> RepositoryResult<Vec<Task>>;
    fn list_audit_entries(&self, query: &AuditQuery) -> RepositoryResult<AuditPage>;
    fn delete_task(&self, id: &str) -> RepositoryResult<bool>;

    /// Atomically changes task state and appends its already-structured audit
    /// record, preventing state/audit divergence.
    fn transition_with_audit(
        &self,
        transition: &TaskTransition,
        audit: &AuditEntry,
    ) -> RepositoryResult<()>;
}
