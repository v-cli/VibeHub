//! Verified disk snapshot provider. Snapshots are evidence, not an automatic
//! restore protocol. Call while holding the sync resource lease.
use super::sync_apply::PreSyncSnapshot;
use crate::{
    error::{ApiError, ErrorCode},
    security::{sync_boundary::is_internal_sync_path, workspace_path::is_link_like},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// Includes partial records intentionally. IDs are catalog hints, not verified
/// backups; callers must invoke verify before presenting recovery eligibility.
pub fn list_record_ids(storage: &Path) -> io::Result<Vec<String>> {
    match fs::symlink_metadata(storage) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
        Ok(_) => plain(storage)?,
    }
    let mut ids = Vec::new();
    for entry in fs::read_dir(storage)? {
        let entry = entry?;
        if ids.len() >= 4096 {
            return Err(io::Error::other("Snapshot catalog limit exceeded"));
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("Invalid snapshot ID"))?;
        if !name.starts_with("snapshot-") {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path())?;
        if is_link_like(&meta) || !meta.is_dir() {
            return Err(io::Error::other("Unsafe snapshot record"));
        }
        ids.push(name);
    }
    ids.sort();
    Ok(ids)
}

pub struct DiskSnapshot {
    pub storage_root: PathBuf,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    relative: String,
    hash: String,
    size: u64,
    permissions: PermissionEvidence,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DirectoryEvidence {
    relative: String,
    permissions: PermissionEvidence,
}
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct PermissionEvidence {
    readonly: bool,
    unix_mode: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotEvidence {
    schema_version: u32,
    task_id: String,
    target_root: PathBuf,
    automatic_replay_allowed: bool,
    entries: Vec<Entry>,
    directories: Vec<String>,
    root_permissions: PermissionEvidence,
    directory_permissions: Vec<DirectoryEvidence>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedSnapshotSummary {
    pub file_count: usize,
    pub total_bytes: u64,
}
fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !is_internal_sync_path(path)
}
fn permissions(path: &Path) -> io::Result<PermissionEvidence> {
    let meta = fs::symlink_metadata(path)?;
    if is_link_like(&meta) {
        return Err(io::Error::other("Snapshot permission path is linked"));
    }
    #[cfg(unix)]
    let unix_mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    };
    #[cfg(not(unix))]
    let unix_mode = None;
    Ok(PermissionEvidence {
        readonly: meta.permissions().readonly(),
        unix_mode,
    })
}
fn check_cancel(cancelled: &dyn Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Snapshot cancelled",
        ))
    } else {
        Ok(())
    }
}
fn failure() -> ApiError {
    ApiError { code: ErrorCode::SecurityBlocked, message: "Verified target snapshot could not be completed. No sync writes were authorized; partial snapshot material may remain.".into(), retryable: false, details: None }
}
fn plain(path: &Path) -> io::Result<()> {
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let meta = fs::symlink_metadata(ancestor)?;
        if is_link_like(&meta) || !meta.is_dir() {
            return Err(io::Error::other("Snapshot root must be plain directory"));
        }
    }
    Ok(())
}
fn inventory(root: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<Vec<(String, bool)>> {
    let mut queue = vec![(root.to_path_buf(), String::new())];
    let mut result = Vec::new();
    while let Some((dir, prefix)) = queue.pop() {
        check_cancel(cancelled)?;
        for entry in fs::read_dir(dir)? {
            check_cancel(cancelled)?;
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| io::Error::other("Non UTF-8 snapshot path"))?;
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if is_internal_sync_path(&relative) {
                continue;
            }
            let meta = fs::symlink_metadata(entry.path())?;
            if is_link_like(&meta) || (!meta.is_dir() && !meta.is_file()) {
                return Err(io::Error::other("Unsupported snapshot entry"));
            }
            if result.len() >= 100_000 {
                return Err(io::Error::other("Snapshot entry budget exceeded"));
            }
            result.push((relative.clone(), meta.is_dir()));
            if meta.is_dir() {
                queue.push((entry.path(), relative));
            }
        }
    }
    result.sort();
    Ok(result)
}
fn digest(path: &Path, expected_size: u64, cancelled: &dyn Fn() -> bool) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if is_link_like(&meta) || !meta.is_file() {
        return Err(io::Error::other("Snapshot payload not a plain file"));
    }
    let file = File::open(path)?;
    hash_exact(file, expected_size, cancelled)
}

