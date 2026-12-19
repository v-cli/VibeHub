//! Persistence interfaces and SQLite repositories.
//!
//! SQLite stores a local index only. No token, password, private key, or raw
//! process output belongs in these models. All persisted timestamps use UTC
//! RFC3339 text so values remain portable and lexically sortable.

mod error;
pub mod migrations;
mod models;
mod redaction;
mod sqlite;
mod traits;

pub use error::{RepositoryError, RepositoryResult};
pub use migrations::{MigrationPlan, LATEST_SCHEMA_VERSION};
pub use models::{
    AppSetting, AuditEntry, AuditPage, AuditQuery, GitAuthMethod, GitIdentity, Project,
    ProjectIndexEntry, ProjectIndexStats, ProjectMetadataUpdate, ProjectPage, ProjectPair,
    ProjectQuery, ProjectSort, RemoteBinding, RemoveProjectPairPreview, SigningMethod,
    StoredManifestEntry, StoredSyncManifest, SyncDirection, SyncProfile, Task, TaskStatus,
    TaskTransition, ToolHealthStatus, ToolInstallation, WorkspaceRoot,
};
pub use redaction::{redact_for_storage, redact_json_for_storage};
pub use sqlite::SqliteRepository;
pub(crate) use sqlite::{
    HubCreateSnapshot, HubEditSnapshot, HubUnlinkSnapshot, RegistrationConflict,
};
pub use traits::{
    GitIdentityRepository, PairingRepository, ProjectRepository, RemoteBindingRepository,
    SettingsRepository, SyncManifestRepository, TaskRepository, ToolInstallationRepository,
    WorkspaceRootRepository,
};

#[cfg(test)]
mod migration_rehearsal;
#[cfg(test)]
mod tests;
