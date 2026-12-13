//! Exclusive, same-directory staging. This prevents predictable-temp collisions;
//! it is not a replacement for resource locking or a durable transaction journal.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use uuid::Uuid;

/// On Unix, successful return includes syncing the parent directory entry.
/// An error after rename does NOT imply that the destination is unchanged.
/// Other platforms retain file-sync + rename semantics, not directory durability.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_with_directory_sync(path, bytes, sync_directory)
}

/// Create a new directory with owner-only Unix permissions.
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path)
}

pub fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let metadata = fs::symlink_metadata(path)?;
        if crate::security::workspace_path::is_link_like(&metadata) || !metadata.is_dir() {
            return Err(io::Error::other(
                "Directory sync requires a plain directory",
            ));
        }
        fs::File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        // No portable std directory handle/flush implementation. Do not claim
        // Unix-level directory persistence on these platforms.
        let _ = path;
        Ok(())
    }
}

fn atomic_write_with_directory_sync(
    path: &Path,
    bytes: &[u8],
    sync_parent: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing parent"))?;
    let permissions = match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if crate::security::workspace_path::is_link_like(&metadata) || !metadata.is_file() {
                return Err(io::Error::other(
                    "Refusing to replace a link or non-regular file",
                ));
            }
            Some(metadata.permissions())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let temporary = parent.join(format!(".vibegui-write-{}", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let result = (|| {
        file.write_all(bytes)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        sync_parent(parent)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Flush both directory entries after a successful rename. Callers must first
/// journal the mutation: flush can fail even though rename already happened.
pub fn sync_rename_parents(from: &Path, to: &Path) -> io::Result<()> {
    let source = from
        .parent()
        .ok_or_else(|| io::Error::other("Missing source parent"))?;
    let target = to
        .parent()
        .ok_or_else(|| io::Error::other("Missing target parent"))?;
    sync_directory(source)?;
    if source != target {
        sync_directory(target)?;
    }
    Ok(())
}

/// Create and persist each missing directory link, from existing ancestor down.
pub fn create_directories(path: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(meta) => {
                if crate::security::workspace_path::is_link_like(&meta) || !meta.is_dir() {
                    return Err(io::Error::other("Unsafe directory chain"));
                }
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => missing.push(ancestor),
            Err(err) => return Err(err),
        }
    }
    for directory in missing.into_iter().rev() {
        fs::create_dir(directory)?;
        sync_directory(directory)?;
        if let Some(parent) = directory.parent() {
            sync_directory(parent)?;
        }
    }
    Ok(())
}

/// Only a missing file means there is no previous content. Permission and I/O
/// errors must abort before mutation, never turn an existing file into a creation.
pub fn read_previous(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_flush_failure_reports_error_after_replacement_without_deleting_target() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("recovery.json");
        fs::write(&target, b"old").unwrap();
        let result = atomic_write_with_directory_sync(&target, b"new", |parent| {
            assert_eq!(parent, root.path());
            assert_eq!(fs::read(&target).unwrap(), b"new");
            Err(io::Error::other("injected directory flush failure"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn directory_flush_rejects_files_and_links() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("file");
        fs::write(&file, b"keep").unwrap();
        assert!(sync_directory(&file).is_err());
        let link = root.path().join("link");
        std::os::unix::fs::symlink(root.path(), &link).unwrap();
        assert!(sync_directory(&link).is_err());
        assert!(sync_directory(root.path()).is_ok());
    }

    #[test]
    fn does_not_overwrite_legacy_temporary_file() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("package.json");
        let legacy = root.path().join("package.vibegui.tmp");
        fs::write(&legacy, b"keep").unwrap();
        atomic_write(&target, b"new").unwrap();
        assert_eq!(fs::read(target).unwrap(), b"new");
        assert_eq!(fs::read(legacy).unwrap(), b"keep");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn replacement_preserves_executable_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("script");
        fs::write(&target, b"old").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        atomic_write(&target, b"new").unwrap();
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }

    #[cfg(unix)]
    #[test]
    fn destination_symlink_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("original");
        let link = root.path().join("link");
        fs::write(&original, b"keep").unwrap();
        std::os::unix::fs::symlink(&original, &link).unwrap();
        assert!(atomic_write(&link, b"replace").is_err());
        assert_eq!(fs::read(original).unwrap(), b"keep");
        assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink());
    }

    #[test]
    fn backup_errors_are_not_missing_files() {
        let root = tempfile::tempdir().unwrap();
        assert!(read_previous(root.path()).is_err());
        assert_eq!(read_previous(&root.path().join("missing")).unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn legacy_temp_symlink_cannot_redirect_write() {
        let root = tempfile::tempdir().unwrap();
        let external = root.path().join("external");
        fs::write(&external, b"keep").unwrap();
        std::os::unix::fs::symlink(&external, root.path().join("package.vibegui.tmp")).unwrap();
        atomic_write(&root.path().join("package.json"), b"new").unwrap();
        assert_eq!(fs::read(external).unwrap(), b"keep");
    }
}
