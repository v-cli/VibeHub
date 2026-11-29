use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::error::ApiWarning;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    Added,
    Modified,
    Deleted,
    Ignored,
    Sensitive,
    Conflict,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeletePolicy {
    Never,
}

impl Default for DeletePolicy {
    fn default() -> Self {
        Self::Never
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMetadataDto {
    pub size: u64,
    pub modified_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    pub file_type: FileTypeDto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileTypeDto {
    File,
    Symlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffItem {
    pub relative_path: String,
    pub kind: DiffKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<FileMetadataDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<FileMetadataDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    pub risk_level: RiskLevel,
    pub selected: bool,
    pub selectable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffStats {
    pub added: u64,
    pub modified: u64,
    pub deleted: u64,
    pub ignored: u64,
    pub sensitive: u64,
    pub conflict: u64,
    pub unchanged: u64,
}

impl DiffStats {
    pub fn record(&mut self, kind: DiffKind) {
        match kind {
            DiffKind::Added => self.added += 1,
            DiffKind::Modified => self.modified += 1,
            DiffKind::Deleted => self.deleted += 1,
            DiffKind::Ignored => self.ignored += 1,
            DiffKind::Sensitive => self.sensitive += 1,
            DiffKind::Conflict => self.conflict += 1,
            DiffKind::Unchanged => self.unchanged += 1,
        }
    }
}

/// Persistable comparison state. Hash fields are optional because the metadata
/// fast path deliberately avoids reading unchanged file bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestEntry {
    pub relative_path: String,
    pub size: Option<u64>,
    pub mtime_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncManifest {
    pub entries: BTreeMap<String, ManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBinding {
    pub pair_id: String,
    pub source_root: String,
    pub target_root: String,
    pub profile_id: String,
    pub git_identity_id: Option<String>,
    pub source_version_hash: String,
    pub target_version_hash: String,
    pub profile_version_hash: String,
    pub identity_version_hash: String,
    pub created_at: String,
    pub expires_at: String,
    pub plan_token: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlan {
    pub delete_policy: DeletePolicy,
    pub items: Vec<DiffItem>,
    pub stats: DiffStats,
    pub warnings: Vec<ApiWarning>,
    pub manifest: SyncManifest,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<PlanBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DiffOptions {
    pub baseline: Option<SyncManifest>,
    pub include_unchanged: bool,
    pub content_scan_limit_bytes: u64,
    pub include_rules: Vec<String>,
    pub exclude_rules: Vec<String>,
    pub sensitive_rules: Vec<String>,
    pub required_rules: Vec<String>,
    pub preserved_rules: Vec<String>,
    pub forbidden_rules: Vec<String>,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            baseline: None,
            include_unchanged: false,
            // Default to EOF; scanner memory is bounded independently of size.
            content_scan_limit_bytes: u64::MAX,
            include_rules: Vec::new(),
            exclude_rules: Vec::new(),
            sensitive_rules: Vec::new(),
            required_rules: Vec::new(),
            preserved_rules: Vec::new(),
            forbidden_rules: Vec::new(),
        }
    }
}
