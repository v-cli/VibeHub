use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRootType {
    Private,
    Git,
    Snapshot,
    Archive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspacePlatform {
    Windows,
    Macos,
    Linux,
    Other,
}

impl WorkspacePlatform {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRoot {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub root_type: WorkspaceRootType,
    /// User-facing path. It is never used directly for containment decisions.
    pub path: PathBuf,
    pub platform: WorkspacePlatform,
    pub scan_depth: usize,
    pub follow_symlinks: bool,
    pub exclude_patterns: Vec<String>,
    pub enabled: bool,
    pub last_scanned_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    Plain,
    Git,
    Vv,
    GitAndVv,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceWarning {
    pub code: String,
    pub message: String,
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredProject {
    pub id: Option<String>,
    pub workspace_root_id: String,
    pub name: String,
    /// Original display path, which may differ from its canonical comparison path.
    pub path: PathBuf,
    pub kind: ProjectKind,
    pub last_modified_at: Option<u64>,
    pub warnings: Vec<WorkspaceWarning>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScanStats {
    pub directories: u64,
    pub candidate_projects: u64,
    pub skipped: u64,
    pub warnings: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScanProgress {
    pub directories: u64,
    pub candidate_projects: u64,
    pub skipped: u64,
    pub warnings: u64,
    pub current_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScanResult {
    pub projects: Vec<DiscoveredProject>,
    pub warnings: Vec<WorkspaceWarning>,
    pub stats: WorkspaceScanStats,
    pub cancelled: bool,
}
