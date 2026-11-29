use std::{fs, process::Command, sync::Arc, time::Duration};

use tempfile::tempdir;
use uuid::Uuid;
use vibehub_lib::domain::sync::{DiffKind, DiffOptions};
use vibehub_lib::domain::ApiResult;
use vibehub_lib::error::ErrorCode;
use vibehub_lib::events::TaskEventType;
use vibehub_lib::integration::AppState;
use vibehub_lib::repositories::TaskStatus;
use vibehub_lib::services::process_runner::{
    ProcessRequest, ProcessRunner, StreamMode, TokioProcessRunner,
};

/// Run with VR_E2E_BIN pointing to a locally built vr and VIBEREMOTE_HOME
/// pointing to an empty disposable directory. The script in VibeRemote/tests
/// provides an isolated invocation; this test never touches real user state.
#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires a built vr binary and isolated VIBEREMOTE_HOME"]
async fn real_vr_protocol_2_pair_sync_git_contract() {
    let binary = std::env::var("VR_E2E_BIN").expect("VR_E2E_BIN is required");
    let vr_home = std::env::var("VIBEREMOTE_HOME").expect("VIBEREMOTE_HOME is required");
    let root = tempdir().unwrap();
    assert!(
        fs::read_dir(&vr_home).unwrap().next().is_none(),
        "use an empty isolated VR state directory"
    );
    let vibe_home = root.path().join("vibe-home");
    let bin_dir = vibe_home.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::copy(&binary, bin_dir.join("vr")).unwrap();
    let private = root.path().join("private");
    let git = root.path().join("git");
    fs::create_dir_all(&private).unwrap();
    // VR owns worktree initialization as well as pairing. Nothing is created by preview.
    let remote = root.path().join("remote.git");
    assert!(Command::new("git")
        .args(["init", "--bare"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    fs::write(private.join("hello.txt"), "contract fixture\n").unwrap();
    let state = AppState::open(root.path().join("data"), vibe_home).unwrap();
    let tools = state.refresh_tools(Some("vr".into())).await;
    assert!(
        matches!(tools, ApiResult::Success { .. }),
        "real VR discovery failed: {tools:?}"
    );
    assert!(
        matches!(tools, ApiResult::Success { ref data, .. } if data.iter().any(|t| t.id == "vr" && t.health == "healthy" && t.protocol_version.as_deref() == Some("2.0"))),
        "VR Protocol 2 is not healthy: {tools:?}"
    );
    let call = |operation, id, options| state.vr_core(operation, id, None, options);
    let add_options = serde_json::json!({"name":"contract", "private": private, "git":git});
    let preview = call("project.init", None, Some(&add_options)).await;
    assert!(matches!(preview, ApiResult::Success { ref data, .. } if data["created"] == false));
    assert!(!git.exists());
    let init_options =
        serde_json::json!({"name":"contract", "private": private, "git":git, "confirm":true});
    let added = call("project.init", None, Some(&init_options)).await;
    let pair_id = match added {
        ApiResult::Success { data, .. } => data["pair"]["id"].as_str().unwrap().to_owned(),
        other => panic!("project.init: {other:?}"),
    };
    assert!(git.join(".git").is_dir());
    assert!(!git.join("hello.txt").exists());
    assert!(Command::new("git")
        .args(["-C", git.to_str().unwrap(), "remote", "add", "origin"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    // The approved remote is local-only; GitHub attachment is tested separately
    // as a no-network mapping. Bind in Hub, plan and push in Hub.
    let bind_options =
        serde_json::json!({"remote":"origin", "identityRef":"local-test", "confirm":true});
    let binding = call("git.identity-bind", Some(&pair_id), Some(&bind_options)).await;
    assert!(
        matches!(binding, ApiResult::Success { .. }),
        "git.identity-bind: {binding:?}"
    );
    let fetch_options =
        serde_json::json!({"remote":"origin", "branch":"main", "identityRef":"local-test"});
    let fetch = call("git.fetch", Some(&pair_id), Some(&fetch_options)).await;
    assert!(
        matches!(fetch, ApiResult::Success { .. }),
        "CLI-approved local remote plan: {fetch:?}"
    );
    let planned = call("sync.plan", Some(&pair_id), None).await;
    let plan_id = match planned {
        ApiResult::Success { data, .. } => data["plan"]["id"].as_str().unwrap().to_owned(),
        other => panic!("sync.plan: {other:?}"),
    };
    assert!(
        matches!(call("sync.apply", Some(&plan_id), None).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::InvalidArgument)
    );
    let rows = call("sync.plans", None, None).await;
    assert!(
        matches!(rows, ApiResult::Success { ref data, .. } if data["plans"].as_array().unwrap().iter().any(|p| p["id"] == plan_id))
    );
    assert!(matches!(
        call("sync.show", Some(&plan_id), None).await,
        ApiResult::Success { .. }
    ));
    let approved = serde_json::json!({"confirm": true});
    let applied = call("sync.apply", Some(&plan_id), Some(&approved)).await;
    assert!(
        matches!(applied, ApiResult::Success { .. }),
        "sync.apply: {applied:?}"
    );
    assert_eq!(
        fs::read(git.join("hello.txt")).unwrap(),
        b"contract fixture\n"
    );
    let stage_options = serde_json::json!({"paths":["hello.txt"]});
    let staged = call("git.stage", Some(&pair_id), Some(&stage_options)).await;
    let git_plan = match staged {
        ApiResult::Success { data, .. } => data["plan"]["id"].as_str().unwrap().to_owned(),
        other => panic!("git.stage: {other:?}"),
    };
    assert!(
        matches!(call("git.plans", None, None).await, ApiResult::Success { ref data, .. } if data["plans"].as_array().unwrap().iter().any(|p| p["id"] == git_plan))
    );
    let applied = call("git.apply", Some(&git_plan), Some(&approved)).await;
    assert!(
        matches!(applied, ApiResult::Success { .. }),
        "git.apply: {applied:?}"
    );
    let cached = Command::new("git")
        .args([
            "-C",
            git.to_str().unwrap(),
            "diff",
            "--cached",
            "--name-only",
        ])
        .output()
        .unwrap();
    assert_eq!(cached.stdout, b"hello.txt\n");
    let commit_options = serde_json::json!({"paths":["hello.txt"],"message":"Initial import","authorName":"Tester","authorEmail":"test@example.invalid","unsigned":true});
    let commit = call("git.commit", Some(&pair_id), Some(&commit_options)).await;
    let commit_id = match commit {
        ApiResult::Success { data, .. } => data["plan"]["id"].as_str().unwrap().to_owned(),
        other => panic!("git.commit: {other:?}"),
    };
    assert!(matches!(
        call("git.apply", Some(&commit_id), Some(&approved)).await,
        ApiResult::Success { .. }
    ));
    let push = call("git.push", Some(&pair_id), Some(&fetch_options)).await;
    let push_id = match push {
        ApiResult::Success { data, .. } => data["plan"]["id"].as_str().unwrap().to_owned(),
        other => panic!("git.push: {other:?}"),
    };
    let pushed = call("git.apply", Some(&push_id), Some(&approved)).await;
    assert!(
        matches!(pushed, ApiResult::Success { .. }),
        "git push apply: {pushed:?}"
    );
    let remote_head = Command::new("git")
        .args([
            "--git-dir",
            remote.to_str().unwrap(),
            "rev-parse",
            "refs/heads/main",
        ])
        .output()
        .unwrap();
    let local_head = Command::new("git")
        .args(["-C", git.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(remote_head.status.success());
    assert_eq!(remote_head.stdout, local_head.stdout);
    // GitHub attachment is a local URL mapping, NOT repository creation,
    // authorization or a privacy check. It must not touch the local bare remote.
    let second_private = root.path().join("second-private");
    let second_git = root.path().join("second-git");
    fs::create_dir_all(&second_private).unwrap();
    let second_options = serde_json::json!({"name":"github-preview", "private":second_private,"git":second_git,"confirm":true});
    let second = call("project.init", None, Some(&second_options)).await;
    let second_id = match second {
        ApiResult::Success { data, .. } => data["pair"]["id"].as_str().unwrap().to_owned(),
        other => panic!("second project.init: {other:?}"),
    };
    let github = serde_json::json!({"owner":"example-owner", "repository":"example-repo"});
    let attach_preview = call("git.attach-github", Some(&second_id), Some(&github)).await;
    assert!(
        matches!(attach_preview, ApiResult::Success { .. }),
        "attach preview: {attach_preview:?}"
    );
    let no_origin = Command::new("git")
        .args([
            "-C",
            second_git.to_str().unwrap(),
            "remote",
            "get-url",
            "origin",
        ])
        .output()
        .unwrap();
    assert!(!no_origin.status.success());
    let attach_options =
        serde_json::json!({"owner":"example-owner", "repository":"example-repo", "confirm":true});
    let attach = call("git.attach-github", Some(&second_id), Some(&attach_options)).await;
    assert!(
        matches!(attach, ApiResult::Success { .. }),
        "attach: {attach:?}"
    );
    let origin = Command::new("git")
        .args([
            "-C",
            second_git.to_str().unwrap(),
            "remote",
            "get-url",
            "origin",
        ])
        .output()
        .unwrap();
    assert!(origin.status.success());
    assert_eq!(
        origin.stdout,
        b"https://github.com/example-owner/example-repo.git\n"
    );
    let cli = Command::new(&binary)
        .args(["--json", "--state-dir", &vr_home, "pair", "list"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    let envelope: serde_json::Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(envelope["protocolVersion"], "2.0");
    assert_eq!(envelope["data"]["pairs"][0]["id"], pair_id);
}

#[test]
fn recovery_review_rejects_untrusted_identifiers_and_releases_worker_on_error() {
    let root = tempdir().unwrap();
    let state = AppState::open(root.path().join("data"), root.path().join("home")).unwrap();
    let id = Uuid::new_v4().to_string();
    let result = state.review_sync_recovery("missing", "missing", ".vibegui-sync-../escape", &id);
    assert!(
        matches!(result, ApiResult::Failure { error, .. } if error.code == ErrorCode::InvalidArgument)
    );
    for _ in 0..2 {
        let result = state.review_sync_recovery("missing", "missing", ".vibegui-sync-test", &id);
        assert!(
            matches!(result, ApiResult::Failure { error, .. } if error.code == ErrorCode::NotFound)
        );
    }
    assert!(matches!(
        state.cancel_sync_recovery_review(&id),
        ApiResult::Success { data: false, .. }
    ));
}

#[test]
fn production_transform_writes_are_blocked_before_target_mutation() {
    use vibehub_lib::services::transform_workflow::{
        TransformWorkflowPlan, WorkflowExecutionRequest,
    };
    let root = tempdir().unwrap();
    let target = root.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("package.json"), b"original").unwrap();
    let state = AppState::open(root.path().join("data"), root.path().join("home")).unwrap();
    let result = state.execute_pair_workflow(WorkflowExecutionRequest {
        plan: TransformWorkflowPlan {
            pair_id: "fixture".into(),
            profile_id: "fixture".into(),
            profile_version: 1,
            source_root: root.path().to_string_lossy().into_owned(),
            target_root: target.to_string_lossy().into_owned(),
            steps: vec![],
            writes_target: true,
            requires_confirmation: true,
            plan_token: "fixture".into(),
        },
        confirmation_token: None,
    });
    assert!(
        matches!(result, ApiResult::Failure { error, .. } if error.code == ErrorCode::SecurityBlocked)
    );
    assert_eq!(fs::read(target.join("package.json")).unwrap(), b"original");
}

#[test]
fn both_planners_prune_nested_metadata_but_keep_publishable_dotfiles() {
    use vibehub_lib::repositories::SyncProfile;
    use vibehub_lib::services::advanced_sync::{
        plan_bidirectional_with_policy, AdvancedSyncMode, AdvancedSyncSettings,
    };
    let root = tempdir().unwrap();
    let source = root.path().join("source");
    let target = root.path().join("target");
    fs::create_dir_all(source.join("nested/.git/objects")).unwrap();
    fs::create_dir_all(source.join(".v-cli/vv")).unwrap();
    fs::create_dir_all(source.join(".github/workflows")).unwrap();
    fs::create_dir_all(&target).unwrap();
    fs::write(source.join("nested/.git/objects/object"), b"internal").unwrap();
    fs::write(source.join(".v-cli/vv/state"), b"internal").unwrap();
    fs::write(source.join(".github/workflows/ci.yml"), b"name: CI").unwrap();
    fs::write(source.join(".gitignore"), b"node_modules/").unwrap();
    fs::write(target.join(".git"), b"gitdir: /not/a/real/path").unwrap();
    let ordinary =
        vibehub_lib::services::diff::plan_directory_diff(&source, &target, &DiffOptions::default())
            .unwrap();
    let profile = SyncProfile::mvp("profile", "safe", "now");
    let advanced = plan_bidirectional_with_policy(
        "pair",
        &source,
        &target,
        None,
        &AdvancedSyncSettings {
            advanced_mode_enabled: true,
            mode: AdvancedSyncMode::Bidirectional,
            propagate_deletes: false,
            mirror_enabled: false,
        },
        &profile,
    )
    .unwrap();
    for paths in [
        ordinary
            .items
            .iter()
            .map(|item| item.relative_path.as_str())
            .collect::<Vec<_>>(),
        advanced
            .items
            .iter()
            .map(|item| item.relative_path.as_str())
            .collect(),
    ] {
        assert!(paths.contains(&".github/workflows/ci.yml"));
        assert!(paths.contains(&".gitignore"));
        assert_eq!(paths.len(), 2, "{paths:?}");
    }
}

fn fixture_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

#[tokio::test]
async fn tool_discovery_persists_and_diff_remains_read_only() {
    let root = tempdir().expect("temp root");
    let vibe_home = root.path().join("vibe-home");
    let data_dir = vibe_home.join("gui");
    let bin_dir = vibe_home.join("bin");
    fs::create_dir_all(&bin_dir).expect("bin directory");
    fs::copy(
        env!("CARGO_BIN_EXE_process_fixture"),
        bin_dir.join(fixture_name("vr")),
    )
    .expect("copy fake vr");

    let state = AppState::open(data_dir.clone(), vibe_home.clone()).expect("state");
    let task_events = state.events().subscribe();
    let refreshed = state.refresh_tools(Some("vr".to_owned())).await;
    let tools = match refreshed {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { error, .. } => panic!("refresh failed: {:?}", error.code),
    };
    let vr = tools
        .iter()
        .find(|tool| tool.id == "vr")
        .expect("vr result");
    // This process fixture speaks Protocol 1. A VR binary must speak 2.
    assert_eq!(vr.health, "incompatible");
    assert_eq!(vr.protocol_version, None);

    drop(state);
    let reopened = AppState::open(data_dir, vibe_home).expect("reopened state");
    let tools = match reopened.list_tools() {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { .. } => panic!("persisted tools could not be listed"),
    };
    assert_eq!(
        tools.iter().find(|tool| tool.id == "vr").unwrap().health,
        "incompatible"
    );
    let tasks = match reopened.list_tasks() {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { .. } => panic!("persisted tasks could not be listed"),
    };
    assert!(tasks
        .iter()
        .any(|task| task.status == TaskStatus::Succeeded));

    let source = root.path().join("private-project");
    let target = root.path().join("git-project");
    fs::create_dir_all(source.join("src")).unwrap();
    fs::create_dir_all(target.join("src")).unwrap();
    fs::write(source.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(source.join(".env"), "INTEGRATION_FAKE_SECRET=value\n").unwrap();
    let before = fs::read_dir(&target).unwrap().count();

    let plan = match reopened.create_diff_plan(&source, &target, DiffOptions::default()) {
        ApiResult::Success { data, .. } => data,
        ApiResult::Failure { error, .. } => panic!("diff failed: {:?}", error.code),
    };
    assert!(plan
        .items
        .iter()
        .any(|item| item.relative_path == "src/main.rs" && item.kind == DiffKind::Added));
    assert!(plan.items.iter().any(|item| {
        item.relative_path == ".env" && item.kind == DiffKind::Sensitive && !item.selected
    }));
    assert_eq!(fs::read_dir(&target).unwrap().count(), before);

    let emitted = std::iter::from_fn(|| task_events.try_recv()).collect::<Vec<_>>();
    assert!(emitted
        .iter()
        .any(|event| event.event_type == TaskEventType::Started));
    assert!(emitted
        .iter()
        .any(|event| event.event_type == TaskEventType::Completed));
}

#[tokio::test]
async fn cancellation_terminates_the_fixture_process_tree() {
    let runner = Arc::new(TokioProcessRunner::default());
    let root = tempdir().expect("temp root");
    let marker = root.path().join("cancelled-child-marker");
    let request_id = Uuid::new_v4();
    let mut request = ProcessRequest::new(env!("CARGO_BIN_EXE_process_fixture").into(), request_id);
    request.args = vec!["spawn-child".into(), marker.clone().into_os_string()];
    request.stream_mode = StreamMode::RawText;
    request.timeout = Duration::from_secs(5);

    let running = {
        let runner = runner.clone();
        tokio::spawn(async move { runner.run(request, None).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(runner.cancel(request_id));

    let error = running.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::ProcessCancelled);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(!marker.exists(), "a child process survived cancellation");
}
