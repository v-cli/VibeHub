//! Process-wide, fail-fast exclusion for sync and recovery inspection.
//! Parent scopes intentionally serialize sibling destinations whose staging
//! catalogs overlap. Unix additionally locks directory handles: exclusive scope
//! locks and shared ancestor locks coordinate participating processes.
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

#[derive(Default)]
struct Registry {
    next: u64,
    held: Vec<(u64, Vec<PathBuf>)>,
}
static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
pub struct SyncLease {
    id: u64,
    _directories: Vec<std::fs::File>,
}

pub fn acquire(roots: &[&Path]) -> Result<SyncLease, &'static str> {
    if roots.is_empty() {
        return Err("No sync lock roots supplied");
    }
    let mut scopes = Vec::new();
    for root in roots {
        let canonical = root
            .canonicalize()
            .map_err(|_| "Sync lock root unavailable")?;
        if !canonical.is_dir() {
            return Err("Sync lock root is not a directory");
        }
        scopes.push(canonical.parent().unwrap_or(&canonical).to_path_buf());
    }
    scopes.sort();
    scopes.dedup();
    let all = scopes.clone();
    scopes.retain(|scope| {
        !all.iter()
            .any(|other| other != scope && scope.starts_with(other))
    });
    let mut registry = REGISTRY
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "Sync lock registry unavailable")?;
    if registry
        .held
        .iter()
        .any(|(_, held)| overlaps(held, &scopes))
    {
        return Err("Overlapping sync or recovery review is already running");
    }
    let id = registry
        .next
        .checked_add(1)
        .ok_or("Sync lock identifier exhausted")?;
    let directories = lock_directories(&scopes)?;
    registry.next = id;
    registry.held.push((id, scopes));
    Ok(SyncLease {
        id,
        _directories: directories,
    })
}
#[cfg(unix)]
fn lock_directories(scopes: &[PathBuf]) -> Result<Vec<std::fs::File>, &'static str> {
    use std::os::fd::AsRawFd;
    let mut paths = std::collections::BTreeMap::new();
    for scope in scopes {
        for ancestor in scope.ancestors() {
            paths.entry(ancestor.to_path_buf()).or_insert(false);
        }
        paths.insert(scope.clone(), true);
    }
    let mut handles = Vec::new();
    for (path, exclusive) in paths {
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|_| "Lock directory unavailable")?;
        if crate::security::workspace_path::is_link_like(&metadata) || !metadata.is_dir() {
            return Err("Lock scope is not a plain directory");
        }
        let file = std::fs::File::open(&path).map_err(|_| "Cannot open lock directory")?;
        // SAFETY: a valid owned fd is passed; flock does not retain pointers.
        let result = unsafe {
            libc::flock(
                file.as_raw_fd(),
                libc::LOCK_NB
                    | if exclusive {
                        libc::LOCK_EX
                    } else {
                        libc::LOCK_SH
                    },
            )
        };
        if result != 0 {
            return Err("Cross-process sync lock unavailable or busy");
        }
        handles.push(file);
    }
    Ok(handles)
}
#[cfg(not(unix))]
fn lock_directories(_: &[PathBuf]) -> Result<Vec<std::fs::File>, &'static str> {
    Err("Cross-process sync locking is not implemented on this platform")
}

fn overlaps(left: &[PathBuf], right: &[PathBuf]) -> bool {
    left.iter()
        .any(|a| right.iter().any(|b| a.starts_with(b) || b.starts_with(a)))
}
impl Drop for SyncLease {
    fn drop(&mut self) {
        if let Ok(mut registry) = REGISTRY.get_or_init(Default::default).lock() {
            registry.held.retain(|(id, _)| *id != self.id);
        }
    }
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn child_process_lock_probe() {
        let Some(path) = std::env::var_os("VIBE_TEST_LOCK_ROOT") else {
            return;
        };
        assert!(acquire(&[Path::new(&path)]).is_err());
    }
    #[test]
    fn independent_process_cannot_lock_nested_scope() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        let nested = temp.path().join("nested/target");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        let lease = acquire(&[&a]).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "services::sync_lock::tests::child_process_lock_probe",
            ])
            .env("VIBE_TEST_LOCK_ROOT", &nested)
            .status()
            .unwrap();
        assert!(status.success());
        drop(lease);
        assert!(acquire(&[&nested]).is_ok());
    }
    #[test]
    fn rejects_overlapping_scopes_and_releases_on_drop() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        let b = temp.path().join("b/nested");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let lease = acquire(&[&a]).unwrap();
        assert!(acquire(&[&b]).is_err());
        assert!(std::thread::scope(|scope| scope
            .spawn(|| acquire(&[&a]).is_err())
            .join()
            .unwrap()));
        drop(lease);
        assert!(acquire(&[&b]).is_ok());
    }
    #[test]
    fn rejects_missing_roots_without_reserving_any_scope() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        std::fs::create_dir(&a).unwrap();
        assert!(acquire(&[&a, &temp.path().join("missing")]).is_err());
        assert!(acquire(&[&a]).is_ok());
    }
}
