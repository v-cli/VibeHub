//! Read-only production snapshot catalog for projects indexed by VibeHub.
//!
//! `vv` owns external self-contained ZIPs and a rebuildable `index.json` cache.
//! The GUI resolves lightweight project identity/settings and reads bounded metadata only;
//! it never extracts archives. Missing indexes must be rebuilt with `vv list --rescan`.

use crate::error::{ApiError, ApiWarning, ErrorCode};
use crate::repositories::Project;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotQuery {
    pub project_id: Option<String>,
    pub search: Option<String>,
    pub tag: Option<String>,
    pub created_after: Option<String>,
    pub created_before: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotRecord {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub created_at: String,
    pub file_count: Option<u64>,
    pub total_bytes: Option<u64>,
    pub store_label: String,
    pub store_state: String,
    pub hooks_enabled: bool,
    pub remote_state: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDetail {
    #[serde(flatten)]
    pub record: SnapshotRecord,
}

#[derive(Debug, Deserialize)]
struct SnapshotStoreMetadata {
    project_id: String,
    #[serde(default)]
    snapshots: Vec<SnapshotMetadata>,
}

#[derive(Debug, Clone, Deserialize)]
struct SnapshotMetadata {
    id: String,
    #[serde(default)]
    description: Option<String>,
    timestamp: String,
    file_count: u64,
    total_size_bytes: u64,
    archive_name: String,
}

pub fn list(projects: &[Project], query: &SnapshotQuery) -> (Vec<SnapshotRecord>, Vec<ApiWarning>) {
    let mut records = Vec::new();
    let mut warnings = Vec::new();
    for project in projects.iter().filter(|project| eligible(project, query)) {
        let (dir, store) = match load_store(Path::new(&project.path)) {
            Ok(Some(store)) => store,
            Ok(None) => continue,
            Err(error) => {
                warnings.push(ApiWarning {
                    code: "SNAPSHOT_PROJECT_UNAVAILABLE".to_owned(),
                    message: format!(
                        "Snapshots for project '{}' could not be loaded: {}",
                        project.name, error.message
                    ),
                    details: None,
                });
                continue;
            }
        };
        for snapshot in store.snapshots {
            let record = record(project, &snapshot, &dir);
            if matches_query(&record, query) {
                records.push(record);
            }
        }
    }
    records.sort_by(|left, right| right.created_at.cmp(&left.created_at));
    (records, warnings)
}

pub fn get(project: &Project, snapshot_id: &str) -> Result<SnapshotDetail, ApiError> {
    validate_snapshot_id(snapshot_id)?;
    let (dir, store) = load_store(Path::new(&project.path))?.ok_or_else(|| {
        error(
            ErrorCode::NotFound,
            "The project does not contain VibeVersion snapshot metadata.",
            false,
        )
    })?;
    let snapshot = store
        .snapshots
        .iter()
        .find(|snapshot| snapshot.id == snapshot_id)
        .ok_or_else(|| error(ErrorCode::NotFound, "Snapshot was not found.", false))?;
    Ok(SnapshotDetail {
        record: record(project, snapshot, &dir),
    })
}

fn eligible(project: &Project, query: &SnapshotQuery) -> bool {
    !project.hidden
        && !project.missing
        && query
            .project_id
            .as_deref()
            .is_none_or(|id| id == project.id)
}

fn matches_query(record: &SnapshotRecord, query: &SnapshotQuery) -> bool {
    let search_matches = query.search.as_deref().is_none_or(|search| {
        let search = search.to_lowercase();
        record.id.to_lowercase().contains(&search)
            || record
                .label
                .as_deref()
                .is_some_and(|value| value.to_lowercase().contains(&search))
            || record
                .description
                .as_deref()
                .is_some_and(|value| value.to_lowercase().contains(&search))
            || record
                .tags
                .iter()
                .any(|value| value.to_lowercase().contains(&search))
    });
    search_matches
        && query
            .tag
            .as_deref()
            .is_none_or(|tag| record.tags.iter().any(|value| value == tag))
        && query
            .created_after
            .as_deref()
            .is_none_or(|date| record.created_at.as_str() >= date)
        && query
            .created_before
            .as_deref()
            .is_none_or(|date| record.created_at.as_str() <= date)
}

fn record(project: &Project, snapshot: &SnapshotMetadata, dir: &Path) -> SnapshotRecord {
    let store_state = snapshot_state(dir, snapshot);
    SnapshotRecord {
        id: snapshot.id.clone(),
        project_id: project.id.clone(),
        project_name: project.name.clone(),
        label: snapshot
            .description
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .cloned(),
        description: snapshot.description.clone(),
        tags: Vec::new(),
        created_at: snapshot.timestamp.clone(),
        file_count: Some(snapshot.file_count),
        total_bytes: Some(snapshot.total_size_bytes),
        store_label: "External ZIP archive (not verified)".to_owned(),
        store_state,
        hooks_enabled: false,
        remote_state: remote_state(project),
    }
}

fn snapshot_state(dir: &Path, snapshot: &SnapshotMetadata) -> String {
    if !safe_filename(&snapshot.archive_name) || !snapshot.archive_name.ends_with(".zip") {
        return "damaged".to_owned();
    }
    if fs::symlink_metadata(dir.join(&snapshot.archive_name)).is_ok_and(|m| m.file_type().is_file())
    {
        "available".to_owned()
    } else {
        "missing".to_owned()
    }
}

fn remote_state(project: &Project) -> String {
    project
        .remote_status
        .as_ref()
        .and_then(|value| value.get("state"))
        .and_then(|value| value.as_str())
        .filter(|value| matches!(*value, "synced" | "local_only" | "offline"))
        .unwrap_or("local_only")
        .to_owned()
}

fn load_store(project: &Path) -> Result<Option<(PathBuf, SnapshotStoreMetadata)>, ApiError> {
    let Some((dir, project_id)) = archive_store(project)? else {
        return Ok(None);
    };
    let path = dir.join("index.json");
    if !path.is_file() {
        return Err(error(
            ErrorCode::NotFound,
            "External archive index is missing; run `vv list --rescan` in the project.",
            false,
        ));
    }
    let metadata = fs::metadata(&path).map_err(|_| io_error())?;
    if metadata.len() > MAX_METADATA_BYTES {
        return Err(error(
            ErrorCode::OutputLimitExceeded,
            "Snapshot metadata exceeded the safe read limit.",
            false,
        ));
    }
    let store: SnapshotStoreMetadata =
        serde_json::from_value(bounded_json(&path)?).map_err(|_| {
            error(
                ErrorCode::MalformedOutput,
                "VibeVersion snapshot metadata is malformed.",
                false,
            )
        })?;
    if store.project_id != project_id {
        return Err(error(
            ErrorCode::MalformedOutput,
            "Archive index belongs to another project.",
            false,
        ));
    }
    Ok(Some((dir, store)))
}

fn safe_filename(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

fn bounded_json(path: &Path) -> Result<serde_json::Value, ApiError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| io_error())?
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| io_error())?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(error(
            ErrorCode::OutputLimitExceeded,
            "Snapshot metadata exceeded safe read limit.",
            false,
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        error(
            ErrorCode::MalformedOutput,
            "Malformed vv project settings.",
            false,
        )
    })
}

