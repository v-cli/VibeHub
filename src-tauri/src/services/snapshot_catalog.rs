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
    pub store_state: ArchivePresence,
    pub integrity: &'static str,
    pub hooks_enabled: bool,
    pub remote_state: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDetail {
    #[serde(flatten)]
    pub record: SnapshotRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchivePresence {
    Available,
    Missing,
    Unavailable,
    InvalidReference,
}

#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CatalogDiagnosis {
    NotInitialized,
    ConfigurationError {
        message: String,
    },
    StoreMissing,
    StoreUnavailable,
    IndexMissing,
    IndexUnavailable,
    IndexInvalid {
        message: String,
    },
    Ready {
        present: usize,
        missing: usize,
        unavailable: usize,
        invalid_reference: usize,
    },
}

#[derive(Debug, Deserialize)]
struct SnapshotStoreMetadata {
    project_id: String,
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
        let (dir, store) = match inspect_store(Path::new(&project.path)) {
            Ok(store) => store,
            Err(CatalogDiagnosis::NotInitialized) => continue,
            Err(diagnosis) => {
                let (code, issue) = diagnosis.error();
                warnings.push(ApiWarning {
                    code: code.into(),
                    message: format!("{}: {}", project.name, issue.message),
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
    let (dir, store) =
        inspect_store(Path::new(&project.path)).map_err(|diagnosis| diagnosis.error().1)?;
    let snapshot = store
        .snapshots
        .iter()
        .find(|snapshot| snapshot.id == snapshot_id)
        .ok_or_else(|| error(ErrorCode::NotFound, "Snapshot was not found.", false))?;
    Ok(SnapshotDetail {
        record: record(project, snapshot, &dir),
    })
}

pub(crate) struct ExpectedSave<'a> {
    pub archive: &'a Path,
    pub tag: &'a str,
    pub message: &'a str,
    pub files: u64,
    pub bytes: u64,
}

/// Cross-check the reviewed ZIP's presence, exact index entry and current marker.
/// VV verifies ZIP contents before publication; Hub does not extract or rehash it.
pub(crate) fn verify_saved(project: &Path, expect: ExpectedSave<'_>) -> bool {
    use std::io::Read;
    let Ok((dir, index)) = inspect_store(project) else {
        return false;
    };
    let Some(item) = index.snapshots.iter().find(|row| row.id == expect.tag) else {
        return false;
    };
    if snapshot_state(&dir, item) != ArchivePresence::Available
        || dir.join(&item.archive_name) != expect.archive
        || item.description.as_deref() != Some(expect.message)
        || item.file_count != expect.files
        || item.total_size_bytes != expect.bytes
    {
        return false;
    }
    let marker = project.join("VERSION");
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    if !fs::symlink_metadata(&marker).is_ok_and(|m| ordinary_file(&m)) {
        return false;
    }
    let Ok(file) = options.open(marker) else {
        return false;
    };
    let mut value = Vec::new();
    let expected = format!("{}\n", expect.tag);
    file.metadata().is_ok_and(|m| ordinary_file(&m))
        && file
            .take(expected.len() as u64 + 1)
            .read_to_end(&mut value)
            .is_ok()
        && value == expected.as_bytes()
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
        integrity: "not_checked",
        hooks_enabled: false,
        remote_state: remote_state(project),
    }
}

fn snapshot_state(dir: &Path, snapshot: &SnapshotMetadata) -> ArchivePresence {
    if !safe_filename(&snapshot.archive_name) || !snapshot.archive_name.ends_with(".zip") {
        return ArchivePresence::InvalidReference;
    }
    match fs::symlink_metadata(dir.join(&snapshot.archive_name)) {
        Ok(metadata) if ordinary_file(&metadata) => ArchivePresence::Available,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => ArchivePresence::Missing,
        _ => ArchivePresence::Unavailable,
    }
}

pub fn diagnose(project: &Project) -> CatalogDiagnosis {
    let (dir, store) = match inspect_store(Path::new(&project.path)) {
        Ok(store) => store,
        Err(diagnosis) => return diagnosis,
    };
    let (mut present, mut missing, mut unavailable, mut invalid_reference) = (0, 0, 0, 0);
    for snapshot in &store.snapshots {
        match snapshot_state(&dir, snapshot) {
            ArchivePresence::Available => present += 1,
            ArchivePresence::Missing => missing += 1,
            ArchivePresence::Unavailable => unavailable += 1,
            ArchivePresence::InvalidReference => invalid_reference += 1,
        }
    }
    CatalogDiagnosis::Ready {
        present,
        missing,
        unavailable,
        invalid_reference,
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

impl CatalogDiagnosis {
    fn error(&self) -> (&'static str, ApiError) {
        use CatalogDiagnosis::*;
        let (key, code, message) = match self {
            NotInitialized => ("VV_NOT_INITIALIZED", ErrorCode::NotFound, "No VibeVersion project identity was found."),
            ConfigurationError { message } => ("VV_CONFIGURATION_ERROR", ErrorCode::SecurityBlocked, message.as_str()),
            StoreMissing => ("VV_STORE_MISSING", ErrorCode::NotFound, "The configured archive folder was not found. Check the archive location or whether the drive is mounted."),
            StoreUnavailable => ("VV_STORE_UNAVAILABLE", ErrorCode::IoError, "The configured archive folder is not accessible as an ordinary directory."),
            IndexMissing => ("VV_INDEX_MISSING", ErrorCode::NotFound, "The index is missing; archives may still exist. After checking the location, use `vv list --rescan` explicitly in the CLI."),
            IndexUnavailable => ("VV_INDEX_UNAVAILABLE", ErrorCode::IoError, "The archive index is not accessible as an ordinary file."),
            IndexInvalid { message } => ("VV_INDEX_INVALID", ErrorCode::MalformedOutput, message.as_str()),
            Ready { .. } => unreachable!("ready catalog is not an error"),
        };
        (key, error(code, message, false))
    }
}

fn inspect_store(project: &Path) -> Result<(PathBuf, SnapshotStoreMetadata), CatalogDiagnosis> {
    use CatalogDiagnosis::*;
    let (dir, project_id) = archive_store(project)
        .map_err(|err| ConfigurationError {
            message: err.message,
        })?
        .ok_or(NotInitialized)?;
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && !link_like(&meta) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(StoreMissing),
        _ => return Err(StoreUnavailable),
    }
    let path = dir.join("index.json");
    match fs::symlink_metadata(&path) {
        Ok(meta) if ordinary_file(&meta) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(IndexMissing),
        _ => return Err(IndexUnavailable),
    }
    let index = bounded_json(&path).map_err(|err| {
        if matches!(
            err.code,
            ErrorCode::MalformedOutput | ErrorCode::OutputLimitExceeded
        ) {
            IndexInvalid {
                message: "The archive index is malformed or exceeds the safe read limit.".into(),
            }
        } else {
            IndexUnavailable
        }
    })?;
    let store: SnapshotStoreMetadata = serde_json::from_value(index).map_err(|_| IndexInvalid {
        message: "The archive index does not match the supported metadata format.".into(),
    })?;
    if store.project_id != project_id {
        return Err(IndexInvalid {
            message: "The archive index belongs to another project.".into(),
        });
    }
    let mut ids = std::collections::HashSet::new();
    if store
        .snapshots
        .iter()
        .any(|s| validate_snapshot_id(&s.id).is_err() || !ids.insert(s.id.as_str()))
    {
        return Err(IndexInvalid {
            message: "The archive index has invalid or duplicate snapshot IDs.".into(),
        });
    }
    Ok((dir, store))
}

fn safe_filename(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

fn link_like(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn ordinary_file(metadata: &fs::Metadata) -> bool {
    metadata.is_file() && !link_like(metadata)
}

fn bounded_json(path: &Path) -> Result<serde_json::Value, ApiError> {
    use std::io::Read;
    if !fs::symlink_metadata(path).is_ok_and(|meta| ordinary_file(&meta)) {
        return Err(io_error());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).map_err(|_| io_error())?;
    if !ordinary_file(&file.metadata().map_err(|_| io_error())?) {
        return Err(io_error());
    }
    let mut bytes = Vec::new();
    file.take(MAX_METADATA_BYTES + 1)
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
    for relative in [".v-cli", ".v-cli/vv"] {
        match fs::symlink_metadata(project.join(relative)) {
            Ok(meta) if meta.is_dir() && !link_like(&meta) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            _ => {
                return Err(error(
                    ErrorCode::SecurityBlocked,
                    "VV project metadata must be in ordinary directories.",
                    false,
                ))
            }
        }
    }
    let identity_path = project.join(".v-cli/vv/project.json");
    match fs::symlink_metadata(&identity_path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if ordinary_file(&meta) => {}
        _ => return Err(io_error()),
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
        match fs::symlink_metadata(&path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Ok(meta) if ordinary_file(&meta) => {}
            _ => return Err(io_error()),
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
    if root.starts_with(canonical_project) {
        return Err(error(
            ErrorCode::SecurityBlocked,
            "The VV archive location must be outside the project.",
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
        let store = fs::canonicalize(archive_root.path())
            .unwrap()
            .join("demo--id");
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
        assert!(matches!(
            diagnose(&project),
            CatalogDiagnosis::Ready {
                present: 1,
                missing: 1,
                unavailable: 0,
                invalid_reference: 0
            }
        ));
        let (records, warnings) = list(std::slice::from_ref(&project), &SnapshotQuery::default());
        assert!(warnings.is_empty());
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].id, "two");
        assert_eq!(records[0].store_state, ArchivePresence::Available);
        assert_eq!(records[0].integrity, "not_checked");
        let detail = get(&project, "two").unwrap();
        assert_eq!(detail.record.id, "two");
        assert!(!serde_json::to_string(&detail)
            .unwrap()
            .contains("index.json"));
        assert_eq!(records[1].store_state, ArchivePresence::Missing);
        assert!(!metadata.join("versions.json").exists());
        assert!(detail.record.store_label.contains("not verified"));
        let archive = store.join("two.zip");
        let verify = || {
            verify_saved(
                dir.path(),
                ExpectedSave {
                    archive: &archive,
                    tag: "two",
                    message: "release",
                    files: 2,
                    bytes: 20,
                },
            )
        };
        assert!(!verify());
        fs::write(dir.path().join("VERSION"), "two\n").unwrap();
        assert!(verify());
        fs::write(dir.path().join("VERSION"), "changed elsewhere\n").unwrap();
        assert!(!verify());

        let mut index = bounded_json(&store.join("index.json")).unwrap();
        index["snapshots"][0]["archive_name"] = json!("../../private.zip");
        fs::write(
            store.join("index.json"),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        assert_eq!(
            get(&project, "one").unwrap().record.store_state,
            ArchivePresence::InvalidReference
        );

        index["project_id"] = json!("another-project");
        fs::write(
            store.join("index.json"),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        let (records, warnings) = list(std::slice::from_ref(&project), &SnapshotQuery::default());
        assert!(records.is_empty());
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "VV_INDEX_INVALID");
        assert!(matches!(
            diagnose(&project),
            CatalogDiagnosis::IndexInvalid { .. }
        ));

        fs::remove_file(store.join("index.json")).unwrap();
        assert!(matches!(diagnose(&project), CatalogDiagnosis::IndexMissing));
        let (records, warnings) = list(std::slice::from_ref(&project), &SnapshotQuery::default());
        assert!(records.is_empty());
        assert!(warnings[0].message.contains("vv list --rescan"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(store.join("two.zip"), store.join("index.json")).unwrap();
            assert!(matches!(
                diagnose(&project),
                CatalogDiagnosis::IndexUnavailable
            ));
            fs::remove_file(store.join("index.json")).unwrap();
        }
        fs::rename(&store, archive_root.path().join("elsewhere")).unwrap();
        assert!(matches!(diagnose(&project), CatalogDiagnosis::StoreMissing));
        fs::remove_file(metadata.join("project.json")).unwrap();
        assert!(matches!(
            diagnose(&project),
            CatalogDiagnosis::NotInitialized
        ));
        assert!(validate_snapshot_id("Édition 1").is_ok());
    }
}
