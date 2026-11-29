use crate::domain::workspace::{
    DiscoveredProject, ProjectKind, WorkspaceRoot, WorkspaceScanProgress, WorkspaceScanResult,
    WorkspaceScanStats, WorkspaceWarning,
};
use crate::security::workspace_path::{is_link_like, WorkspacePathPolicy};
use globset::{Glob, GlobSet, GlobSetBuilder};
use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Instant, UNIX_EPOCH};

#[derive(Debug, Clone, Default)]
pub struct ScanCancellationToken(Arc<AtomicBool>);

impl ScanCancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WorkspaceScanOptions {
    /// Emit progress after this many visited/skipped entries. Zero disables it.
    pub progress_batch_size: u64,
}

impl Default for WorkspaceScanOptions {
    fn default() -> Self {
        Self {
            progress_batch_size: 128,
        }
    }
}

#[derive(Debug)]
pub enum WorkspaceScanError {
    Disabled,
    InvalidRoot(String),
    InvalidExcludePattern { pattern: String, message: String },
}

impl fmt::Display for WorkspaceScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => write!(f, "workspace root is disabled"),
            Self::InvalidRoot(message) => write!(f, "invalid workspace root: {message}"),
            Self::InvalidExcludePattern { pattern, message } => {
                write!(f, "invalid exclude pattern {pattern:?}: {message}")
            }
        }
    }
}

impl std::error::Error for WorkspaceScanError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerState {
    Absent,
    Present,
    Unsafe,
}

/// Keeps VibeVersion layout knowledge behind one boundary. A future vv adapter
/// can replace this detector without spreading marker names through the scanner.
pub trait VvProjectDetector: Send + Sync {
    fn detect(&self, project: &Path) -> io::Result<MarkerState>;
}

#[derive(Debug, Default)]
pub struct DefaultVvProjectDetector;

impl VvProjectDetector for DefaultVvProjectDetector {
    fn detect(&self, project: &Path) -> io::Result<MarkerState> {
        let marker = project.join(".vv");
        let metadata = match fs::symlink_metadata(&marker) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(MarkerState::Absent)
            }
            Err(error) => return Err(error),
        };
        if is_link_like(&metadata) || !metadata.is_dir() {
            Ok(MarkerState::Unsafe)
        } else {
            Ok(MarkerState::Present)
        }
    }
}

/// Object-safe boundary for Task/IPC integration and repository-free mocks.
pub trait WorkspaceScanService: Send + Sync {
    fn scan_workspace(
        &self,
        root: &WorkspaceRoot,
        options: WorkspaceScanOptions,
        cancellation: &ScanCancellationToken,
        progress: &mut dyn FnMut(WorkspaceScanProgress),
    ) -> Result<WorkspaceScanResult, WorkspaceScanError>;
}

pub struct WorkspaceScanner<D = DefaultVvProjectDetector> {
    vv_detector: D,
}

impl Default for WorkspaceScanner<DefaultVvProjectDetector> {
    fn default() -> Self {
        Self {
            vv_detector: DefaultVvProjectDetector,
        }
    }
}

impl<D: VvProjectDetector> WorkspaceScanService for WorkspaceScanner<D> {
    fn scan_workspace(
        &self,
        root: &WorkspaceRoot,
        options: WorkspaceScanOptions,
        cancellation: &ScanCancellationToken,
        progress: &mut dyn FnMut(WorkspaceScanProgress),
    ) -> Result<WorkspaceScanResult, WorkspaceScanError> {
        self.scan_with_progress(root, options, cancellation, progress)
    }
}

impl<D: VvProjectDetector> WorkspaceScanner<D> {
    pub fn new(vv_detector: D) -> Self {
        Self { vv_detector }
    }

    pub fn scan(
        &self,
        root: &WorkspaceRoot,
        cancellation: &ScanCancellationToken,
    ) -> Result<WorkspaceScanResult, WorkspaceScanError> {
        self.scan_with_progress(root, WorkspaceScanOptions::default(), cancellation, |_| {})
    }

