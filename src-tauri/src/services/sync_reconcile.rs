//! On-demand, read-only content reconciliation. Not an authorization to replay.
//! Caller supplies trusted roots; absolute target/backup fields in evidence are
//! ignored. No automatic startup hashing of potentially large workspaces.
use crate::security::{sync_boundary::is_internal_sync_path, workspace_path::is_link_like};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path},
};

const MAX_EVIDENCE: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_HASH_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    schema_version: u32,
    automatic_replay_allowed: bool,
    entries: Vec<Entry>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    kind: String,
    relative: String,
    expected_before: Option<String>,
    expected_after: Option<String>,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentState {
    OriginalMatches,
    AppliedMatches,
    RestoreFromBackupPossible,
    UnknownChanges,
    Unavailable,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryReview {
    pub relative_path: String,
    pub state: ContentState,
    pub backup_matches_original: bool,
}

fn invalid() -> io::Error {
    io::Error::other("Recovery evidence cannot be safely evaluated")
}
fn plain_directory(path: &Path) -> io::Result<()> {
    // Reject linked ancestors too. This is not race-free handle-relative I/O.
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let meta = fs::symlink_metadata(ancestor)?;
        if is_link_like(&meta) || !meta.is_dir() {
            return Err(invalid());
        }
    }
    Ok(())
}
fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && !is_internal_sync_path(path)
}
fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn hash_at(
    root: &Path,
    relative: &str,
    remaining: &mut u64,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<Option<String>> {
    check_cancelled(cancelled)?;
    plain_directory(root)?;
    let path = root.join(relative);
    let mut current = root.to_path_buf();
    let parts = Path::new(relative).components().collect::<Vec<_>>();
    for (index, part) in parts.iter().enumerate() {
        current.push(part.as_os_str());
        match fs::symlink_metadata(&current) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
            Ok(meta) => {
                if is_link_like(&meta)
                    || (index + 1 < parts.len() && !meta.is_dir())
                    || (index + 1 == parts.len() && !meta.is_file())
                {
                    return Err(invalid());
                }
            }
        }
    }
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        check_cancelled(cancelled)?;
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        *remaining = remaining.checked_sub(count as u64).ok_or_else(invalid)?;
        hasher.update(&buffer[..count]);
    }
    Ok(Some(hasher.finalize().to_hex().to_string()))
}

/// Roots must come from the repository/catalog, never from journal payloads.
/// Results describe observed contents only; concurrent edits and Manifest state
/// require separate reconciliation and locking before any recovery action.
pub fn review(directory: &Path, target_root: &Path) -> io::Result<Vec<EntryReview>> {
    review_cancellable(directory, target_root, &|| false)
}

fn check_cancelled(cancelled: &dyn Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Recovery review cancelled",
        ));
    }
    Ok(())
}

