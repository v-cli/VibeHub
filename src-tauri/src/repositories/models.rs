use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// Persisted application setting. `value` is encoded as JSON in SQLite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSetting {
    pub key: String,
    pub value: Value,
    pub updated_at: String,
}

/// A discovered local CLI installation. Paths are data supplied by discovery,
/// never compiled-in platform paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolInstallation {
    pub id: String,
    pub tool_name: String,
    pub executable_path: String,
    pub version: Option<String>,
    pub protocol_version: Option<String>,
    pub capabilities: Vec<String>,
    pub health_status: ToolHealthStatus,
    pub last_checked_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolHealthStatus {
    Unknown,
    Healthy,
    Missing,
    Untrusted,
    Legacy,
    Incompatible,
    Error,
}

impl fmt::Display for ToolHealthStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unknown => "unknown",
            Self::Healthy => "healthy",
            Self::Missing => "missing",
            Self::Untrusted => "untrusted",
            Self::Legacy => "legacy",
            Self::Incompatible => "incompatible",
            Self::Error => "error",
        })
    }
}

impl FromStr for ToolHealthStatus {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "unknown" => Ok(Self::Unknown),
            "healthy" => Ok(Self::Healthy),
            "missing" => Ok(Self::Missing),
            "untrusted" => Ok(Self::Untrusted),
            "legacy" => Ok(Self::Legacy),
            "incompatible" => Ok(Self::Incompatible),
            "error" => Ok(Self::Error),
            _ => Err(()),
        }
    }
}

/// Persisted task summary. Timestamps are UTC RFC3339 strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub request_id: String,
    pub task_type: String,
    pub project_id: Option<String>,
    pub status: TaskStatus,
    pub risk_level: String,
    pub progress: f64,
    /// A display-only value. Repository writes always redact known secret forms.
    pub command_preview: String,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    WaitingConfirmation,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Queued,
                Self::Running | Self::WaitingConfirmation | Self::Cancelled
            ) | (
                Self::Running,
                Self::WaitingConfirmation | Self::Succeeded | Self::Failed | Self::Cancelled
            ) | (
                Self::WaitingConfirmation,
                Self::Running | Self::Failed | Self::Cancelled
            )
        )
    }
}

impl fmt::Display for TaskStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::WaitingConfirmation => "waiting_confirmation",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        })
    }
}

impl FromStr for TaskStatus {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "waiting_confirmation" => Ok(Self::WaitingConfirmation),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(()),
        }
    }
}

/// Validated state change persisted together with an audit entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskTransition {
    pub task_id: String,
    pub next_status: TaskStatus,
    pub progress: f64,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
}