    pub fn scan_with_progress<F>(
        &self,
        root: &WorkspaceRoot,
        options: WorkspaceScanOptions,
        cancellation: &ScanCancellationToken,
        mut progress: F,
    ) -> Result<WorkspaceScanResult, WorkspaceScanError>
    where
        F: FnMut(WorkspaceScanProgress),
    {
        if !root.enabled {
            return Err(WorkspaceScanError::Disabled);
        }
        let started = Instant::now();
        let policy = WorkspacePathPolicy::new(&root.path)
            .map_err(|error| WorkspaceScanError::InvalidRoot(error.to_string()))?;
        let excludes = compile_excludes(&root.exclude_patterns)?;
        if root.scan_depth == 0 {
            return Ok(WorkspaceScanResult {
                projects: Vec::new(),
                warnings: Vec::new(),
                stats: WorkspaceScanStats {
                    elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                    ..WorkspaceScanStats::default()
                },
                cancelled: cancellation.is_cancelled(),
            });
        }
        let mut state = ScanState::default();
        // A workspace may be either a container of projects or a project
        // directory itself. Previously only child directories were inspected,
        // so registering an existing Git repository as a Git workspace indexed
        // its source folders as plain projects but never indexed the repository.
        let (root_kind, root_warnings, root_has_marker) = self.detect_project(&root.path, &policy);
        if root_has_marker {
            state.stats.candidate_projects += 1;
            state.stats.warnings += root_warnings.len() as u64;
            state.projects.push(DiscoveredProject {
                id: None,
                workspace_root_id: root.id.clone(),
                name: root
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| root.name.clone()),
                path: root.path.clone(),
                kind: root_kind,
                last_modified_at: fs::metadata(&root.path)
                    .ok()
                    .and_then(|metadata| modified_millis(&metadata)),
                warnings: root_warnings,
            });
        }
        let mut queue = VecDeque::from([(root.path.clone(), 0usize)]);
        let mut visited = HashSet::from([comparison_key(policy.canonical_root())]);
        let mut work_since_progress = 0u64;

        while let Some((directory, depth)) = queue.pop_front() {
            if cancellation.is_cancelled() {
                state.cancelled = true;
                break;
            }
            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) => {
                    state.warn("DIRECTORY_UNREADABLE", error.to_string(), Some(directory));
                    continue;
                }
            };
            state.stats.directories += 1;

            for entry in entries {
                if cancellation.is_cancelled() {
                    state.cancelled = true;
                    break;
                }
                work_since_progress += 1;
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        state.stats.skipped += 1;
                        state.warn(
                            "DIRECTORY_ENTRY_UNREADABLE",
                            error.to_string(),
                            Some(directory.clone()),
                        );
                        continue;
                    }
                };
                let path = entry.path();
                let relative = path.strip_prefix(&root.path).unwrap_or(&path);
                if is_excluded(&excludes, relative) {
                    state.stats.skipped += 1;
                    maybe_progress(
                        &mut progress,
                        options,
                        &state,
                        &path,
                        &mut work_since_progress,
                    );
                    continue;
                }
                // Metadata stores are inspected as markers, never traversed.
                if is_internal_marker(&entry.file_name()) {
                    state.stats.skipped += 1;
                    continue;
                }
                let link_metadata = match fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        state.stats.skipped += 1;
                        state.warn("METADATA_UNREADABLE", error.to_string(), Some(path));
                        continue;
                    }
                };
                let link_like = is_link_like(&link_metadata);
                if link_like && !root.follow_symlinks {
                    state.stats.skipped += 1;
                    state.warn(
                        "LINK_SKIPPED",
                        "symbolic link or reparse point was not followed",
                        Some(path),
                    );
                    continue;
                }
                let canonical = match policy.resolve_existing(&path) {
                    Ok(canonical) => canonical,
                    Err(error) => {
                        state.stats.skipped += 1;
                        state.warn("PATH_OUTSIDE_ROOT", error.to_string(), Some(path));
                        continue;
                    }
                };
                let metadata = match fs::metadata(&canonical) {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        state.stats.skipped += 1;
                        state.warn("METADATA_UNREADABLE", error.to_string(), Some(path));
                        continue;
                    }
                };
                if !metadata.is_dir() {
                    maybe_progress(
                        &mut progress,
                        options,
                        &state,
                        &path,
                        &mut work_since_progress,
                    );
                    continue;
                }

                let key = comparison_key(&canonical);
                if !visited.insert(key) {
                    state.stats.skipped += 1;
                    state.warn(
                        "DIRECTORY_CYCLE_SKIPPED",
                        "directory was already visited",
                        Some(path.clone()),
                    );
                    continue;
                }

                let child_depth = depth + 1;
                let (kind, project_warnings, has_marker) = self.detect_project(&path, &policy);
                // Direct children are plain project candidates when the root is a
                // container. If the root is itself a project, only nested explicit
                // Git/vv markers are projects; source directories are not.
                if (!root_has_marker && child_depth == 1) || has_marker {
                    state.stats.candidate_projects += 1;
                    state.stats.warnings += project_warnings.len() as u64;
                    state.projects.push(DiscoveredProject {
                        id: None,
                        workspace_root_id: root.id.clone(),
                        name: entry.file_name().to_string_lossy().into_owned(),
                        path: path.clone(),
                        kind,
                        last_modified_at: modified_millis(&metadata),
                        warnings: project_warnings,
                    });
                }

                if child_depth < root.scan_depth {
                    queue.push_back((path.clone(), child_depth));
                } else if child_depth >= root.scan_depth {
                    state.stats.skipped += 1;
                }
                maybe_progress(
                    &mut progress,
                    options,
                    &state,
                    &path,
                    &mut work_since_progress,
                );
            }
            if state.cancelled {
                break;
            }
        }

        state.stats.elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        if work_since_progress > 0 {
            let current = root.path.clone();
            progress(state.progress(current));
        }
        Ok(WorkspaceScanResult {
            projects: state.projects,
            warnings: state.warnings,
            stats: state.stats,
            cancelled: state.cancelled,
        })
    }

    fn detect_project(
        &self,
        project: &Path,
        policy: &WorkspacePathPolicy,
    ) -> (ProjectKind, Vec<WorkspaceWarning>, bool) {
        let mut warnings = Vec::new();
        let git = detect_git(project, policy, &mut warnings);
        let vv = match self.vv_detector.detect(project) {
            Ok(MarkerState::Present) => true,
            Ok(MarkerState::Unsafe) => {
                warnings.push(warning(
                    "UNSAFE_VV_MARKER",
                    "vv marker is a link or is not a directory",
                    Some(project.join(".vv")),
                ));
                false
            }
            Ok(MarkerState::Absent) => false,
            Err(error) => {
                warnings.push(warning(
                    "VV_MARKER_UNREADABLE",
                    error.to_string(),
                    Some(project.join(".vv")),
                ));
                false
            }
        };
        let kind = match (git, vv) {
            (true, true) => ProjectKind::GitAndVv,
            (true, false) => ProjectKind::Git,
            (false, true) => ProjectKind::Vv,
            (false, false) => ProjectKind::Plain,
        };
        (kind, warnings, git || vv)
    }
}

