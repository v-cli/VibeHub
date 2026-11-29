//! Headless desktop E2E evidence for the five CORE MVP scenarios.
//!
//! The harness uses only temporary directories and fake process boundaries. It never reads the
//! user's HOME, Git configuration, SSH files, credential store, or keyring.

use std::{
    collections::VecDeque,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::Value;
use tempfile::tempdir;
use uuid::Uuid;
use vibehub_lib::{
    domain::{
        sync::DiffOptions,
        workspace::{WorkspacePlatform, WorkspaceRoot, WorkspaceRootType},
        ApiResult,
    },
    error::ErrorCode,
    integration::AppState,
    repositories::{
        GitAuthMethod, GitIdentity, RemoteBinding, SigningMethod, Task, TaskRepository, TaskStatus,
        TaskTransition,
    },
    services::{
        git_network::{GitNetworkOperation, GitNetworkService},
        process_runner::{EventSink, ProcessFuture, ProcessOutput, ProcessRequest, ProcessRunner},
    },
};

fn fake_executable(root: &Path, name: &str) -> PathBuf {
    let path = root.join(if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    });
    fs::write(&path, b"fixture executable").unwrap();
    path.canonicalize().unwrap()
}

fn identity(id: &str, email: &str) -> GitIdentity {
    GitIdentity {
        id: id.to_owned(),
        name: format!("{id} identity"),
        provider: "fixture".to_owned(),
        host: "example.invalid".to_owned(),
        username: Some(id.to_owned()),
        email: Some(email.to_owned()),
        auth_method: GitAuthMethod::Ssh,
        credential_reference: None,
        ssh_host_alias: Some(format!("example-{id}")),
        commit_author_name: Some(id.to_owned()),
        commit_author_email: Some(email.to_owned()),
        signing_method: SigningMethod::None,
        signing_key_reference: None,
        created_at: "2026-08-22T00:00:00Z".to_owned(),
        updated_at: "2026-08-22T00:00:00Z".to_owned(),
    }
}

fn binding(identity_id: &str) -> RemoteBinding {
    RemoteBinding {
        id: format!("binding-{identity_id}"),
        project_id: "project-1".to_owned(),
        name: "origin".to_owned(),
        provider: "fixture".to_owned(),
        url: format!("git@example-{identity_id}:team/repository.git"),
        branch: Some("main".to_owned()),
        git_identity_id: Some(identity_id.to_owned()),
        is_default: true,
        last_fetch_at: None,
        last_push_at: None,
        created_at: "2026-08-22T00:00:00Z".to_owned(),
        updated_at: "2026-08-22T00:00:00Z".to_owned(),
    }
}

type FakeResponse = (i32, Vec<u8>, Vec<u8>);

#[derive(Default)]
struct FakeRunner {
    responses: Mutex<VecDeque<FakeResponse>>,
    requests: Mutex<Vec<Vec<OsString>>>,
}

impl FakeRunner {
    fn with(responses: Vec<(i32, &[u8], &[u8])>) -> Self {
        Self {
            responses: Mutex::new(
                responses
                    .into_iter()
                    .map(|(code, stdout, stderr)| (code, stdout.to_vec(), stderr.to_vec()))
                    .collect(),
            ),
            requests: Mutex::default(),
        }
    }
}

impl ProcessRunner for FakeRunner {
    fn run<'a>(
        &'a self,
        request: ProcessRequest,
        _event_sink: Option<EventSink>,
    ) -> ProcessFuture<'a> {
        self.requests.lock().unwrap().push(request.args.clone());
        let response = self.responses.lock().unwrap().pop_front().unwrap();
        Box::pin(async move {
            Ok(ProcessOutput {
                request_id: request.request_id,
                exit_code: Some(response.0),
                stdout: response.1,
                stderr: response.2,
                json: None,
                events: Vec::new(),
                started_at_ms: 1,
                finished_at_ms: 2,
                cancelled: false,
                timed_out: false,
                truncated: false,
                warnings: Vec::new(),
            })
        })
    }

    fn cancel(&self, _request_id: Uuid) -> bool {
        false
    }
}

#[test]
fn scenario_a_workspace_discovery_and_project_index_use_unusual_paths() {
    let temp = tempdir().unwrap();
    let root_path = temp.path().join("Private workspace 🚀;$(literal)");
    let project = root_path.join("project with spaces");
    fs::create_dir_all(project.join(".git")).unwrap();
    fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

    let state =
        AppState::open(temp.path().join("data"), temp.path().join("isolated-home")).unwrap();
    let result = state.scan_workspace_preview(WorkspaceRoot {
        id: "root-a".to_owned(),
        name: "fixture".to_owned(),
        root_type: WorkspaceRootType::Private,
        path: root_path,
        platform: WorkspacePlatform::current(),
        scan_depth: 2,
        follow_symlinks: false,
        exclude_patterns: Vec::new(),
        enabled: true,
        last_scanned_at: None,
    });
    let scan = match result {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { error, .. } => panic!("scan failed: {:?}", error.code),
    };
    assert!(scan
        .projects
        .iter()
        .any(|entry| entry.name == "project with spaces"));
}