/// Same root precedence as vv: environment, project, global, system Documents.
fn archive_store(project: &Path) -> Result<Option<(PathBuf, String)>, ApiError> {
    let identity_path = project.join(".v-cli/vv/project.json");
    if !identity_path.exists() {
        return Ok(None);
    }
    let identity = bounded_json(&identity_path)?;
    let id = identity["project_id"]
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .ok_or_else(|| error(ErrorCode::MalformedOutput, "Invalid vv project ID.", false))?;
    let folder = identity["store_folder"]
        .as_str()
        .filter(|f| safe_filename(f))
        .ok_or_else(|| {
            error(
                ErrorCode::MalformedOutput,
                "Invalid vv store folder.",
                false,
            )
        })?;
    let setting = |path: PathBuf| -> Result<Option<PathBuf>, ApiError> {
        if !path.exists() {
            return Ok(None);
        }
        Ok(bounded_json(&path)?["local_backup_path"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from))
    };
    let root = if let Some(root) = std::env::var_os("VV_ARCHIVE_ROOT") {
        PathBuf::from(root)
    } else if let Some(root) = setting(project.join(".v-cli/vv/backup.json"))? {
        root
    } else if let Some(root) = dirs::config_dir()
        .map(|p| setting(p.join("v-cli/vv_backup.json")))
        .transpose()?
        .flatten()
    {
        root
    } else {
        dirs::document_dir()
            .or_else(|| dirs::home_dir().map(|p| p.join("Documents")))
            .ok_or_else(io_error)?
            .join("VibeVersions")
    };
    let root = if root.is_absolute() {
        root
    } else {
        project.join(root)
    };
    let root = fs::canonicalize(&root).unwrap_or(root);
    let canonical_project = fs::canonicalize(project).map_err(|_| io_error())?;
    let dir = root.join(folder);
    if root.starts_with(canonical_project)
        || fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "vv archive folder must be external and must not be a symlink.",
            false,
        ));
    }
    Ok(Some((dir, id.to_owned())))
}