#[derive(Default)]
struct ScanState {
    projects: Vec<DiscoveredProject>,
    warnings: Vec<WorkspaceWarning>,
    stats: WorkspaceScanStats,
    cancelled: bool,
}

impl ScanState {
    fn warn(&mut self, code: &str, message: impl Into<String>, path: Option<PathBuf>) {
        self.stats.warnings += 1;
        self.warnings.push(warning(code, message, path));
    }

    fn progress(&self, current_path: PathBuf) -> WorkspaceScanProgress {
        WorkspaceScanProgress {
            directories: self.stats.directories,
            candidate_projects: self.stats.candidate_projects,
            skipped: self.stats.skipped,
            warnings: self.stats.warnings,
            current_path,
        }
    }
}

fn warning(code: &str, message: impl Into<String>, path: Option<PathBuf>) -> WorkspaceWarning {
    WorkspaceWarning {
        code: code.to_owned(),
        message: message.into(),
        path,
    }
}

fn compile_excludes(patterns: &[String]) -> Result<GlobSet, WorkspaceScanError> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let normalized = pattern.replace('\\', "/");
        let glob =
            Glob::new(&normalized).map_err(|error| WorkspaceScanError::InvalidExcludePattern {
                pattern: pattern.clone(),
                message: error.to_string(),
            })?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|error| WorkspaceScanError::InvalidExcludePattern {
            pattern: "<set>".to_owned(),
            message: error.to_string(),
        })
}

fn is_excluded(excludes: &GlobSet, relative: &Path) -> bool {
    let normalized = relative.to_string_lossy().replace('\\', "/");
    let directory_form = format!("{normalized}/");
    excludes.is_match(&normalized)
        || excludes.is_match(&directory_form)
        || relative
            .file_name()
            .is_some_and(|name| excludes.is_match(name.to_string_lossy().as_ref()))
}

fn is_internal_marker(name: &std::ffi::OsStr) -> bool {
    name == ".git" || name == ".vv"
}

