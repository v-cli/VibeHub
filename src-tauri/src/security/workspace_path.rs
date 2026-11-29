use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
pub enum PathSecurityError {
    Canonicalize { path: PathBuf, source: io::Error },
    OutsideRoot { path: PathBuf, root: PathBuf },
    Traversal(PathBuf),
}

impl fmt::Display for PathSecurityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canonicalize { path, source } => {
                write!(f, "cannot canonicalize {}: {source}", path.display())
            }
            Self::OutsideRoot { path, root } => write!(
                f,
                "{} resolves outside workspace root {}",
                path.display(),
                root.display()
            ),
            Self::Traversal(path) => write!(f, "path traversal is not allowed: {}", path.display()),
        }
    }
}

impl std::error::Error for PathSecurityError {}

/// Keeps the configured display path separate from the canonical path used for
/// security comparisons. Construction fails closed when canonicalization fails.
#[derive(Debug, Clone)]
pub struct WorkspacePathPolicy {
    display_root: PathBuf,
    canonical_root: PathBuf,
    comparison_root: Vec<String>,
}

impl WorkspacePathPolicy {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, PathSecurityError> {
        let display_root = root.as_ref().to_path_buf();
        let canonical_root =
            fs::canonicalize(&display_root).map_err(|source| PathSecurityError::Canonicalize {
                path: display_root.clone(),
                source,
            })?;
        let comparison_root = comparison_components(&canonical_root);
        Ok(Self {
            display_root,
            canonical_root,
            comparison_root,
        })
    }

    pub fn display_root(&self) -> &Path {
        &self.display_root
    }

    pub fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }

    /// Resolves an existing path and verifies containment component-by-component.
    /// A plain string prefix is deliberately never used.
    pub fn resolve_existing(&self, path: impl AsRef<Path>) -> Result<PathBuf, PathSecurityError> {
        let path = path.as_ref();
        if path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        {
            return Err(PathSecurityError::Traversal(path.to_path_buf()));
        }
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.display_root.join(path)
        };
        let canonical =
            fs::canonicalize(&candidate).map_err(|source| PathSecurityError::Canonicalize {
                path: candidate.clone(),
                source,
            })?;
        let components = comparison_components(&canonical);
        if !component_prefix(&self.comparison_root, &components) {
            return Err(PathSecurityError::OutsideRoot {
                path: candidate,
                root: self.display_root.clone(),
            });
        }
        Ok(canonical)
    }

    pub fn contains_existing(&self, path: impl AsRef<Path>) -> bool {
        self.resolve_existing(path).is_ok()
    }
}

fn component_prefix(root: &[String], candidate: &[String]) -> bool {
    candidate.len() >= root.len() && root.iter().zip(candidate).all(|(a, b)| a == b)
}

fn comparison_components(path: &Path) -> Vec<String> {
    path.components()
        .map(|component| {
            let value = component.as_os_str().to_string_lossy();
            if cfg!(windows) {
                value.to_lowercase()
            } else {
                value.into_owned()
            }
        })
        .collect()
}

/// Returns true for symbolic links and, on Windows, all reparse points
/// (including junctions). Call this on `symlink_metadata`, before following it.
pub fn is_link_like(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn sibling_with_same_string_prefix_is_not_inside() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("work");
        let sibling = temp.path().join("work-evil");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        let policy = WorkspacePathPolicy::new(&root).unwrap();
        assert!(!policy.contains_existing(&sibling));
    }

    #[test]
    fn traversal_is_rejected_even_if_it_would_resolve_inside() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("child")).unwrap();
        let policy = WorkspacePathPolicy::new(temp.path()).unwrap();
        assert!(matches!(
            policy.resolve_existing(Path::new("child").join("..").join("child")),
            Err(PathSecurityError::Traversal(_))
        ));
    }

    #[test]
    fn canonicalization_failure_is_not_safe() {
        let temp = tempfile::tempdir().unwrap();
        let policy = WorkspacePathPolicy::new(temp.path()).unwrap();
        assert!(!policy.contains_existing(temp.path().join("missing")));
    }
}