pub fn review_cancellable(
    directory: &Path,
    target_root: &Path,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<Vec<EntryReview>> {
    check_cancelled(cancelled)?;
    plain_directory(directory)?;
    plain_directory(target_root)?;
    if directory.parent() != target_root.parent()
        || directory == target_root
        || !directory
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".vibegui-sync-"))
    {
        return Err(invalid());
    }
    let status = super::sync_recovery::read_status(directory)?;
    if status.schema_version != 1
        || status.automatic_replay_allowed
        || status.target_root != target_root
    {
        return Err(invalid());
    }
    let path = directory.join("recovery.json");
    let meta = fs::symlink_metadata(&path)?;
    if is_link_like(&meta) || !meta.is_file() || meta.len() > MAX_EVIDENCE {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_EVIDENCE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_EVIDENCE {
        return Err(invalid());
    }
    let evidence: Evidence = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if evidence.schema_version != 1
        || evidence.automatic_replay_allowed
        || evidence.entries.len() > MAX_ENTRIES
    {
        return Err(invalid());
    }
    let mut paths = BTreeSet::new();
    // Validate the entire operation set before reading any payload.
    for entry in &evidence.entries {
        if !safe_relative(&entry.relative)
            || !paths.insert(entry.relative.to_ascii_lowercase())
            || entry
                .expected_before
                .iter()
                .chain(entry.expected_after.iter())
                .any(|hash| !valid_hash(hash))
            || !match entry.kind.as_str() {
                "copy" => entry.expected_after.is_some(),
                "delete" => entry.expected_before.is_some() && entry.expected_after.is_none(),
                _ => false,
            }
        {
            return Err(invalid());
        }
    }
    let mut remaining = MAX_HASH_BYTES;
    evidence
        .entries
        .into_iter()
        .map(|entry| {
            let target = hash_at(target_root, &entry.relative, &mut remaining, cancelled);
            let backup = hash_at(
                &directory.join("backup"),
                &entry.relative,
                &mut remaining,
                cancelled,
            );
            check_cancelled(cancelled)?;
            let backup_matches = backup
                .as_ref()
                .ok()
                .is_some_and(|hash| hash.is_some() && hash == &entry.expected_before);
            let state = match (&target, &backup) {
                (Ok(target), Ok(_)) if target == &entry.expected_before => {
                    ContentState::OriginalMatches
                }
                (Ok(target), Ok(_)) if target == &entry.expected_after => {
                    ContentState::AppliedMatches
                }
                (Ok(None), Ok(_)) if backup_matches => ContentState::RestoreFromBackupPossible,
                (Ok(_), Ok(_)) => ContentState::UnknownChanges,
                _ => ContentState::Unavailable,
            };
            Ok(EntryReview {
                relative_path: entry.relative,
                state,
                backup_matches_original: backup_matches,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(relative: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        // macOS /var is a symlink; use canonical trusted roots.
        let root = temp.path().canonicalize().unwrap();
        let directory = root.join(".vibegui-sync-test");
        let target = root.join("target");
        fs::create_dir_all(directory.join("backup")).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(
            directory.join("status.json"),
            serde_json::to_vec(&super::super::sync_recovery::RecoveryStatus {
                schema_version: 1,
                phase: "applying".into(),
                task_id: "task".into(),
                pair_id: "pair".into(),
                target_root: target.clone(),
                updated_at: "now".into(),
                automatic_replay_allowed: false,
            })
            .unwrap(),
        )
        .unwrap();
        let hash = |bytes| blake3::hash(bytes).to_hex().to_string();
        fs::write(directory.join("recovery.json"), serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1, "automaticReplayAllowed": false,
            "entries": [{"kind": "copy", "relative": relative, "target": "/ignored", "backup": "/ignored", "expectedBefore": hash(b"old"), "expectedAfter": hash(b"new")}]
        })).unwrap()).unwrap();
        (temp, directory, target)
    }
    #[test]
    fn classifies_contents_without_mutation_or_claiming_manifest_recovery() {
        let (_temp, directory, target) = fixture("file");
        fs::write(directory.join("backup/file"), b"old").unwrap();
        for (bytes, expected) in [
            (b"old".as_slice(), ContentState::OriginalMatches),
            (b"new", ContentState::AppliedMatches),
            (b"external", ContentState::UnknownChanges),
        ] {
            fs::write(target.join("file"), bytes).unwrap();
            let result = review(&directory, &target).unwrap();
            assert_eq!(result[0].state, expected);
            assert!(result[0].backup_matches_original);
            assert_eq!(fs::read(target.join("file")).unwrap(), bytes);
        }
        fs::remove_file(target.join("file")).unwrap();
        assert_eq!(
            review(&directory, &target).unwrap()[0].state,
            ContentState::RestoreFromBackupPossible
        );
        fs::write(directory.join("backup/file"), b"corrupt").unwrap();
        assert_eq!(
            review(&directory, &target).unwrap()[0].state,
            ContentState::UnknownChanges
        );
    }
    #[test]
    fn cancellation_during_hashing_returns_no_partial_success() {
        let (_temp, directory, target) = fixture("file");
        fs::write(target.join("file"), vec![0; 256 * 1024]).unwrap();
        let checks = std::cell::Cell::new(0);
        let result = review_cancellable(&directory, &target, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 4
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::metadata(target.join("file")).unwrap().len(), 256 * 1024);
    }

    #[test]
    fn recognizes_creation_deletion_and_rejects_wrong_root() {
        let (_temp, directory, target) = fixture("file");
        let evidence_path = directory.join("recovery.json");
        let mut evidence: serde_json::Value =
            serde_json::from_slice(&fs::read(&evidence_path).unwrap()).unwrap();
        evidence["entries"][0]["expectedBefore"] = serde_json::Value::Null;
        fs::write(&evidence_path, serde_json::to_vec(&evidence).unwrap()).unwrap();
        assert_eq!(
            review(&directory, &target).unwrap()[0].state,
            ContentState::OriginalMatches
        );
        fs::write(target.join("file"), b"new").unwrap();
        assert_eq!(
            review(&directory, &target).unwrap()[0].state,
            ContentState::AppliedMatches
        );
        evidence["entries"][0]["kind"] = "delete".into();
        evidence["entries"][0]["expectedBefore"] = blake3::hash(b"new").to_hex().to_string().into();
        evidence["entries"][0]["expectedAfter"] = serde_json::Value::Null;
        fs::write(&evidence_path, serde_json::to_vec(&evidence).unwrap()).unwrap();
        fs::rename(target.join("file"), directory.join("backup/file")).unwrap();
        let result = review(&directory, &target).unwrap();
        assert_eq!(result[0].state, ContentState::AppliedMatches);
        assert!(result[0].backup_matches_original);
        let other = target.parent().unwrap().join("other");
        fs::create_dir(&other).unwrap();
        assert!(review(&directory, &other).is_err());
    }

    #[test]
    fn rejects_traversal_and_internal_paths() {
        for relative in [
            "../escape",
            "/absolute",
            "nested/../../escape",
            "a\\b",
            ".git/config",
            "x/.v-cli/state",
            "a//b",
        ] {
            let (_temp, directory, target) = fixture(relative);
            assert!(review(&directory, &target).is_err(), "{relative}");
        }
    }
    #[cfg(unix)]
    #[test]
    fn linked_payload_is_unavailable_not_safe() {
        let (_temp, directory, target) = fixture("file");
        fs::write(directory.join("backup/file"), b"old").unwrap();
        std::os::unix::fs::symlink(directory.join("backup/file"), target.join("file")).unwrap();
        assert_eq!(
            review(&directory, &target).unwrap()[0].state,
            ContentState::Unavailable
        );
    }
}