fn validate_snapshot_id(id: &str) -> Result<(), ApiError> {
    if id.trim().is_empty() || id.len() > 200 || id.chars().any(char::is_control) {
        return Err(error(
            ErrorCode::InvalidArgument,
            "Snapshot identifier is invalid.",
            false,
        ));
    }
    Ok(())
}

fn io_error() -> ApiError {
    error(
        ErrorCode::IoError,
        "Snapshot metadata could not be read.",
        true,
    )
}

fn error(code: ErrorCode, message: impl Into<String>, retryable: bool) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable,
        details: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    fn project(path: &Path) -> Project {
        Project {
            id: "p1".to_owned(),
            workspace_root_id: "r1".to_owned(),
            name: "Demo".to_owned(),
            path: path.to_string_lossy().into_owned(),
            path_key: "demo".to_owned(),
            kind: "vv".to_owned(),
            labels: vec![],
            favorite: false,
            missing: false,
            hidden: false,
            manually_configured: false,
            scan_path_key: "demo".to_owned(),
            last_modified_at: None,
            last_indexed_at: None,
            size_bytes: None,
            git_status: None,
            vv_status: None,
            remote_status: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn reads_snapshot_metadata_without_snapshot_contents() {
        let dir = tempdir().unwrap();
        let metadata = dir.path().join(".v-cli/vv");
        fs::create_dir_all(&metadata).unwrap();
        let archive_root = tempdir().unwrap();
        let store = archive_root.path().join("demo--id");
        fs::create_dir(&store).unwrap();
        let id = "c784ba9a-a55e-4d02-ae87-737201aa70c6";
        fs::write(
            metadata.join("project.json"),
            serde_json::to_vec(&json!({"project_id":id,"name":"Demo","store_folder":"demo--id"}))
                .unwrap(),
        )
        .unwrap();
        fs::write(
            metadata.join("backup.json"),
            serde_json::to_vec(&json!({"local_backup_path":archive_root.path()})).unwrap(),
        )
        .unwrap();
        fs::write(store.join("index.json"), serde_json::to_vec(&json!({"project_id":id,"snapshots": [
            {"id":"one","timestamp":"2026-01-01T00:00:00Z","file_count":1,"total_size_bytes":10,"archive_name":"one.zip"},
            {"id":"two","description":"release","timestamp":"2026-01-02T00:00:00Z","file_count":2,"total_size_bytes":20,"archive_name":"two.zip"}
        ]})).unwrap()).unwrap();
        // Catalog only checks presence; it must not claim integrity verification.
        fs::write(store.join("two.zip"), "not opened by the catalog").unwrap();
        let project = project(dir.path());
        let (records, warnings) = list(std::slice::from_ref(&project), &SnapshotQuery::default());
        assert!(warnings.is_empty());
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].id, "two");
        assert_eq!(records[0].store_state, "available");
        let detail = get(&project, "two").unwrap();
        assert_eq!(detail.record.id, "two");
        assert!(!serde_json::to_string(&detail)
            .unwrap()
            .contains("index.json"));
        assert_eq!(records[1].store_state, "missing");
        assert!(!metadata.join("versions.json").exists());
        assert!(detail.record.store_label.contains("not verified"));

        let mut index = bounded_json(&store.join("index.json")).unwrap();
        index["snapshots"][0]["archive_name"] = json!("../../private.zip");
        fs::write(
            store.join("index.json"),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        assert_eq!(get(&project, "one").unwrap().record.store_state, "damaged");

        index["project_id"] = json!("another-project");
        fs::write(
            store.join("index.json"),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        let (records, warnings) = list(std::slice::from_ref(&project), &SnapshotQuery::default());
        assert!(records.is_empty());
        assert_eq!(warnings.len(), 1);

        fs::remove_file(store.join("index.json")).unwrap();
        let (records, warnings) = list(std::slice::from_ref(&project), &SnapshotQuery::default());
        assert!(records.is_empty());
        assert!(warnings[0].message.contains("vv list --rescan"));
        assert!(validate_snapshot_id("Édition 1").is_ok());
    }
}
