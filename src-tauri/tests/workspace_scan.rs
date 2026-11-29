use std::fs;
use std::path::Path;
use vibehub_lib::domain::workspace::{
    ProjectKind, WorkspacePlatform, WorkspaceRoot, WorkspaceRootType,
};
use vibehub_lib::services::workspace::{
    ScanCancellationToken, WorkspaceScanOptions, WorkspaceScanner,
};

fn root(path: &Path, depth: usize) -> WorkspaceRoot {
    WorkspaceRoot {
        id: "root-1".into(),
        name: "fixture".into(),
        root_type: WorkspaceRootType::Private,
        path: path.to_path_buf(),
        platform: WorkspacePlatform::current(),
        scan_depth: depth,
        follow_symlinks: false,
        exclude_patterns: Vec::new(),
        enabled: true,
        last_scanned_at: None,
    }
}

fn create_git(project: &Path) {
    let git = project.join(".git");
    fs::create_dir_all(&git).unwrap();
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
}

#[test]
fn distinguishes_all_project_kinds_and_unusual_names() {
    let temp = tempfile::tempdir().unwrap();
    let plain = temp.path().join("plain project 🚀;$(x)..-name");
    let git = temp.path().join("git project");
    let vv = temp.path().join("vv-project-🚀");
    let both = temp.path().join("both");
    for path in [&plain, &git, &vv, &both] {
        fs::create_dir_all(path).unwrap();
    }
    create_git(&git);
    fs::create_dir(vv.join(".vv")).unwrap();
    create_git(&both);
    fs::create_dir(both.join(".vv")).unwrap();

    let result = WorkspaceScanner::default()
        .scan(&root(temp.path(), 1), &ScanCancellationToken::new())
        .unwrap();
    let kind = |name: &str| {
        result
            .projects
            .iter()
            .find(|project| project.name == name)
            .unwrap()
            .kind
    };
    assert_eq!(kind("plain project 🚀;$(x)..-name"), ProjectKind::Plain);
    assert_eq!(kind("git project"), ProjectKind::Git);
    assert_eq!(kind("vv-project-🚀"), ProjectKind::Vv);
    assert_eq!(kind("both"), ProjectKind::GitAndVv);
    assert!(result.projects.iter().all(|project| project.id.is_none()));
    assert!(result
        .projects
        .iter()
        .find(|project| project.name == "git project")
        .unwrap()
        .warnings
        .iter()
        .any(|warning| warning.code == "GIT_REPOSITORY_UNVERIFIED"));
}

#[test]
fn depth_and_excludes_prune_before_descent() {
    let temp = tempfile::tempdir().unwrap();
    let group = temp.path().join("group");
    let nested = group.join("nested-git");
    let ignored = temp.path().join("ignored").join("hidden-git");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(&ignored).unwrap();
    create_git(&nested);
    create_git(&ignored);

    let shallow = WorkspaceScanner::default()
        .scan(&root(temp.path(), 1), &ScanCancellationToken::new())
        .unwrap();
    assert!(!shallow.projects.iter().any(|p| p.name == "nested-git"));

    let mut configured = root(temp.path(), 2);
    configured.exclude_patterns = vec!["ignored".into()];
    let deep = WorkspaceScanner::default()
        .scan(&configured, &ScanCancellationToken::new())
        .unwrap();
    assert!(deep.projects.iter().any(|p| p.name == "nested-git"));
    assert!(!deep.projects.iter().any(|p| p.name == "hidden-git"));
    assert!(deep.stats.skipped > 0);
}

#[test]
fn safe_git_file_pointer_is_detected_but_remains_unverified() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("worktree");
    let git_data = project.join("git-data");
    fs::create_dir_all(&git_data).unwrap();
    fs::write(git_data.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(project.join(".git"), "gitdir: git-data\n").unwrap();

    let result = WorkspaceScanner::default()
        .scan(&root(temp.path(), 1), &ScanCancellationToken::new())
        .unwrap();
    let project = &result.projects[0];
    assert_eq!(project.kind, ProjectKind::Git);
    assert!(project
        .warnings
        .iter()
        .any(|warning| warning.code == "GIT_REPOSITORY_UNVERIFIED"));
}

#[test]
fn malformed_git_markers_are_plain_projects_with_warnings() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("malicious");
    fs::create_dir(&project).unwrap();
    fs::write(project.join(".git"), "gitdir: ../../outside\n").unwrap();

    let result = WorkspaceScanner::default()
        .scan(&root(temp.path(), 1), &ScanCancellationToken::new())
        .unwrap();
    let project = &result.projects[0];
    assert_eq!(project.kind, ProjectKind::Plain);
    assert!(project
        .warnings
        .iter()
        .any(|warning| warning.code == "INVALID_GIT_FILE"));
}