/// Redacted audit record written in the same transaction as a task transition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: String,
    pub task_id: Option<String>,
    pub event_type: String,
    pub summary: String,
    pub details: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AuditQuery {
    pub task_id: Option<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuditPage {
    pub entries: Vec<AuditEntry>,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRoot {
    pub id: String,
    pub path: String,
    pub path_key: String,
    pub display_name: String,
    pub root_type: String,
    pub platform: String,
    pub scan_depth: u8,
    pub follow_symlinks: bool,
    pub exclude_patterns: Vec<String>,
    pub enabled: bool,
    pub last_scanned_at: Option<u64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub workspace_root_id: String,
    pub name: String,
    /// Display path retained exactly as resolved by the workspace layer.
    pub path: String,
    /// Stable, platform-normalized comparison key scoped to a root.
    pub path_key: String,
    pub kind: String,
    pub labels: Vec<String>,
    pub favorite: bool,
    pub missing: bool,
    /// Hidden projects remain persisted and matched by future scans.
    pub hidden: bool,
    /// User-edited/imported projects keep their name and selected path on refresh.
    pub manually_configured: bool,
    /// Original scanner identity, independent from a user-selected child path.
    pub scan_path_key: String,
    pub last_modified_at: Option<String>,
    pub last_indexed_at: Option<String>,
    pub size_bytes: Option<u64>,
    pub git_status: Option<Value>,
    pub vv_status: Option<Value>,
    pub remote_status: Option<Value>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMetadataUpdate {
    pub name: Option<String>,
    pub labels: Option<Vec<String>>,
    pub favorite: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSort {
    Name,
    Path,
    LastModified,
    LastIndexed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectQuery {
    pub search: Option<String>,
    pub workspace_root_id: Option<String>,
    pub kind: Option<String>,
    pub label: Option<String>,
    pub favorite: Option<bool>,
    pub hidden: Option<bool>,
    pub missing: Option<bool>,
    pub sort: ProjectSort,
    pub descending: bool,
    pub offset: u64,
    pub limit: u64,
}

impl Default for ProjectQuery {
    fn default() -> Self {
        Self {
            search: None,
            workspace_root_id: None,
            kind: None,
            label: None,
            favorite: None,
            hidden: Some(false),
            missing: None,
            sort: ProjectSort::Name,
            descending: false,
            offset: 0,
            limit: 50,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPage {
    pub items: Vec<Project>,
    pub total: u64,
    pub offset: u64,
    pub limit: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectIndexEntry {
    pub id: String,
    pub workspace_root_id: String,
    pub name: String,
    pub path: String,
    pub path_key: String,
    pub kind: String,
    pub last_modified_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectIndexStats {
    pub new: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub missing: u64,
    pub errors: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncDirection {
    PrivateToGit,
    Bidirectional,
}

impl fmt::Display for SyncDirection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::PrivateToGit => "private_to_git",
            Self::Bidirectional => "bidirectional",
        })
    }
}

impl FromStr for SyncDirection {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "private_to_git" => Ok(Self::PrivateToGit),
            "bidirectional" => Ok(Self::Bidirectional),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPair {
    pub id: String,
    pub name: String,
    pub private_project_id: String,
    /// Optional logical source inside the private project. This is a portable,
    /// slash-separated relative path, never an absolute machine-specific path.
    pub source_subpath: Option<String>,
    pub git_project_id: String,
    pub sync_direction: SyncDirection,
    pub sync_profile_id: String,
    pub default_git_identity_id: Option<String>,
    pub auto_snapshot_before_sync: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProfile {
    pub id: String,
    pub name: String,
    pub include_rules: Vec<String>,
    pub exclude_rules: Vec<String>,
    pub sensitive_rules: Vec<String>,
    pub required_rules: Vec<String>,
    pub preserved_rules: Vec<String>,
    pub forbidden_rules: Vec<String>,
    pub delete_policy: String,
    pub symlink_policy: String,
    pub line_ending_policy: String,
    pub permission_policy: String,
    /// Controlled command IDs resolved by the command registry, never shell text.
    pub pre_hooks: Vec<String>,
    pub post_hooks: Vec<String>,
    pub version: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredManifestEntry {
    pub relative_path: String,
    pub size: Option<u64>,
    pub mtime_ms: Option<u64>,
    pub content_hash: Option<String>,
    pub source_hash: Option<String>,
    pub target_hash: Option<String>,
    pub last_synced_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSyncManifest {
    pub pair_id: String,
    pub version: u64,
    pub source_version_hash: String,
    pub target_version_hash: String,
    pub profile_version_hash: String,
    pub identity_version_hash: String,
    pub last_synced_at: String,
    pub created_at: String,
    pub entries: BTreeMap<String, StoredManifestEntry>,
}

impl ProjectPair {
    pub fn mvp(
        id: impl Into<String>,
        name: impl Into<String>,
        private_project_id: impl Into<String>,
        git_project_id: impl Into<String>,
        sync_profile_id: impl Into<String>,
        timestamp: impl Into<String>,
    ) -> Self {
        let timestamp = timestamp.into();
        Self {
            id: id.into(),
            name: name.into(),
            private_project_id: private_project_id.into(),
            source_subpath: None,
            git_project_id: git_project_id.into(),
            sync_direction: SyncDirection::PrivateToGit,
            sync_profile_id: sync_profile_id.into(),
            default_git_identity_id: None,
            auto_snapshot_before_sync: true,
            created_at: timestamp.clone(),
            updated_at: timestamp,
        }
    }
}

impl SyncProfile {
    pub fn mvp(
        id: impl Into<String>,
        name: impl Into<String>,
        timestamp: impl Into<String>,
    ) -> Self {
        let timestamp = timestamp.into();
        Self {
            id: id.into(),
            name: name.into(),
            include_rules: Vec::new(),
            exclude_rules: Vec::new(),
            sensitive_rules: vec![
                ".env".to_owned(),
                ".env.*".to_owned(),
                "*.pem".to_owned(),
                "*.key".to_owned(),
                "id_rsa".to_owned(),
                "id_ed25519".to_owned(),
            ],
            required_rules: Vec::new(),
            preserved_rules: Vec::new(),
            forbidden_rules: Vec::new(),
            delete_policy: "never".to_owned(),
            symlink_policy: "skip".to_owned(),
            line_ending_policy: "preserve".to_owned(),
            permission_policy: "preserve".to_owned(),
            pre_hooks: Vec::new(),
            post_hooks: Vec::new(),
            version: 1,
            created_at: timestamp.clone(),
            updated_at: timestamp,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveProjectPairPreview {
    pub pair_id: String,
    pub pair_name: String,
    pub private_project_id: String,
    pub git_project_id: String,
    pub sync_profile_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitAuthMethod {
    Ssh,
    HttpsHelper,
    TokenReference,
}

impl fmt::Display for GitAuthMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Ssh => "ssh",
            Self::HttpsHelper => "https_helper",
            Self::TokenReference => "token_reference",
        })
    }
}

impl FromStr for GitAuthMethod {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ssh" => Ok(Self::Ssh),
            "https_helper" => Ok(Self::HttpsHelper),
            "token_reference" => Ok(Self::TokenReference),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SigningMethod {
    None,
    Ssh,
    Gpg,
}

impl fmt::Display for SigningMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::None => "none",
            Self::Ssh => "ssh",
            Self::Gpg => "gpg",
        })
    }
}

impl FromStr for SigningMethod {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "none" => Ok(Self::None),
            "ssh" => Ok(Self::Ssh),
            "gpg" => Ok(Self::Gpg),
            _ => Err(()),
        }
    }
}

/// Authentication, commit author, and signing identity are intentionally
/// separate. Reference fields are opaque handles, never credential values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitIdentity {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub host: String,
    pub username: Option<String>,
    pub email: Option<String>,
    pub auth_method: GitAuthMethod,
    pub credential_reference: Option<String>,
    pub ssh_host_alias: Option<String>,
    pub commit_author_name: Option<String>,
    pub commit_author_email: Option<String>,
    pub signing_method: SigningMethod,
    pub signing_key_reference: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteBinding {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub provider: String,
    pub url: String,
    pub branch: Option<String>,
    pub git_identity_id: Option<String>,
    pub is_default: bool,
    pub last_fetch_at: Option<String>,
    pub last_push_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
