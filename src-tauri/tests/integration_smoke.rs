#[cfg(target_os = "linux")]
use std::process::Command;
use std::{fs, sync::Arc, time::Duration};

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
#[cfg(target_os = "linux")]
use vibehub_lib::services::workbench::{ExcludeScope, PrepareExclude, ReadOperation, ReadResponse};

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
    assert!(matches!(
        state.read_workbench_operation(ReadOperation::VrPairList {}).await,
        ApiResult::Success { data: ReadResponse::Pairs(data), .. } if data.pairs.is_empty()
    ));
    assert!(fs::read_dir(&vr_home).unwrap().next().is_none());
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
    let vr_store = std::path::Path::new(&vr_home).join("state.json");
    let before = fs::read(&vr_store).unwrap();
    let legacy_pairs = call("pair.list", None, None).await;
    let workbench_pairs = state
        .read_workbench_operation(ReadOperation::VrPairList {})
        .await;
    let (
        ApiResult::Success { data: old, .. },
        ApiResult::Success {
            data: ReadResponse::Pairs(new),
            ..
        },
    ) = (legacy_pairs, workbench_pairs)
    else {
        panic!("Both production entry points must read the same VR state");
    };
    assert_eq!(new.pairs.len(), 1);
    assert_eq!(new.pairs[0].id, pair_id);
    assert_eq!(new.pairs[0].private_root, old["pairs"][0]["privateRoot"]);
    assert_eq!(new.pairs[0].git_root, old["pairs"][0]["gitRoot"]);
    assert_eq!(new.pairs[0].profile_id, old["pairs"][0]["profileId"]);
    assert_eq!(fs::read(&vr_store).unwrap(), before);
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
    let create_profile = serde_json::json!({"name":"shared","include":["src"],"exclude":["tmp"],"preserve":["local"]});
    let ApiResult::Success { data, .. } = call("profile.add", None, Some(&create_profile)).await
    else {
        panic!("could not create shared fixture profile");
    };
    let profile_id = data["profile"]["id"].as_str().unwrap();
    let bind = serde_json::json!({"profile":profile_id});
    for id in [&pair_id, &second_id] {
        assert!(matches!(
            call("pair.set-profile", Some(id), Some(&bind)).await,
            ApiResult::Success { .. }
        ));
    }
    let before_preview = fs::read(&vr_store).unwrap();
    assert!(matches!(
        state.read_workbench_operation(ReadOperation::VrProfileList {}).await,
        ApiResult::Success { data: ReadResponse::Profiles(data), .. }
            if data.profiles.iter().any(|profile| profile.id == profile_id)
    ));
    let preview = |rule: &str| {
        state.read_workbench_operation(ReadOperation::VrProfilePreviewExclude {
            pair_id: pair_id.clone(),
            exclude: rule.to_owned(),
        })
    };
    let ApiResult::Success {
        data: ReadResponse::ExcludePreview(review),
        ..
    } = preview(".docs-private/").await
    else {
        panic!("could not preview shared profile");
    };
    assert!(review.changed);
    assert_eq!(review.referenced_by.len(), 2);
    assert!(review.referenced_by.iter().any(|pair| pair.id == second_id));
    assert_eq!(review.profile.rules.exclude, ["tmp"]);
    assert_eq!(review.proposed_rules.exclude, ["tmp", ".docs-private/"]);
    assert_eq!(review.proposed_rules.include, ["src"]);
    assert_eq!(review.proposed_rules.preserve, ["local"]);
    assert!(
        matches!(preview("tmp/").await, ApiResult::Success { data: ReadResponse::ExcludePreview(review), .. } if !review.changed)
    );
    assert!(
        matches!(preview("../outside").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::InvalidArgument)
    );
    assert_eq!(fs::read(&vr_store).unwrap(), before_preview);
    use vibehub_lib::services::proposals::{Proposal, ProposalContext, ProposalRequest};
    let ApiResult::Success {
        data: Proposal::VrExclude { glob },
        ..
    } = state.draft_workbench_proposal(ProposalRequest {
        context: ProposalContext::VrExclude,
        message: "exclude `.docs-private/`".into(),
    })
    else {
        panic!("offline prototype did not draft an exclusion");
    };
    let ApiResult::Success {
        data: ReadResponse::ExcludePreview(drafted_review),
        ..
    } = preview(&glob).await
    else {
        panic!("manual preview did not accept the draft");
    };
    assert_eq!(
        serde_json::to_value(drafted_review).unwrap(),
        serde_json::to_value(review).unwrap()
    );
    assert_eq!(fs::read(&vr_store).unwrap(), before_preview);
    let prepare = |scope, name: Option<&str>, exclude: &str| {
        state.prepare_vr_exclude(PrepareExclude {
            pair_id: pair_id.clone(),
            exclude: exclude.to_owned(),
            scope,
            profile_name: name.map(str::to_owned),
        })
    };
    let ApiResult::Success { data, .. } =
        prepare(ExcludeScope::SharedProfile, None, ".docs-private/").await
    else {
        panic!("could not prepare shared GUI change");
    };
    let stale_id = data.confirmation_id.unwrap();
    assert_eq!(fs::read(&vr_store).unwrap(), before_preview);
    let rename = serde_json::json!({"name":"renamed-elsewhere"});
    assert!(matches!(
        call("pair.rename", Some(&second_id), Some(&rename)).await,
        ApiResult::Success { .. }
    ));
    let after_rename = fs::read(&vr_store).unwrap();
    assert!(
        matches!(state.apply_vr_exclude(stale_id).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::Conflict)
    );
    assert_eq!(fs::read(&vr_store).unwrap(), after_rename);
    let ApiResult::Success { data, .. } = prepare(
        ExcludeScope::CurrentPair,
        Some("private-profile"),
        ".docs-private/",
    )
    .await
    else {
        panic!("could not prepare current Pair change");
    };
    let id = data.confirmation_id.unwrap();
    assert!(
        matches!(state.apply_vr_exclude(id).await, ApiResult::Success { data, .. } if data.name == "private-profile" && data.rules.exclude == ["tmp", ".docs-private/"])
    );
    assert!(
        matches!(state.apply_vr_exclude(id).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::Conflict)
    );
    let applied_cli = Command::new(&binary)
        .args(["--json", "--state-dir", &vr_home, "pair", "list"])
        .output()
        .unwrap();
    assert!(applied_cli.status.success());
    let applied_state: serde_json::Value = serde_json::from_slice(&applied_cli.stdout).unwrap();
    let rows = applied_state["data"]["pairs"].as_array().unwrap();
    assert_ne!(
        rows.iter().find(|p| p["id"] == pair_id).unwrap()["profileId"],
        profile_id
    );
    assert_eq!(
        rows.iter().find(|p| p["id"] == second_id).unwrap()["profileId"],
        profile_id
    );
    // Rebind in the disposable fixture so both references participate in shared apply.
    assert!(matches!(
        call("pair.set-profile", Some(&pair_id), Some(&bind)).await,
        ApiResult::Success { .. }
    ));
    let ApiResult::Success { data, .. } =
        prepare(ExcludeScope::SharedProfile, None, ".docs-private/").await
    else {
        panic!("could not prepare fresh shared change");
    };
    assert_eq!(data.preview.referenced_by.len(), 2);
    assert!(
        matches!(state.apply_vr_exclude(data.confirmation_id.unwrap()).await, ApiResult::Success { data, .. } if data.id == profile_id && data.rules.exclude == ["tmp", ".docs-private/"])
    );
    let ApiResult::Success { data, .. } =
        prepare(ExcludeScope::SharedProfile, None, "cache/").await
    else {
        panic!("could not prepare cancellation fixture");
    };
    let canceled = data.confirmation_id.unwrap();
    let before_cancel = fs::read(&vr_store).unwrap();
    assert!(matches!(
        state.discard_vr_exclude(canceled),
        ApiResult::Success { data: true, .. }
    ));
    assert!(
        matches!(state.apply_vr_exclude(canceled).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::Conflict)
    );
    assert_eq!(fs::read(&vr_store).unwrap(), before_cancel);
    let ApiResult::Success { data, .. } =
        prepare(ExcludeScope::SharedProfile, None, "cache/").await
    else {
        panic!("could not prepare executable change fixture");
    };
    {
        use std::io::Write;
        let local_vr = bin_dir.join("vr");
        let original_size = fs::metadata(&local_vr).unwrap().len();
        let mut file = fs::OpenOptions::new().append(true).open(&local_vr).unwrap();
        file.write_all(b"modified fixture").unwrap();
        assert!(
            matches!(state.apply_vr_exclude(data.confirmation_id.unwrap()).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::Conflict)
        );
        file.set_len(original_size).unwrap();
    }
    assert_eq!(fs::read(&vr_store).unwrap(), before_cancel);
    // A corrupt disposable CLI store is an error, not an empty list or a repair.
    fs::write(&vr_store, b"invalid fixture").unwrap();
    assert!(matches!(
        state
            .read_workbench_operation(ReadOperation::VrPairList {})
            .await,
        ApiResult::Failure { .. }
    ));
    assert_eq!(fs::read(&vr_store).unwrap(), b"invalid fixture");
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires real /usr/bin/jq 1.8.2 from the example descriptor"]
async fn real_jq_descriptor_routes_only_selected_json_to_stdin() {
    use vibehub_lib::services::local_tools::{EnableRequest, RunRequest};
    let root = tempdir().unwrap();
    let data_dir = root.path().join("app-data");
    let state = AppState::open(data_dir.clone(), root.path().join("vibe-home")).unwrap();
    let dir = data_dir.join("local-tools");
    fs::create_dir(&dir).unwrap();
    let manifest = dir.join("jq.json");
    let example = fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/local-tools/jq.json"),
    )
    .unwrap();
    fs::write(&manifest, &example).unwrap();
    let input = root.path().join("picked input.json");
    fs::write(&input, br#"{"z": true, "a": 1}"#).unwrap();
    let digest = blake3::hash(&example).to_hex().to_string();
    let enable = || EnableRequest {
        tool_id: "jq".into(),
        manifest_digest: digest.clone(),
    };
    let run = |operation: &str| {
        state.run_local_tool(RunRequest {
            tool_id: "jq".into(),
            operation_id: operation.into(),
            manifest_digest: digest.clone(),
            input_path: input.clone(),
        })
    };
    let ApiResult::Success { data, .. } = state.local_tool_inventory() else {
        panic!("could not list installed sample");
    };
    let listed = serde_json::to_value(data).unwrap();
    assert_eq!(listed["tools"][0]["enabled"], false);
    assert_eq!(listed["tools"][0]["manifestDigest"], digest);
    use vibehub_lib::services::proposals::{Proposal, ProposalContext, ProposalRequest};
    let suggest = || {
        state.draft_workbench_proposal(ProposalRequest {
            context: ProposalContext::LocalTools,
            message: "Show top-level JSON keys".into(),
        })
    };
    assert!(matches!(
        suggest(),
        ApiResult::Success {
            data: Proposal::Clarify { .. },
            ..
        }
    ));
    assert!(
        matches!(run("top-level-keys").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::SecurityBlocked)
    );
    let (label, binary) = state.local_tool_review(&enable()).await.unwrap();
    assert!(label.contains("/usr/bin/jq") && label.contains("keys"));
    assert!(
        matches!(state.enable_local_tool(enable(), blake3::hash(b"different binary")).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::Conflict)
    );
    let enabled = state.enable_local_tool(enable(), binary).await;
    assert!(matches!(enabled, ApiResult::Success { .. }), "{enabled:?}");
    assert!(matches!(suggest(), ApiResult::Success {
        data: Proposal::LocalOperation { tool_id, operation_id, manifest_digest, .. }, ..
    } if tool_id == "jq" && operation_id == "top-level-keys" && manifest_digest == digest));
    assert!(
        matches!(run("top-level-keys").await, ApiResult::Success { data: Some(output), .. } if output.value == serde_json::json!(["a", "z"]))
    );
    assert!(
        matches!(run("unregistered").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::NotFound)
    );
    fs::write(&input, b"{} {}").unwrap();
    assert!(
        matches!(run("top-level-keys").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::InvalidArgument)
    );
    fs::write(&input, vec![b' '; 1024 * 1024 + 1]).unwrap();
    assert!(
        matches!(run("top-level-keys").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::OutputLimitExceeded)
    );
    fs::write(&input, b"{}").unwrap();
    state.disable_local_tool("jq");
    assert!(matches!(
        suggest(),
        ApiResult::Success {
            data: Proposal::Clarify { .. },
            ..
        }
    ));
    assert!(
        matches!(run("top-level-keys").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::SecurityBlocked)
    );
    let mut incompatible: serde_json::Value = serde_json::from_slice(&example).unwrap();
    incompatible["acceptedVersions"] = serde_json::json!(["jq-0.0.0"]);
    let bytes = serde_json::to_vec(&incompatible).unwrap();
    fs::write(&manifest, &bytes).unwrap();
    assert!(
        matches!(state.enable_local_tool(enable(), binary).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::Conflict)
    );
    assert!(
        matches!(state.enable_local_tool(EnableRequest { tool_id: "jq".into(), manifest_digest: blake3::hash(&bytes).to_hex().to_string() }, binary).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::ProtocolMismatch)
    );
    std::fs::remove_file(&manifest).unwrap();
    assert!(
        matches!(run("top-level-keys").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::NotFound)
    );
    assert_eq!(fs::read(&input).unwrap(), b"{}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires a real ACF binary and isolated empty ACF storage"]
async fn real_acf_status_and_explanation_share_cli_mount_without_mutation() {
    use vibehub_lib::domain::workspace::{WorkspacePlatform, WorkspaceRootType};
    use vibehub_lib::integration::{ProjectConfigurationInput, WorkspaceRootInput};
    let binary = std::env::var_os("ACF_E2E_BIN").expect("provide built ACF_E2E_BIN");
    let data: std::path::PathBuf = std::env::var_os("ACF_DATA_HOME")
        .expect("isolated ACF_DATA_HOME")
        .into();
    let cache: std::path::PathBuf = std::env::var_os("ACF_CACHE_HOME")
        .expect("isolated ACF_CACHE_HOME")
        .into();
    assert!(!data.exists() && !cache.exists());
    let temp = tempdir().unwrap();
    let work = temp.path().join("workspace");
    let project = work.join("demo");
    let vibe = temp.path().join("vibe-home");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(vibe.join("bin")).unwrap();
    fs::copy(binary, vibe.join("bin/acf")).unwrap();
    fs::write(project.join("README.md"), "# Private fixture body only\n").unwrap();
    let state = AppState::open(temp.path().join("hub-data"), vibe.clone()).unwrap();
    let ApiResult::Success {
        data: workspace, ..
    } = state.create_workspace_root(WorkspaceRootInput {
        name: "test".into(),
        root_type: WorkspaceRootType::Private,
        path: work.to_string_lossy().into_owned(),
        platform: WorkspacePlatform::Linux,
        scan_depth: 2,
        follow_symlinks: false,
        exclude_patterns: vec![],
        enabled: true,
    })
    else {
        panic!("workspace fixture failed");
    };
    let ApiResult::Success { data: indexed, .. } = state.add_project(ProjectConfigurationInput {
        workspace_root_id: workspace.id,
        name: "demo".into(),
        path: project.to_string_lossy().into_owned(),
    }) else {
        panic!("project fixture failed");
    };
    assert!(
        matches!(state.acf_project_status(&indexed.id).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::DependencyMissing)
    );
    let tools = state.refresh_tools(Some("acf".into())).await;
    assert!(
        matches!(tools, ApiResult::Success { data, .. } if data.iter().any(|tool| tool.id == "acf" && tool.health == "healthy" && tool.capabilities == ["status", "context explain"]))
    );
    let ApiResult::Success { data: fresh, .. } = state.acf_project_status(&indexed.id).await else {
        panic!("fresh ACF status failed");
    };
    assert_eq!(
        serde_json::to_value(fresh).unwrap(),
        serde_json::json!({"declared":false,"mount":null})
    );
    assert!(!data.exists() && !cache.exists());

    let acf = |extra: &[&str]| {
        let result = Command::new(vibe.join("bin/acf"))
            .arg("--project")
            .arg(&project)
            .args(["--json", "--non-interactive"])
            .args(extra)
            .output()
            .unwrap();
        let packet: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(packet["ok"], true, "{packet}");
        packet
    };
    // Only an isolated fixture is mounted; the production Hub has no attach IPC.
    let attach = ["node", "attach", "--external", "--rule", "README.md"];
    let preview = acf(&attach);
    let token = preview["data"]["preview_token"].as_str().unwrap();
    acf(&[&attach[..], &["--apply", token, "--yes"]].concat());
    let registry = fs::read(data.join("registry.sqlite")).unwrap();
    let ApiResult::Success { data: mounted, .. } = state.acf_project_status(&indexed.id).await
    else {
        panic!("attached ACF status failed");
    };
    let mounted = serde_json::to_value(mounted).unwrap();
    assert_eq!(mounted["mount"]["active"], true);
    assert_eq!(mounted["mount"]["external"], true);
    assert_eq!(mounted["mount"]["grants"][0]["path"], "README.md");
    let ApiResult::Success {
        data: explanation, ..
    } = state
        .acf_context_explanation(&indexed.id, "README release")
        .await
    else {
        panic!("ACF did not return selection reasons");
    };
    let explanation = serde_json::to_value(explanation).unwrap();
    assert_eq!(explanation["fragments"][0]["source"]["path"], "README.md");
    assert!(explanation["fragments"][0]["reason"].is_string());
    assert!(!explanation
        .to_string()
        .contains("Private fixture body only"));
    assert!(!project.join(".acf").exists());
    assert_eq!(fs::read(data.join("registry.sqlite")).unwrap(), registry);
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires a real VV binary and isolated empty VV archive root"]
async fn real_vv_archive_catalog_distinguishes_missing_index_from_missing_zip() {
    use vibehub_lib::domain::workspace::{WorkspacePlatform, WorkspaceRootType};
    use vibehub_lib::integration::{ProjectConfigurationInput, WorkspaceRootInput};
    use vibehub_lib::services::snapshot_catalog::{
        ArchivePresence, CatalogDiagnosis, SnapshotQuery,
    };
    let binary = std::env::var_os("VV_E2E_BIN").expect("provide built VV_E2E_BIN");
    let archive: std::path::PathBuf = std::env::var_os("VV_ARCHIVE_ROOT")
        .expect("isolated VV_ARCHIVE_ROOT")
        .into();
    assert!(!archive.exists());
    let temp = tempdir().unwrap();
    let workspace_path = temp.path().join("workspace");
    let project = workspace_path.join("demo");
    let user_home = temp.path().join("home");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir(&user_home).unwrap();
    fs::write(project.join("note.txt"), "local disposable archive fixture").unwrap();
    let run_vv = |args: &[&str]| {
        let result = Command::new(&binary)
            .current_dir(&project)
            .env_clear()
            .env("HOME", &user_home)
            .env("XDG_CONFIG_HOME", user_home.join("config"))
            .env("VV_ARCHIVE_ROOT", &archive)
            .args(["--non-interactive", "--no-color"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    };
    run_vv(&["init"]);
    run_vv(&[
        "save",
        "--tag",
        "test-v1",
        "--message",
        "Disposable fixture",
        "--no-hooks",
        "--yes",
    ]);
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(project.join(".v-cli/vv/project.json")).unwrap()).unwrap();
    let store = archive.join(identity["store_folder"].as_str().unwrap());
    let index = store.join("index.json");
    let index_bytes = fs::read(&index).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&index_bytes).unwrap();
    let zip = store.join(raw["snapshots"][0]["archive_name"].as_str().unwrap());
    let zip_bytes = fs::read(&zip).unwrap();
    let version_bytes = fs::read(project.join("VERSION")).unwrap();

    let vibe = temp.path().join("vibe");
    fs::create_dir_all(vibe.join("bin")).unwrap();
    fs::copy(&binary, vibe.join("bin/vv")).unwrap();
    let state = AppState::open(temp.path().join("hub"), vibe).unwrap();
    let ApiResult::Success {
        data: workspace, ..
    } = state.create_workspace_root(WorkspaceRootInput {
        name: "test".into(),
        root_type: WorkspaceRootType::Private,
        path: workspace_path.to_string_lossy().into_owned(),
        platform: WorkspacePlatform::Linux,
        scan_depth: 2,
        follow_symlinks: false,
        exclude_patterns: vec![],
        enabled: true,
    })
    else {
        panic!("workspace fixture failed");
    };
    let ApiResult::Success { data: indexed, .. } = state.add_project(ProjectConfigurationInput {
        workspace_root_id: workspace.id,
        name: "demo".into(),
        path: project.to_string_lossy().into_owned(),
    }) else {
        panic!("project fixture failed");
    };
    assert!(
        matches!(state.preview_vv_save(&indexed.id, "test-v2").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::DependencyMissing)
    );
    assert!(
        matches!(state.refresh_tools(Some("vv".into())).await, ApiResult::Success { data, .. } if data.iter().any(|item| item.id == "vv" && item.capabilities.contains(&"save-preview".to_owned())))
    );
    let ApiResult::Success { data: preview, .. } =
        state.preview_vv_save(&indexed.id, "test-v2").await
    else {
        panic!("VV save preview did not resolve the isolated store");
    };
    let preview = serde_json::to_value(preview).unwrap();
    assert_eq!(preview["archiveDirectory"], store.to_str().unwrap());
    assert_eq!(preview["versionUpdate"]["kind"], "replace");
    assert_eq!(preview["archiveCreated"], false);
    assert!(preview["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["path"] == "note.txt"));
    assert!(!preview
        .to_string()
        .contains("local disposable archive fixture"));
    assert!(
        matches!(state.preview_vv_save(&indexed.id, "test-v1").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::Conflict)
    );
    let diagnose = || state.diagnose_vv_catalog(&indexed.id);
    let list = || {
        state.list_snapshots(SnapshotQuery {
            project_id: Some(indexed.id.clone()),
            ..Default::default()
        })
    };
    assert!(matches!(
        diagnose(),
        ApiResult::Success {
            data: CatalogDiagnosis::Ready {
                present: 1,
                missing: 0,
                ..
            },
            ..
        }
    ));
    assert!(
        matches!(list(), ApiResult::Success { data, .. } if data.len() == 1 && data[0].integrity == "not_checked" && data[0].store_state == ArchivePresence::Available)
    );
    assert_eq!(fs::read(&index).unwrap(), index_bytes);
    assert_eq!(fs::read(&zip).unwrap(), zip_bytes);
    fs::remove_file(&zip).unwrap();
    assert!(matches!(
        diagnose(),
        ApiResult::Success {
            data: CatalogDiagnosis::Ready {
                present: 0,
                missing: 1,
                ..
            },
            ..
        }
    ));
    assert!(
        matches!(state.get_snapshot(&indexed.id, "test-v1"), ApiResult::Success { data, .. } if data.record.store_state == ArchivePresence::Missing)
    );
    fs::write(&zip, &zip_bytes).unwrap();
    fs::remove_file(&index).unwrap();
    assert!(matches!(
        diagnose(),
        ApiResult::Success {
            data: CatalogDiagnosis::IndexMissing,
            ..
        }
    ));
    assert!(
        matches!(list(), ApiResult::Success { data, warnings, .. } if data.is_empty() && warnings[0].code == "VV_INDEX_MISSING")
    );
    assert!(!index.exists());
    assert_eq!(fs::read(&zip).unwrap(), zip_bytes);
    assert_eq!(fs::read(project.join("VERSION")).unwrap(), version_bytes);

    // Restore only the disposable fixture's prior index for the reviewed saves.
    use vibehub_lib::integration::SaveOutcome;
    fs::write(&index, &index_bytes).unwrap();
    let review = || async {
        let reply = state
            .review_vv_save(&indexed.id, "test-v2", "Reviewed local fixture")
            .await;
        let ApiResult::Success { data, .. } = reply else {
            panic!("review failed: {reply:?}");
        };
        let report = serde_json::to_value(data).unwrap();
        assert!(report.get("reviewToken").is_none());
        assert!(report["reviewedFiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == "note.txt"));
        assert_eq!(report["message"], "Reviewed local fixture");
        Uuid::parse_str(report["confirmationId"].as_str().unwrap()).unwrap()
    };
    let stale = review().await;
    fs::write(project.join("note.txt"), "Changed after review").unwrap();
    assert!(
        matches!(state.apply_vv_save(stale).await, ApiResult::Success { data: SaveOutcome::NotSaved { message }, .. } if message.contains("inputs changed"))
    );
    assert_eq!(fs::read(&index).unwrap(), index_bytes);
    assert_eq!(fs::read(project.join("VERSION")).unwrap(), version_bytes);
    let canceled = review().await;
    assert!(matches!(
        state.discard_vv_save(canceled),
        ApiResult::Success { data: true, .. }
    ));
    assert!(matches!(
        state.apply_vv_save(canceled).await,
        ApiResult::Success {
            data: SaveOutcome::NotSaved { .. },
            ..
        }
    ));
    let approved = review().await;
    let applied = state.apply_vv_save(approved).await;
    let ApiResult::Success {
        data: SaveOutcome::Saved { archive_path },
        ..
    } = applied
    else {
        panic!("apply/readback failed: {applied:?}");
    };
    assert!(archive_path.is_file());
    assert_eq!(archive_path.parent(), Some(store.as_path()));
    assert_eq!(fs::read(project.join("VERSION")).unwrap(), b"test-v2\n");
    assert!(
        matches!(state.get_snapshot(&indexed.id, "test-v2"), ApiResult::Success { data, .. } if data.record.store_state == ArchivePresence::Available)
    );
    assert!(matches!(
        state.apply_vv_save(approved).await,
        ApiResult::Success {
            data: SaveOutcome::NotSaved { .. },
            ..
        }
    ));
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    assert_eq!(saved["snapshots"].as_array().unwrap().len(), 2);
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires a real VC binary"]
async fn real_vc_offline_assessment_passes_literal_text_without_execution() {
    let binary = std::env::var_os("VC_E2E_BIN").expect("provide built VC_E2E_BIN");
    let temp = tempdir().unwrap();
    let vibe = temp.path().join("vibe");
    fs::create_dir_all(vibe.join("bin")).unwrap();
    fs::copy(binary, vibe.join("bin/vc")).unwrap();
    let state = AppState::open(temp.path().join("hub"), vibe).unwrap();
    assert!(
        matches!(state.analyze_vc_command("git status").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::DependencyMissing)
    );
    let tools = state.refresh_tools(Some("vc".into())).await;
    assert!(
        matches!(tools, ApiResult::Success { data, .. } if data.iter().any(|tool| tool.id == "vc" && tool.health == "healthy" && tool.capabilities.contains(&"analyze".to_owned())))
    );
    let marker = temp.path().join("must-not-exist");
    let text = format!("echo literal > '{}'", marker.display());
    let ApiResult::Success { data, .. } = state.analyze_vc_command(&text).await else {
        panic!("real VC offline assessment failed");
    };
    let report = serde_json::to_value(data).unwrap();
    assert_eq!(report["executed"], false);
    assert_eq!(report["source"], "local_heuristic");
    assert!(!report.to_string().contains("must-not-exist"));
    assert!(!marker.exists());
    assert!(
        matches!(state.analyze_vc_command("").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::InvalidArgument)
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires real VR, Git and gh with isolated state"]
async fn real_local_identity_keeps_git_author_gh_account_and_vr_routes_separate() {
    let vr = std::env::var_os("VR_E2E_BIN").expect("built VR binary");
    let gh = std::env::var_os("GH_E2E_BIN").expect("trusted gh binary");
    let vr_dir: std::path::PathBuf = std::env::var_os("VIBEREMOTE_HOME")
        .expect("isolated VR store")
        .into();
    let gh_dir: std::path::PathBuf = std::env::var_os("GH_CONFIG_DIR")
        .expect("isolated gh config")
        .into();
    assert!(!vr_dir.exists() && !gh_dir.exists());
    let temp = tempdir().unwrap();
    let vibe = temp.path().join("vibe");
    let bin = vibe.join("bin");
    let private = temp.path().join("private");
    let git = temp.path().join("working-tree");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir(&private).unwrap();
    fs::copy(vr, bin.join("vr")).unwrap();
    fs::copy(gh, bin.join("gh")).unwrap();
    let state = AppState::open(temp.path().join("hub"), vibe).unwrap();
    let options = serde_json::json!({"name":"identity","private":private,"git":git,"confirm":true});
    let ApiResult::Success { data, .. } = state
        .vr_core("project.init", None, None, Some(&options))
        .await
    else {
        panic!("VR project fixture failed");
    };
    let id = data["pair"]["id"].as_str().unwrap();
    let configure_git = |args: &[&str]| {
        assert!(Command::new("git")
            .arg("-C")
            .arg(&git)
            .args(args)
            .status()
            .unwrap()
            .success())
    };
    configure_git(&["config", "--local", "user.name", "Repository Author"]);
    configure_git(&[
        "config",
        "--local",
        "user.email",
        "repository@example.invalid",
    ]);
    configure_git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/test-owner/test-repo.git",
    ]);
    let config = fs::read(git.join(".git/config")).unwrap();
    let registry_path = vr_dir.join("git-accounts.json");
    let route_id = Uuid::new_v4();
    // A synthetic stale fetch binding is enough to exercise direction and source
    // separation without ever registering or validating an online account.
    let registry = serde_json::to_vec(&serde_json::json!({
        "schemaVersion":1,
        "authors":{(id):{"id":Uuid::new_v4(),"name":"VR Author","email":"vr@example.invalid"}},
        "accounts":{"vr-route":{"alias":"vr-route","login":"route-account","githubId":123,"ghPath":bin.join("gh"),"revision":Uuid::new_v4()}},
        "routes":[{"id":route_id,"pairId":id,"remote":"origin","direction":"fetch","account":"vr-route","githubId":123,"owner":"test-owner","repository":"test-repo","endpointHash":"old-fixture-hash","gitRoot":git,"gitDirIdentity":"old-fixture"}]
    })).unwrap();
    fs::write(&registry_path, &registry).unwrap();
    let ApiResult::Success { data: before, .. } = state.diagnose_local_git_identity(id).await
    else {
        panic!("local identity should succeed without gh approval");
    };
    assert_eq!(
        serde_json::to_value(before).unwrap()["gh"]["state"],
        "unavailable"
    );
    let tools = state.refresh_tools(Some("gh".into())).await;
    assert!(
        matches!(tools, ApiResult::Success { data, .. } if data.iter().any(|t| t.id == "gh" && t.health == "healthy"))
    );
    fs::create_dir(&gh_dir).unwrap();
    let hosts = b"github.com:\n    user: local-gh-user\n    git_protocol: https\n";
    fs::write(gh_dir.join("hosts.yml"), hosts).unwrap();
    let ApiResult::Success { data: report, .. } = state.diagnose_local_git_identity(id).await
    else {
        panic!("local identity report failed");
    };
    let report = serde_json::to_value(report).unwrap();
    assert_eq!(
        report["author"]["repositoryLocal"]["name"],
        "Repository Author"
    );
    assert_eq!(report["author"]["binding"]["name"], "VR Author");
    assert_eq!(report["author"]["differsFromRepositoryLocal"], true);
    assert_eq!(
        report["gh"],
        serde_json::json!({"state":"recorded","login":"local-gh-user"})
    );
    assert_eq!(report["remotes"][0]["fetch"]["status"], "stale");
    assert_eq!(
        report["remotes"][0]["fetch"]["account"]["login"],
        "route-account"
    );
    assert_eq!(report["remotes"][0]["push"]["status"], "unbound");
    assert!(report["remotes"][0]["push"]["account"].is_null());
    for private in [
        "githubId",
        "ghPath",
        "endpointHash",
        "gitRoot",
        "approvedEndpoint",
    ] {
        assert!(!report.to_string().contains(private));
    }
    assert_eq!(fs::read(gh_dir.join("hosts.yml")).unwrap(), hosts);
    assert_eq!(fs::read(registry_path).unwrap(), registry);
    assert_eq!(fs::read(git.join(".git/config")).unwrap(), config);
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