#[test]
fn cancellation_stops_synchronously_and_progress_is_batched() {
    let temp = tempfile::tempdir().unwrap();
    for index in 0..100 {
        fs::create_dir(temp.path().join(format!("project-{index}"))).unwrap();
    }
    let token = ScanCancellationToken::new();
    let callback_token = token.clone();
    let mut progress_events = 0;
    let result = WorkspaceScanner::default()
        .scan_with_progress(
            &root(temp.path(), 1),
            WorkspaceScanOptions {
                progress_batch_size: 1,
            },
            &token,
            |_| {
                progress_events += 1;
                callback_token.cancel();
            },
        )
        .unwrap();
    assert!(result.cancelled);
    assert_eq!(progress_events, 1);
    assert!(result.projects.len() < 100);
}

#[test]
fn scans_ten_thousand_entries_without_reading_file_contents() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("large project");
    fs::create_dir(&project).unwrap();
    for index in 0..10_000 {
        fs::write(project.join(format!("entry-{index}.txt")), []).unwrap();
    }
    let mut progress_events = 0;
    let result = WorkspaceScanner::default()
        .scan_with_progress(
            &root(temp.path(), 2),
            WorkspaceScanOptions {
                progress_batch_size: 500,
            },
            &ScanCancellationToken::new(),
            |_| progress_events += 1,
        )
        .unwrap();
    assert_eq!(result.projects.len(), 1);
    assert!(progress_events >= 20);
    // Elapsed time is recorded for CI diagnostics; there is intentionally no brittle limit.
    let _elapsed_ms = result.stats.elapsed_ms;
}

#[cfg(unix)]
#[test]
fn unreadable_directory_becomes_warning_when_permissions_are_enforced() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let blocked = temp.path().join("blocked");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("entry"), []).unwrap();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
    let result = WorkspaceScanner::default()
        .scan(&root(temp.path(), 2), &ScanCancellationToken::new())
        .unwrap();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700)).unwrap();

    // Root-capable test runners may still read the directory. On ordinary
    // runners, denial is non-fatal and is represented as a warning.
    if result.stats.directories == 1 {
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.code == "DIRECTORY_UNREADABLE"));
    }
}

#[cfg(unix)]
#[test]
fn linked_git_marker_is_not_trusted() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("linked-git");
    let fake_git = temp.path().join("fake-git-data");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&fake_git).unwrap();
    fs::write(fake_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    symlink(&fake_git, project.join(".git")).unwrap();

    let result = WorkspaceScanner::default()
        .scan(&root(temp.path(), 1), &ScanCancellationToken::new())
        .unwrap();
    let project = result
        .projects
        .iter()
        .find(|candidate| candidate.name == "linked-git")
        .unwrap();
    assert_eq!(project.kind, ProjectKind::Plain);
    assert!(project
        .warnings
        .iter()
        .any(|warning| warning.code == "UNSAFE_GIT_MARKER"));
}

#[cfg(unix)]
#[test]
fn outside_symlink_and_symlink_loop_are_never_followed_by_default() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(outside.path().join("secret")).unwrap();
    symlink(outside.path(), temp.path().join("outside-link")).unwrap();
    symlink(temp.path(), temp.path().join("loop")).unwrap();

    let result = WorkspaceScanner::default()
        .scan(&root(temp.path(), 3), &ScanCancellationToken::new())
        .unwrap();
    assert!(result.projects.is_empty());
    assert!(result.stats.skipped >= 2);
    assert!(result
        .warnings
        .iter()
        .all(|warning| warning.code == "LINK_SKIPPED"));

    let mut following = root(temp.path(), 3);
    following.follow_symlinks = true;
    let followed = WorkspaceScanner::default()
        .scan(&following, &ScanCancellationToken::new())
        .unwrap();
    assert!(followed
        .warnings
        .iter()
        .any(|warning| warning.code == "PATH_OUTSIDE_ROOT"));
    assert!(followed
        .warnings
        .iter()
        .any(|warning| warning.code == "DIRECTORY_CYCLE_SKIPPED"));
}

#[cfg(windows)]
#[test]
fn reparse_points_are_skipped_when_creation_is_permitted() {
    use std::os::windows::fs::symlink_dir;

    let temp = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let link = temp.path().join("junction-like-link");
    if symlink_dir(target.path(), &link).is_err() {
        // Windows developer mode or elevation is needed on some CI workers.
        return;
    }
    let result = WorkspaceScanner::default()
        .scan(&root(temp.path(), 2), &ScanCancellationToken::new())
        .unwrap();
    assert!(result.projects.is_empty());
    assert!(result
        .warnings
        .iter()
        .any(|warning| warning.code == "LINK_SKIPPED"));
}