fn hash_exact(
    reader: impl Read,
    expected_size: u64,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<String> {
    let mut file = reader.take(
        expected_size
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Snapshot size overflow"))?,
    );
    let mut actual = 0u64;
    let mut hash = blake3::Hasher::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        check_cancel(cancelled)?;
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        actual += n as u64;
        if actual > expected_size {
            return Err(io::Error::other(
                "Snapshot payload grew beyond declared size",
            ));
        }
        hash.update(&buffer[..n]);
    }
    if actual != expected_size {
        return Err(io::Error::other(
            "Snapshot payload shorter than declared size",
        ));
    }
    Ok(hash.finalize().to_hex().to_string())
}
impl DiskSnapshot {
    /// Caller resolves the trusted snapshot directory and target; evidence never
    /// supplies an executable restore path. Verification performs no writes.
    pub fn verify(
        &self,
        directory: &Path,
        target: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<VerifiedSnapshotSummary> {
        check_cancel(cancelled)?;
        plain(&self.storage_root)?;
        plain(directory)?;
        let storage = self.storage_root.canonicalize()?;
        let directory = directory.canonicalize()?;
        if directory.parent() != Some(storage.as_path())
            || !directory
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("snapshot-"))
        {
            return Err(io::Error::other("Invalid snapshot location"));
        }
        let marker = directory.join("verified.json");
        let meta = fs::symlink_metadata(&marker)?;
        const MAX_EVIDENCE: u64 = 32 * 1024 * 1024;
        if is_link_like(&meta) || !meta.is_file() || meta.len() > MAX_EVIDENCE {
            return Err(io::Error::other("Invalid snapshot evidence"));
        }
        let mut bytes = Vec::new();
        File::open(marker)?
            .take(MAX_EVIDENCE + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_EVIDENCE {
            return Err(io::Error::other("Snapshot evidence too large"));
        }
        let evidence: SnapshotEvidence =
            serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        let valid_mode = |p: &PermissionEvidence| p.unix_mode.is_none_or(|mode| mode <= 0o7777);
        if evidence.schema_version != 1
            || evidence.automatic_replay_allowed
            || evidence.task_id.is_empty()
            || evidence.target_root != target.canonicalize()?
            || !valid_mode(&evidence.root_permissions)
            || evidence.entries.len() + evidence.directories.len() > 100_000
        {
            return Err(io::Error::other("Snapshot binding or schema mismatch"));
        }
        let mut expected = std::collections::BTreeMap::new();
        let mut folded = std::collections::BTreeSet::new();
        let mut total = 0u64;
        for entry in &evidence.entries {
            if !safe_relative(&entry.relative)
                || !folded.insert(entry.relative.to_lowercase())
                || !valid_mode(&entry.permissions)
                || entry.hash.len() != 64
                || !entry
                    .hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(io::Error::other("Invalid snapshot file entry"));
            }
            total = total
                .checked_add(entry.size)
                .ok_or_else(|| io::Error::other("Snapshot size overflow"))?;
            expected.insert(entry.relative.clone(), false);
        }
        if total > 16 * 1024 * 1024 * 1024 {
            return Err(io::Error::other("Snapshot verification budget exceeded"));
        }
        for relative in &evidence.directories {
            if !safe_relative(relative) || !folded.insert(relative.to_lowercase()) {
                return Err(io::Error::other("Invalid snapshot directory entry"));
            }
            expected.insert(relative.clone(), true);
        }
        let mut permission_paths = std::collections::BTreeSet::new();
        for entry in &evidence.directory_permissions {
            if expected.get(&entry.relative) != Some(&true)
                || !permission_paths.insert(entry.relative.clone())
                || !valid_mode(&entry.permissions)
            {
                return Err(io::Error::other("Invalid directory permission evidence"));
            }
        }
        if permission_paths.len() != evidence.directories.len() {
            return Err(io::Error::other("Missing directory permission evidence"));
        }
        let payload = directory.join("files");
        plain(&payload)?;
        let actual = inventory(&payload, cancelled)?;
        if actual != expected.into_iter().collect::<Vec<_>>() {
            return Err(io::Error::other("Snapshot inventory mismatch"));
        }
        for entry in &evidence.entries {
            check_cancel(cancelled)?;
            let path = payload.join(&entry.relative);
            if fs::symlink_metadata(&path)?.len() != entry.size
                || digest(&path, entry.size, cancelled)? != entry.hash
            {
                return Err(io::Error::other("Snapshot payload does not match evidence"));
            }
        }
        Ok(VerifiedSnapshotSummary {
            file_count: evidence.entries.len(),
            total_bytes: total,
        })
    }

