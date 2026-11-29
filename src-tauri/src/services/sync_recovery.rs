//! Read-only inspection of retained sync transactions. Never executes paths from
//! a journal, deletes artifacts, or treats a rollback flag as proof of recovery.
use crate::security::workspace_path::is_link_like;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_STATUS_BYTES: u64 = 64 * 1024;
const MAX_RECORDS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRecord {
    pub directory: PathBuf,
    pub requires_review: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecoveryStatus {
    pub schema_version: u32,
    pub phase: String,
    pub task_id: String,
    pub pair_id: String,
    pub target_root: PathBuf,
    pub updated_at: String,
    pub automatic_replay_allowed: bool,
}

pub(super) fn read_status(directory: &Path) -> io::Result<RecoveryStatus> {
    let metadata = fs::symlink_metadata(directory)?;
    if is_link_like(&metadata) || !metadata.is_dir() {
        return Err(io::Error::other(
            "Recovery directory is not a plain directory",
        ));
    }
    let path = directory.join("status.json");
    let metadata = fs::symlink_metadata(&path)?;
    if is_link_like(&metadata) || !metadata.is_file() || metadata.len() > MAX_STATUS_BYTES {
        return Err(io::Error::other("Invalid recovery status file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_STATUS_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_STATUS_BYTES {
        return Err(io::Error::other("Recovery status exceeds size limit"));
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

/// Inspect sibling staging directories. Unknown/legacy records conservatively
/// block all targets in this parent because their ownership cannot be proven.
/// Even another target's unfinished record blocks: roots may be nested/shared.
/// Completed markers are local hints, not tamper-proof recovery certificates.
pub fn inspect(target_root: &Path) -> io::Result<Vec<RecoveryRecord>> {
    let parent = target_root
        .parent()
        .ok_or_else(|| io::Error::other("Missing target parent"))?;
    let mut records = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        if !entry
            .file_name()
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with(".vibegui-sync-")
        {
            continue;
        }
        if records.len() >= MAX_RECORDS {
            return Err(io::Error::other("Recovery catalog requires maintenance"));
        }
        let directory = entry.path();
        let completed = read_status(&directory).is_ok_and(|status| {
            status.schema_version == 1
                && !status.automatic_replay_allowed
                && !status.task_id.is_empty()
                && !status.pair_id.is_empty()
                && status.target_root.is_absolute()
                && status.target_root.parent() == Some(parent)
                && status.phase == "completed_backup_retained"
        });
        records.push(RecoveryRecord {
            directory,
            requires_review: !completed,
        });
    }
    records.sort_by(|left, right| left.directory.cmp(&right.directory));
    Ok(records)
}

/// Discover transactions at every ancestor scope, without recursively walking
/// unrelated workspaces. Unknown ownership remains conservative. Failures to
/// inspect any scope propagate: inaccessible ancestors are not safety clearance.
pub fn inspect_ancestors(target_root: &Path) -> io::Result<Vec<RecoveryRecord>> {
    let root = target_root.canonicalize()?;
    if !root.is_dir() {
        return Err(io::Error::other("Recovery root is not a directory"));
    }
    let mut records = Vec::new();
    for scope in root
        .ancestors()
        .take_while(|scope| scope.parent().is_some())
    {
        records.extend(inspect(scope)?);
        if records.len() > MAX_RECORDS {
            return Err(io::Error::other("Ancestor recovery catalog exceeds limit"));
        }
    }
    records.sort_by(|left, right| left.directory.cmp(&right.directory));
    records.dedup_by(|left, right| left.directory == right.directory);
    Ok(records)
}

pub fn require_no_pending_recovery(target_root: &Path) -> io::Result<()> {
    if inspect_ancestors(target_root)?
        .iter()
        .any(|record| record.requires_review)
    {
        return Err(io::Error::other(
            "Retained sync transaction requires manual recovery review; no files were changed",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let canonical = root.path().canonicalize().unwrap();
        let target = canonical.join("target");
        fs::create_dir(&target).unwrap();
        let record = canonical.join(".vibegui-sync-fixture");
        fs::create_dir(&record).unwrap();
        (root, target, record)
    }
    #[test]
    fn nested_target_cannot_bypass_unfinished_parent_transaction() {
        let (_root, target, record) = fixture();
        let nested = target.join("child/project");
        fs::create_dir_all(&nested).unwrap();
        fs::write(record.join("status.json"), b"legacy").unwrap();
        assert!(inspect(&nested).unwrap().is_empty());
        let discovered = inspect_ancestors(&nested).unwrap();
        let canonical_record = record.canonicalize().unwrap();
        assert!(discovered
            .iter()
            .any(|item| item.directory == canonical_record && item.requires_review));
        assert!(require_no_pending_recovery(&nested).is_err());
        assert_eq!(fs::read(record.join("status.json")).unwrap(), b"legacy");
    }

    #[test]
    fn incomplete_corrupt_and_legacy_records_require_review() {
        let (_root, target, record) = fixture();
        for bytes in [
            b"".as_slice(),
            b"{",
            br#"{"schemaVersion":1,"phase":"completed_backup_retained"}"#,
        ] {
            fs::write(record.join("status.json"), bytes).unwrap();
            assert!(require_no_pending_recovery(&target).is_err());
        }
        assert!(record.exists());
    }
    #[test]
    fn only_completed_bound_status_allows_progress_without_deleting_backup() {
        let (_root, target, record) = fixture();
        let mut status = RecoveryStatus {
            schema_version: 1,
            phase: "applying".into(),
            task_id: "task".into(),
            pair_id: "pair".into(),
            target_root: target.clone(),
            updated_at: "now".into(),
            automatic_replay_allowed: false,
        };
        for phase in [
            "applying",
            "files_applied_manifest_pending",
            "failed_rollback_completed",
            "failed_recovery_required",
            "unknown",
            "completed_backup_retained",
        ] {
            status.phase = phase.into();
            fs::write(
                record.join("status.json"),
                serde_json::to_vec(&status).unwrap(),
            )
            .unwrap();
            assert_eq!(
                require_no_pending_recovery(&target).is_ok(),
                phase == "completed_backup_retained"
            );
        }
        assert!(record.exists());
    }
    #[cfg(unix)]
    #[test]
    fn does_not_accept_symlinked_status_or_directory() {
        let (root, target, record) = fixture();
        let external = root.path().join("external");
        fs::write(&external, b"{}").unwrap();
        std::os::unix::fs::symlink(&external, record.join("status.json")).unwrap();
        assert!(require_no_pending_recovery(&target).is_err());
        fs::remove_dir_all(&record).unwrap();
        std::os::unix::fs::symlink(&target, &record).unwrap();
        assert!(require_no_pending_recovery(&target).is_err());
        assert_eq!(fs::read(external).unwrap(), b"{}");
    }
}