#[test]
fn scenario_b_sensitive_env_is_excluded_from_safe_sync_preview() {
    let temp = tempdir().unwrap();
    let source = temp.path().join("Private unicode 🚀");
    let target = temp.path().join("Git target");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&target).unwrap();
    fs::write(source.join("safe.txt"), "safe").unwrap();
    fs::write(source.join(".env"), "FIXTURE_ONLY_TOKEN=not-a-real-secret").unwrap();
    let state =
        AppState::open(temp.path().join("data"), temp.path().join("isolated-home")).unwrap();
    let plan = match state.create_diff_plan(&source, &target, DiffOptions::default()) {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { error, .. } => panic!("plan failed: {:?}", error.code),
    };
    let env = plan
        .items
        .iter()
        .find(|item| item.relative_path == ".env")
        .unwrap();
    assert_eq!(format!("{:?}", env.kind), "Sensitive");
    assert!(!env.selected);
    assert!(!target.join(".env").exists());
}

#[tokio::test]
async fn scenario_c_fake_vv_snapshot_protocol_is_discovered_without_real_home() {
    let temp = tempdir().unwrap();
    let bin = temp.path().join("isolated-home/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::copy(
        env!("CARGO_BIN_EXE_process_fixture"),
        bin.join(if cfg!(windows) { "vv.exe" } else { "vv" }),
    )
    .unwrap();
    let state =
        AppState::open(temp.path().join("data"), temp.path().join("isolated-home")).unwrap();
    let tools = match state.refresh_tools(Some("vv".to_owned())).await {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { error, .. } => panic!("vv discovery failed: {:?}", error.code),
    };
    let vv = tools.iter().find(|tool| tool.id == "vv").unwrap();
    assert_eq!(vv.health, "healthy");
    assert!(vv
        .capabilities
        .iter()
        .any(|capability| capability == "status"));
}

#[tokio::test]
async fn scenario_d_personal_and_work_pushes_remain_identity_bound() {
    let temp = tempdir().unwrap();
    let git = fake_executable(temp.path(), "git-fixture");
    let work = identity("work", "work@example.test");
    let personal = identity("personal", "personal@example.test");
    let log = b"abcdef\x1fabc\x1fsafe subject\x1fwork\x1fwork@example.test\n";
    let runner = FakeRunner::with(vec![(0, log, b"")]);
    let service = GitNetworkService::new(&runner, git);
    let preview = service
        .preview(
            temp.path(),
            &binding("work"),
            &work,
            GitNetworkOperation::Push,
            Some("main"),
            false,
        )
        .await
        .unwrap();
    assert_eq!(preview.auth_identity_id, "work");

    let failure = service
        .execute(&preview, &personal, true, false)
        .await
        .unwrap_err();
    assert_eq!(failure.code, ErrorCode::SecurityBlocked);
    assert_eq!(
        runner.requests.lock().unwrap().len(),
        1,
        "cross-identity push executed"
    );
}

#[tokio::test]
async fn scenario_e_auth_failure_is_recoverable_and_diagnostics_are_redacted() {
    let temp = tempdir().unwrap();
    let git = fake_executable(temp.path(), "git-fixture");
    let work = identity("work", "work@example.test");
    let log = b"abcdef\x1fabc\x1fsafe subject\x1fwork\x1fwork@example.test\n";
    let runner = FakeRunner::with(vec![
        (0, log, b""),
        (
            128,
            b"",
            b"Authentication failed for https://fixture-user:fixture-password@example.invalid/repo",
        ),
    ]);
    let service = GitNetworkService::new(&runner, git);
    let preview = service
        .preview(
            temp.path(),
            &binding("work"),
            &work,
            GitNetworkOperation::Push,
            Some("main"),
            false,
        )
        .await
        .unwrap();
    let failure = service
        .execute(&preview, &work, true, false)
        .await
        .unwrap_err();
    assert_eq!(failure.code, ErrorCode::AuthRequired);
    let rendered = format!("{failure:?}");
    assert!(!rendered.contains("fixture-password"));
    assert!(!rendered.contains("fixture-user:"));
}

#[test]
fn restart_upgrades_database_and_recovers_interrupted_task() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let home = temp.path().join("isolated-home");
    let state = AppState::open(data.clone(), home.clone()).unwrap();
    let repository_path = data.join("vibegui.sqlite3");
    drop(state);

    let repository = vibehub_lib::repositories::SqliteRepository::open(&repository_path).unwrap();
    repository
        .create_task(&Task {
            id: "interrupted-task".to_owned(),
            request_id: "interrupted-request".to_owned(),
            task_type: "fixture".to_owned(),
            project_id: None,
            status: TaskStatus::Queued,
            risk_level: "low".to_owned(),
            progress: 0.0,
            command_preview: "fake vv hang".to_owned(),
            created_at: "2026-08-22T00:00:00Z".to_owned(),
            started_at: None,
            finished_at: None,
            error_code: None,
        })
        .unwrap();
    repository
        .transition_with_audit(
            &TaskTransition {
                task_id: "interrupted-task".to_owned(),
                next_status: TaskStatus::Running,
                progress: 0.5,
                started_at: Some("2026-08-22T00:00:01Z".to_owned()),
                finished_at: None,
                error_code: None,
            },
            &vibehub_lib::repositories::AuditEntry {
                id: "audit-start".to_owned(),
                task_id: Some("interrupted-task".to_owned()),
                event_type: "task_running".to_owned(),
                summary: "fixture started".to_owned(),
                details: Value::Object(Default::default()),
                created_at: "2026-08-22T00:00:01Z".to_owned(),
            },
        )
        .unwrap();
    drop(repository);

    let reopened = AppState::open(data, home).unwrap();
    let task = match reopened.get_task("interrupted-task") {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { error, .. } => panic!("recovery failed: {:?}", error.code),
    };
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.error.unwrap().code, "TASK_INTERRUPTED");

    let repository = vibehub_lib::repositories::SqliteRepository::open(repository_path).unwrap();
    repository.verify_integrity().unwrap();
}