fn detect_git(
    project: &Path,
    policy: &WorkspacePathPolicy,
    warnings: &mut Vec<WorkspaceWarning>,
) -> bool {
    let marker = project.join(".git");
    let metadata = match fs::symlink_metadata(&marker) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        Err(error) => {
            warnings.push(warning(
                "GIT_MARKER_UNREADABLE",
                error.to_string(),
                Some(marker),
            ));
            return false;
        }
    };
    if is_link_like(&metadata) {
        warnings.push(warning(
            "UNSAFE_GIT_MARKER",
            ".git links and reparse points are not trusted",
            Some(marker),
        ));
        return false;
    }

    let git_dir = if metadata.is_dir() {
        marker.clone()
    } else if metadata.is_file() {
        match read_gitdir_pointer(&marker, project, policy) {
            Ok(path) => path,
            Err(message) => {
                warnings.push(warning("INVALID_GIT_FILE", message, Some(marker)));
                return false;
            }
        }
    } else {
        warnings.push(warning(
            "INVALID_GIT_MARKER",
            ".git has an unsupported file type",
            Some(marker),
        ));
        return false;
    };

    let head = git_dir.join("HEAD");
    match fs::symlink_metadata(&head) {
        Ok(head_metadata) if head_metadata.is_file() && !is_link_like(&head_metadata) => {
            warnings.push(warning(
                "GIT_REPOSITORY_UNVERIFIED",
                "Git layout was detected but has not been verified by a trusted Git executable",
                Some(project.to_path_buf()),
            ));
            true
        }
        Ok(_) => {
            warnings.push(warning(
                "INVALID_GIT_LAYOUT",
                "Git HEAD is not a regular file",
                Some(head),
            ));
            false
        }
        Err(error) => {
            warnings.push(warning("INVALID_GIT_LAYOUT", error.to_string(), Some(head)));
            false
        }
    }
}

fn read_gitdir_pointer(
    marker: &Path,
    project: &Path,
    policy: &WorkspacePathPolicy,
) -> Result<PathBuf, String> {
    let file = File::open(marker).map_err(|error| error.to_string())?;
    let mut content = String::new();
    file.take(8193)
        .read_to_string(&mut content)
        .map_err(|error| error.to_string())?;
    if content.len() > 8192 {
        return Err(".git pointer exceeds 8 KiB".to_owned());
    }
    let target = content
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ".git file does not contain a gitdir pointer".to_owned())?;
    let target = PathBuf::from(target);
    let candidate = if target.is_absolute() {
        target
    } else {
        project.join(target)
    };
    policy
        .resolve_existing(candidate)
        .map_err(|error| error.to_string())
}

fn modified_millis(metadata: &fs::Metadata) -> Option<u64> {
    metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
}

fn comparison_key(path: &Path) -> String {
    let value = path.to_string_lossy();
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value.into_owned()
    }
}

fn maybe_progress<F: FnMut(WorkspaceScanProgress)>(
    callback: &mut F,
    options: WorkspaceScanOptions,
    state: &ScanState,
    path: &Path,
    work: &mut u64,
) {
    if options.progress_batch_size > 0 && *work >= options.progress_batch_size {
        callback(state.progress(path.to_path_buf()));
        *work = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::workspace::{WorkspacePlatform, WorkspaceRootType};
    use std::fs;

    fn root(path: &Path, root_type: WorkspaceRootType) -> WorkspaceRoot {
        WorkspaceRoot {
            id: "workspace".to_owned(),
            name: "Workspace".to_owned(),
            root_type,
            path: path.to_path_buf(),
            platform: WorkspacePlatform::current(),
            scan_depth: 1,
            follow_symlinks: false,
            exclude_patterns: Vec::new(),
            enabled: true,
            last_scanned_at: None,
        }
    }

    fn make_git_repository(path: &Path) {
        fs::create_dir_all(path.join(".git")).unwrap();
        fs::write(path.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    }

    #[test]
    fn indexes_a_git_workspace_when_the_root_is_the_repository() {
        let directory = tempfile::tempdir().unwrap();
        make_git_repository(directory.path());
        fs::create_dir(directory.path().join("src")).unwrap();

        let result = WorkspaceScanner::default()
            .scan(
                &root(directory.path(), WorkspaceRootType::Git),
                &ScanCancellationToken::new(),
            )
            .unwrap();

        assert_eq!(result.projects.len(), 1);
        assert_eq!(result.projects[0].path, directory.path());
        assert_eq!(result.projects[0].kind, ProjectKind::Git);
    }

    #[test]
    fn still_indexes_direct_children_when_the_root_is_a_container() {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("app");
        fs::create_dir(&repository).unwrap();
        make_git_repository(&repository);

        let result = WorkspaceScanner::default()
            .scan(
                &root(directory.path(), WorkspaceRootType::Git),
                &ScanCancellationToken::new(),
            )
            .unwrap();

        assert_eq!(result.projects.len(), 1);
        assert_eq!(result.projects[0].path, repository);
        assert_eq!(result.projects[0].kind, ProjectKind::Git);
    }
}