    pub fn capture(&self, target: &Path, task_id: &str) -> io::Result<PathBuf> {
        self.capture_cancellable(target, task_id, &|| false)
    }
    pub fn capture_cancellable(
        &self,
        target: &Path,
        task_id: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<PathBuf> {
        check_cancel(cancelled)?;
        // Storage must be provisioned outside any sync root by the caller.
        plain(&self.storage_root)?;
        plain(target)?;
        let storage = self.storage_root.canonicalize()?;
        let target = target.canonicalize()?;
        if storage.starts_with(&target) || target.starts_with(&storage) {
            return Err(io::Error::other("Snapshot storage overlaps target"));
        }
        let destination = storage.join(format!("snapshot-{}", uuid::Uuid::new_v4()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&destination)?;
        let payload = destination.join("files");
        fs::create_dir(&payload)?;
        let before = inventory(&target, cancelled)?;
        let root_permissions = permissions(&target)?;
        let mut directory_permissions = Vec::new();
        for (relative, is_directory) in &before {
            check_cancel(cancelled)?;
            if *is_directory {
                directory_permissions.push(DirectoryEvidence {
                    relative: relative.clone(),
                    permissions: permissions(&target.join(relative))?,
                });
            }
        }
        let mut entries = Vec::new();
        let mut total = 0u64;
        for (relative, directory) in &before {
            check_cancel(cancelled)?;
            let output = payload.join(relative);
            if *directory {
                fs::create_dir_all(&output)?;
                continue;
            }
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent)?;
            }
            let source = target.join(relative);
            let original_permissions = permissions(&source)?;
            let mut input = File::open(&source)?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&output)?;
            let mut buffer = [0; 64 * 1024];
            let mut size = 0;
            loop {
                check_cancel(cancelled)?;
                let n = input.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                size += n as u64;
                if total > 16 * 1024 * 1024 * 1024 {
                    return Err(io::Error::other("Snapshot byte budget exceeded"));
                }
                file.write_all(&buffer[..n])?;
            }
            file.sync_all()?;
            let hash = digest(&output, size, cancelled)?;
            if hash != digest(&source, size, cancelled)?
                || permissions(&source)? != original_permissions
            {
                return Err(io::Error::other("Snapshot source changed"));
            }
            entries.push(Entry {
                relative: relative.clone(),
                hash,
                size,
                permissions: original_permissions,
            });
        }
        if inventory(&target, cancelled)? != before {
            return Err(io::Error::other("Snapshot inventory changed"));
        }
        for entry in &entries {
            if digest(&target.join(&entry.relative), entry.size, cancelled)? != entry.hash
                || permissions(&target.join(&entry.relative))? != entry.permissions
            {
                return Err(io::Error::other("Snapshot source changed during capture"));
            }
        }
        if permissions(&target)? != root_permissions {
            return Err(io::Error::other("Snapshot root permissions changed"));
        }
        for directory in &directory_permissions {
            check_cancel(cancelled)?;
            if permissions(&target.join(&directory.relative))? != directory.permissions {
                return Err(io::Error::other("Snapshot directory permissions changed"));
            }
        }
        for (relative, directory) in before.iter().rev() {
            if *directory {
                super::safe_write::sync_directory(&payload.join(relative))?;
            }
        }
        super::safe_write::sync_directory(&payload)?;
        let evidence = serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"taskId":task_id,"targetRoot":target,"automaticReplayAllowed":false,"rootPermissions":root_permissions,"directoryPermissions":directory_permissions,"entries":entries,"directories":before.iter().filter(|(_, d)| *d).map(|(p,_)| p).collect::<Vec<_>>()})).map_err(io::Error::other)?;
        check_cancel(cancelled)?;
        super::safe_write::atomic_write(&destination.join("verified.json"), &evidence)?;
        super::safe_write::sync_directory(&storage)?;
        Ok(destination)
    }
}
impl PreSyncSnapshot for DiskSnapshot {
    fn save_pre_sync_cancellable(
        &self,
        target: &Path,
        task: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), ApiError> {
        self.capture_cancellable(target, task, cancelled)
            .map(|_| ())
            .map_err(|err| {
                let mut result = failure();
                if err.kind() == io::ErrorKind::Interrupted {
                    result.code = ErrorCode::ProcessCancelled;
                    result.message =
                        "Snapshot cancelled; partial material retained, no sync writes authorized."
                            .into();
                }
                result
            })
    }
    fn save_pre_sync(&self, target_root: &Path, task_id: &str) -> Result<(), ApiError> {
        self.capture(target_root, task_id)
            .map(|_| ())
            .map_err(|_| failure())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hash_reader_enforces_actual_size_even_for_unending_input() {
        use std::io::Cursor;
        let failure = hash_exact(io::repeat(42), 1024, &|| false).unwrap_err();
        assert!(failure.to_string().contains("grew"));
        assert!(hash_exact(Cursor::new(b"short"), 100, &|| false).is_err());
        assert_eq!(
            hash_exact(Cursor::new(b"exact"), 5, &|| false).unwrap(),
            blake3::hash(b"exact").to_hex().to_string()
        );
        assert!(hash_exact(io::empty(), u64::MAX, &|| false).is_err());
        assert_eq!(
            hash_exact(io::repeat(42), 1024, &|| true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn reopened_snapshot_verifies_payload_and_rejects_corruption_and_bad_binding() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let target = root.join("target");
        let storage = root.join("store");
        fs::create_dir_all(target.join("empty")).unwrap();
        fs::create_dir(&storage).unwrap();
        fs::write(target.join("file"), b"original").unwrap();
        let directory = DiskSnapshot {
            storage_root: storage.clone(),
        }
        .capture(&target, "task")
        .unwrap();
        let reopened = DiskSnapshot {
            storage_root: storage,
        };
        let summary = reopened.verify(&directory, &target, &|| false).unwrap();
        assert_eq!(summary.file_count, 1);
        assert_eq!(summary.total_bytes, 8);
        assert_eq!(
            reopened
                .verify(&directory, &target, &|| true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        let other = root.join("other");
        fs::create_dir(&other).unwrap();
        assert!(reopened.verify(&directory, &other, &|| false).is_err());
        fs::write(directory.join("files/file"), b"tampered").unwrap();
        assert!(reopened.verify(&directory, &target, &|| false).is_err());
        fs::write(directory.join("files/file"), b"original").unwrap();
        fs::write(directory.join("files/extra"), b"extra").unwrap();
        assert!(reopened.verify(&directory, &target, &|| false).is_err());
        fs::remove_file(directory.join("files/extra")).unwrap();
        let marker = directory.join("verified.json");
        let mut evidence: serde_json::Value =
            serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
        evidence["entries"][0]["relative"] = "../outside".into();
        fs::write(&marker, serde_json::to_vec(&evidence).unwrap()).unwrap();
        assert!(reopened.verify(&directory, &target, &|| false).is_err());
        assert_eq!(fs::read(target.join("file")).unwrap(), b"original");
    }

    #[test]
    fn cancellation_during_copy_never_publishes_verified_marker() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let target = root.join("target");
        let storage = root.join("storage");
        fs::create_dir(&target).unwrap();
        fs::create_dir(&storage).unwrap();
        fs::write(target.join("large"), vec![42; 256 * 1024]).unwrap();
        let provider = DiskSnapshot {
            storage_root: storage.clone(),
        };
        let checks = std::cell::Cell::new(0);
        let error = provider
            .capture_cancellable(&target, "task", &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 7
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        let partial = fs::read_dir(storage)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(!partial.join("verified.json").exists());
        assert_eq!(
            fs::read(target.join("large")).unwrap(),
            vec![42; 256 * 1024]
        );
    }

    #[test]
    fn captures_target_bytes_empty_directories_and_excludes_internal_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let target = root.join("target");
        let storage = root.join("snapshots");
        fs::create_dir_all(target.join("empty")).unwrap();
        fs::create_dir(&storage).unwrap();
        fs::create_dir(target.join(".git")).unwrap();
        fs::write(target.join(".git/config"), b"private metadata").unwrap();
        fs::write(target.join("file"), b"original target").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(target.join("file"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let provider = DiskSnapshot {
            storage_root: storage,
        };
        let snapshot = provider.capture(&target, "task").unwrap();
        assert_eq!(
            fs::read(snapshot.join("files/file")).unwrap(),
            b"original target"
        );
        assert!(snapshot.join("files/empty").is_dir());
        assert!(!snapshot.join("files/.git").exists());
        assert!(snapshot.join("verified.json").exists());
        #[cfg(unix)]
        {
            let evidence: serde_json::Value =
                serde_json::from_slice(&fs::read(snapshot.join("verified.json")).unwrap()).unwrap();
            assert_eq!(evidence["entries"][0]["permissions"]["unixMode"], 0o755);
            assert_eq!(evidence["directoryPermissions"][0]["relative"], "empty");
            assert_eq!(
                evidence["directoryPermissions"][0]["permissions"]["unixMode"],
                permissions(&target.join("empty"))
                    .unwrap()
                    .unix_mode
                    .unwrap()
            );
            assert_eq!(
                evidence["rootPermissions"]["unixMode"],
                permissions(&target).unwrap().unix_mode.unwrap()
            );
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(snapshot.join("files/file"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        fs::write(target.join("file"), b"changed").unwrap();
        assert_eq!(
            fs::read(snapshot.join("files/file")).unwrap(),
            b"original target"
        );
        assert!(DiskSnapshot {
            storage_root: target.clone()
        }
        .capture(&target, "task")
        .is_err());
    }
}
