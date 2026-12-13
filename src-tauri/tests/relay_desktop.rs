#![cfg(target_os = "linux")]

use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
use vibehub_lib::{
    domain::ApiResult,
    error::ErrorCode,
    integration::{
        AppState, AuthorRequest, HandoffRequest, ProjectConfigurationInput, RelayRead,
        WorkspaceRootInput,
    },
    services::workbench::PrepareRelayExclude,
};

fn read<T: std::fmt::Debug>(result: ApiResult<T>) -> T {
    match result {
        ApiResult::Success { data, .. } => data,
        failure => panic!("Unexpected fixture failure: {failure:?}"),
    }
}

#[tokio::test]
#[ignore = "requires a built vr binary and an empty disposable VIBEREMOTE_HOME"]
async fn real_relay_reads_only_local_vr_state() {
    let vr = std::env::var_os("VR_E2E_BIN").expect("use a local VR binary");
    let vr_home = std::env::var_os("VIBEREMOTE_HOME").expect("use a disposable VR home");
    let vr_home = Path::new(&vr_home);
    assert!(vr_home.read_dir().unwrap().next().is_none());
    let temp = tempdir().unwrap();
    let home = temp.path().join("vibe");
    let workspace = temp.path().join("workspace");
    let private = workspace.join("private");
    let unpaired = workspace.join("unpaired");
    let git = temp.path().join("worktree");
    fs::create_dir_all(&private).unwrap();
    fs::create_dir_all(&unpaired).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::copy(vr, home.join("bin/vr")).unwrap();
    let state = AppState::open(temp.path().join("data"), home).unwrap();
    let discovery =
        serde_json::to_value(read(state.read_relay(RelayRead::Tools {}).await)).unwrap();
    let vr = discovery["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "vr")
        .unwrap();
    assert!(vr["cached"].is_null());
    assert_eq!(vr["candidates"][0]["trusted"], true);
    assert!(
        read(state.list_tasks()).is_empty(),
        "read does not create refresh tasks"
    );
    read(state.refresh_tools(Some("vr".into())).await);
    let root = read(
        state.create_workspace_root(
            serde_json::from_value::<WorkspaceRootInput>(json!({
                "name":"Fixture", "type":"private", "platform":"linux", "path":workspace,
                "scanDepth":2,"followSymlinks":false,"excludePatterns":[],"enabled":true
            }))
            .unwrap(),
        ),
    );
    let add_project = |name: &str, path: &Path| {
        read(state.add_project(ProjectConfigurationInput {
            workspace_root_id: root.id.clone(),
            name: name.into(),
            path: path.to_string_lossy().into_owned(),
        }))
    };
    let project = add_project("Registered name differs", &private);
    let unrelated = add_project("Unpaired project", &unpaired);
    let added = read(
        state
            .vr_core(
                "project.init",
                None,
                None,
                Some(&json!({"name":"the-pair", "private":private,"git":git,"confirm":true})),
            )
            .await,
    );
    let pair_id = added["pair"]["id"].as_str().unwrap();
    assert!(Command::new("git")
        .args([
            "-C",
            git.to_str().unwrap(),
            "remote",
            "add",
            "origin",
            "https://github.com/relay-fixture/example"
        ])
        .status()
        .unwrap()
        .success());
    // Seed only local VR metadata. No login, credential lookup or network operation.
    let account_registry = vr_home.join("git-accounts.json");
    fs::write(&account_registry, serde_json::to_vec(&json!({"schemaVersion":1,"authors":{},
        "accounts":{"fixture":{"alias":"fixture","login":"relay-fixture","githubId":91,"ghPath":"/not-installed/fixture-gh","revision":"fixture"}},"routes":[]
    })).unwrap()).unwrap();
    let files = [
        vr_home.join("state.json"),
        account_registry,
        git.join(".git/config"),
    ];
    let before: Vec<_> = files.iter().map(|path| fs::read(path).unwrap()).collect();
    let tasks = read(state.list_tasks()).len();
    let get_pairs = |project_id| state.read_relay(RelayRead::Pairs { project_id });
    let pairs = serde_json::to_value(read(get_pairs(project.id.clone()).await)).unwrap();
    assert_eq!(pairs["data"]["pairs"].as_array().unwrap().len(), 1);
    assert_eq!(pairs["data"]["pairs"][0]["id"], pair_id);
    let no_pairs = serde_json::to_value(read(get_pairs(unrelated.id.clone()).await)).unwrap();
    assert_eq!(no_pairs["data"]["pairs"], json!([]));
    let inspect = |project_id| {
        state.read_relay(RelayRead::Pair {
            project_id,
            pair_id: pair_id.into(),
        })
    };
    let detail = serde_json::to_value(read(inspect(project.id).await)).unwrap();
    assert_eq!(detail["data"]["worktree"]["ok"], true, "{detail}");
    assert_eq!(
        detail["data"]["identity"]["data"]["remotes"][0]["push"]["status"], "unbound",
        "{detail}"
    );
    assert_eq!(
        detail["data"]["identity"]["data"]["remotes"][0]["fetch"]["endpoint"]["owner"],
        "relay-fixture"
    );
    assert!(
        matches!(inspect(unrelated.id).await, ApiResult::Failure { error, .. } if error.code==ErrorCode::NotFound)
    );
    let accounts =
        serde_json::to_value(read(state.read_relay(RelayRead::Accounts {}).await)).unwrap();
    assert_eq!(accounts["data"][0]["subject"], "91");
    assert!(!accounts.to_string().contains("fixture-gh"));
    let account = serde_json::to_value(read(
        state
            .read_relay(RelayRead::Account {
                alias: "fixture".into(),
            })
            .await,
    ))
    .unwrap();
    assert_eq!(account["data"]["bindings"], json!([]));
    let coverage: Value =
        serde_json::to_value(read(state.read_relay(RelayRead::IdentityCoverage {}).await)).unwrap();
    assert_eq!(coverage["data"]["inspectedPairs"], 1);
    assert_eq!(coverage["data"]["unavailablePairs"], json!([]));
    assert_eq!(read(state.list_tasks()).len(), tasks);
    let after: Vec<_> = files.iter().map(|path| fs::read(path).unwrap()).collect();
    assert_eq!(
        before, after,
        "Relay reads must not touch VR, account or Git state"
    );
}

#[tokio::test]
#[ignore = "requires a built vr binary and an empty disposable VIBEREMOTE_HOME"]
async fn real_relay_exclude_is_project_bound_and_single_use() {
    let vr = std::env::var_os("VR_E2E_BIN").expect("use a local VR binary");
    let vr_home = std::env::var_os("VIBEREMOTE_HOME").expect("use a disposable VR home");
    let vr_home = Path::new(&vr_home);
    assert!(vr_home.read_dir().unwrap().next().is_none());
    let temp = tempdir().unwrap();
    let home = temp.path().join("vibe");
    let workspace = temp.path().join("workspace");
    let private = workspace.join("private");
    let other_private = workspace.join("other");
    let git = temp.path().join("git");
    fs::create_dir_all(private.join("scratch")).unwrap();
    fs::create_dir_all(&other_private).unwrap();
    fs::write(private.join("scratch/notes.md"), b"fixture stays private").unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::copy(vr, home.join("bin/vr")).unwrap();
    let state = AppState::open(temp.path().join("data"), home).unwrap();
    read(state.refresh_tools(Some("vr".into())).await);
    let root = read(
        state.create_workspace_root(
            serde_json::from_value(json!({
                "name":"Fixture", "type":"private", "platform":"linux", "path":workspace,
                "scanDepth":2,"followSymlinks":false,"excludePatterns":[],"enabled":true
            }))
            .unwrap(),
        ),
    );
    let add = |name: &str, p: &Path| {
        read(state.add_project(ProjectConfigurationInput {
            workspace_root_id: root.id.clone(),
            name: name.into(),
            path: p.to_string_lossy().into_owned(),
        }))
    };
    let project = add("First", &private);
    let other = add("Other", &other_private);
    let first = read(
        state
            .vr_core(
                "project.init",
                None,
                None,
                Some(&json!({"name":"first-pair","private":private,"git":git,"confirm":true})),
            )
            .await,
    );
    let other_pair = read(state.vr_core("project.init", None, None, Some(&json!({"name":"other-pair","private":other_private,"git":temp.path().join("git-other"),"confirm":true}))).await);
    let pair_id = first["pair"]["id"].as_str().unwrap();
    let target = |project_id: &str| PrepareRelayExclude {
        project_id: project_id.into(),
        pair_id: pair_id.into(),
        exclude: "scratch/".into(),
        profile_name: "private-rules".into(),
    };
    let state_file = vr_home.join("state.json");
    let before = fs::read(&state_file).unwrap();
    assert!(
        matches!(state.prepare_relay_exclude(target(&other.id)).await, ApiResult::Failure { error, .. } if error.code == ErrorCode::NotFound)
    );
    let initial = serde_json::to_value(read(
        state
            .read_relay(RelayRead::ExcludePreview {
                project_id: project.id.clone(),
                pair_id: pair_id.into(),
                exclude: "scratch/".into(),
            })
            .await,
    ))
    .unwrap();
    assert_eq!(initial["data"]["referencedBy"].as_array().unwrap().len(), 2);
    let review = || state.prepare_relay_exclude(target(&project.id));
    let canceled = read(review().await).confirmation_id.unwrap();
    assert!(read(state.discard_vr_exclude(canceled)));
    assert!(
        matches!(state.apply_vr_exclude(canceled).await,ApiResult::Failure {error,..} if error.code==ErrorCode::Conflict)
    );
    let moved = read(review().await).confirmation_id.unwrap();
    read(state.hide_project(&project.id));
    assert!(
        matches!(state.apply_vr_exclude(moved).await,ApiResult::Failure {error,..} if error.code==ErrorCode::Conflict)
    );
    read(state.restore_hidden_project(&project.id));
    assert_eq!(fs::read(&state_file).unwrap(), before);
    let stale = read(review().await).confirmation_id.unwrap();
    read(
        state
            .vr_core(
                "profile.add",
                None,
                None,
                Some(&json!({"name":"unrelated-change"})),
            )
            .await,
    );
    let after_drift = fs::read(&state_file).unwrap();
    assert!(
        matches!(state.apply_vr_exclude(stale).await,ApiResult::Failure {error,..} if error.code==ErrorCode::Conflict)
    );
    assert_eq!(fs::read(&state_file).unwrap(), after_drift);
    let approval = read(review().await).confirmation_id.unwrap();
    let profile = read(state.apply_vr_exclude(approval).await);
    assert_eq!(profile.name, "private-rules");
    assert!(profile
        .rules
        .exclude
        .iter()
        .any(|value| value == "scratch/"));
    assert!(
        matches!(state.apply_vr_exclude(approval).await,ApiResult::Failure {error,..} if error.code==ErrorCode::Conflict)
    );
    let pairs = read(state.vr_core("pair.list", None, None, None).await);
    let migrated = |id| {
        pairs["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|pair| pair["id"] == id)
            .unwrap()["profileId"]
            .as_str()
            .unwrap()
    };
    assert_eq!(migrated(pair_id), profile.id);
    assert_eq!(
        migrated(other_pair["pair"]["id"].as_str().unwrap()),
        other_pair["pair"]["profileId"]
    );
    assert_eq!(
        fs::read(private.join("scratch/notes.md")).unwrap(),
        b"fixture stays private"
    );
    assert!(!git.join("scratch").exists());
    assert!(!private.join("VERSION").exists());
}

#[tokio::test]
#[ignore = "requires reviewed VR and isolated VIBEREMOTE_HOME"]
async fn real_relay_handoff_copies_then_separately_reviews_and_blocks_conflicts() {
    let vr = std::env::var_os("VR_E2E_BIN").unwrap();
    let isolated = std::env::var_os("VIBEREMOTE_HOME").unwrap();
    assert!(Path::new(&isolated).read_dir().unwrap().next().is_none());
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("hub");
    let base = tmp.path().join("workspace");
    let private = base.join("private");
    let git = tmp.path().join("worktree");
    fs::create_dir_all(&private).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::copy(vr, home.join("bin/vr")).unwrap();
    let state = AppState::open(tmp.path().join("data"), home).unwrap();
    read(state.refresh_tools(Some("vr".into())).await);
    let workspace=read(state.create_workspace_root(serde_json::from_value(json!({"name":"Fixture","type":"private","platform":"linux","path":base,"scanDepth":2,"followSymlinks":false,"excludePatterns":[],"enabled":true})).unwrap()));
    let project = read(state.add_project(ProjectConfigurationInput {
        workspace_root_id: workspace.id,
        name: "Lumen fixture".into(),
        path: private.to_string_lossy().into_owned(),
    }));
    let init = read(
        state
            .vr_core(
                "project.init",
                None,
                None,
                Some(&json!({"name":"lumen","private":private,"git":git,"confirm":true})),
            )
            .await,
    );
    let project_id = &project.id;
    let pair_id = init["pair"]["id"].as_str().unwrap();
    let exclude = read(
        state
            .prepare_relay_exclude(PrepareRelayExclude {
                project_id: project_id.into(),
                pair_id: pair_id.into(),
                exclude: "scratch/".into(),
                profile_name: "lumen-rules".into(),
            })
            .await,
    );
    read(
        state
            .apply_vr_exclude(exclude.confirmation_id.unwrap())
            .await,
    );
    let git_run = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&git)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    fs::write(private.join("theme.txt"), "slate\n").unwrap();
    fs::write(git.join("theme.txt"), "slate\n").unwrap();
    git_run(&["add", "--", "theme.txt"]);
    git_run(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-m",
        "fixture",
    ]);
    let head = git_run(&["rev-parse", "HEAD"]);
    let index = fs::read(git.join(".git/index")).unwrap();
    let baseline = read(
        state
            .vr_core("sync.plan", Some(pair_id), Some("private-to-git"), None)
            .await,
    );
    read(
        state
            .vr_core(
                "sync.apply",
                baseline["plan"]["id"].as_str(),
                None,
                Some(&json!({"confirm":true})),
            )
            .await,
    );
    fs::create_dir(private.join("scratch")).unwrap();
    fs::write(private.join("scratch/notes.txt"), "private notes\n").unwrap();
    fs::write(private.join(".env"), "fixture, not a secret\n").unwrap();
    fs::write(private.join("theme.txt"), "iris\n").unwrap();
    fs::write(private.join("usage.md"), "usage\n").unwrap();
    let prepare = || {
        state.relay_handoff(HandoffRequest::Prepare {
            project_id: project_id.into(),
            pair_id: pair_id.into(),
        })
    };
    let confirm = |value: &Value| {
        state.relay_handoff(HandoffRequest::Confirm {
            project_id: project_id.into(),
            pair_id: pair_id.into(),
            confirmation_id: serde_json::from_value(value["data"]["confirmationId"].clone())
                .unwrap(),
        })
    };
    let read_final = || {
        state.relay_handoff(HandoffRequest::ReadFinal {
            project_id: project_id.into(),
            pair_id: pair_id.into(),
        })
    };
    let record = |diff: &Value, untracked_reviewed| {
        state.relay_handoff(HandoffRequest::RecordFinal {
            project_id: project_id.into(),
            pair_id: pair_id.into(),
            review_id: serde_json::from_value(diff["data"]["reviewId"].clone()).unwrap(),
            untracked_reviewed,
        })
    };
    let pack = |res| serde_json::to_value(read(res)).unwrap();
    let stale = pack(prepare().await);
    fs::write(private.join("usage.md"), "USAGE\n").unwrap();
    assert_eq!(pack(confirm(&stale).await)["kind"], "rejected");
    assert_eq!(fs::read(git.join("theme.txt")).unwrap(), b"slate\n");
    assert!(!git.join("usage.md").exists());
    fs::write(private.join("usage.md"), "usage\n").unwrap();
    let approved = pack(prepare().await);
    let copies = approved["data"]["preview"]["operations"]
        .as_array()
        .unwrap();
    assert_eq!(
        copies
            .iter()
            .map(|v| v["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["theme.txt", "usage.md"]
    );
    assert_eq!(pack(confirm(&approved).await)["data"]["phase"], "read-back");
    assert_eq!(pack(confirm(&approved).await)["kind"], "rejected");
    assert!(!git.join(".env").exists());
    assert!(!git.join("scratch").exists());
    fs::write(git.join(".env"), "private fixture value\n").unwrap();
    let incomplete = pack(read_final().await);
    assert!(incomplete["data"]["reviewId"].is_null());
    assert_eq!(incomplete["data"]["hiddenChanges"], 1);
    assert!(!incomplete.to_string().contains(".env"));
    assert!(!incomplete.to_string().contains("private fixture value"));
    fs::remove_file(git.join(".env")).unwrap();
    let diff = pack(read_final().await);
    assert_eq!(diff["data"]["unstaged"], json!(["theme.txt"]));
    assert_eq!(diff["data"]["untracked"], json!(["usage.md"]));
    assert!(diff["data"]["patch"].as_str().unwrap().contains("+iris"));
    assert!(!diff["data"]["patch"].as_str().unwrap().contains("usage.md"));
    fs::write(git.join("usage.md"), "USAGE\n").unwrap();
    assert!(
        matches!(record(&diff,true).await, ApiResult::Failure { error,.. } if error.code==ErrorCode::Conflict)
    );
    fs::write(git.join("usage.md"), "usage\n").unwrap();
    let diff = pack(read_final().await);
    assert!(matches!(
        record(&diff, false).await,
        ApiResult::Failure { .. }
    ));
    let diff = pack(read_final().await);
    assert_eq!(pack(record(&diff, true).await)["kind"], "recorded");
    assert_eq!(fs::read(git.join(".git/index")).unwrap(), index);
    assert_eq!(git_run(&["rev-parse", "HEAD"]), head);
    let no_copy = pack(prepare().await);
    assert!(no_copy["data"]["confirmationId"].is_null());
    assert_eq!(no_copy["data"]["pending"]["phase"], "no-copy");
    let diff = pack(read_final().await);
    assert_eq!(pack(record(&diff, true).await)["data"]["copied"], 0);
    fs::write(private.join("theme.txt"), "private change\n").unwrap();
    fs::write(git.join("theme.txt"), "git change\n").unwrap();
    fs::write(private.join("independent.txt"), "would copy\n").unwrap();
    let blocked = pack(prepare().await);
    assert_eq!(
        blocked["data"]["preview"]["conflicts"][0]["reason"],
        "both_modified"
    );
    assert!(blocked["data"]["confirmationId"].is_null());
    assert_eq!(fs::read(git.join("theme.txt")).unwrap(), b"git change\n");
    assert!(!git.join("independent.txt").exists());
    fs::write(git.join("theme.txt"), "iris\n").unwrap();
    fs::remove_file(private.join("theme.txt")).unwrap();
    let deletion = pack(prepare().await);
    assert_eq!(
        deletion["data"]["preview"]["conflicts"][0]["reason"],
        "deletion_disabled"
    );
    assert!(deletion["data"]["confirmationId"].is_null());
    assert_eq!(fs::read(git.join("theme.txt")).unwrap(), b"iris\n");
    assert!(!git.join("independent.txt").exists());
}

#[tokio::test]
#[ignore = "requires reviewed VR and isolated VIBEREMOTE_HOME"]
async fn real_relay_author_changes_only_one_pair_and_consumes_approval() {
    let vr = std::env::var_os("VR_E2E_BIN").unwrap();
    let isolated = std::env::var_os("VIBEREMOTE_HOME").unwrap();
    let store = Path::new(&isolated);
    assert!(store.read_dir().unwrap().next().is_none());
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("vibe");
    let base = tmp.path().join("workspace");
    let private = base.join("private");
    let unrelated = base.join("other");
    let git = tmp.path().join("worktree");
    fs::create_dir_all(&private).unwrap();
    fs::create_dir_all(&unrelated).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::copy(vr, home.join("bin/vr")).unwrap();
    let state = AppState::open(tmp.path().join("data"), home).unwrap();
    read(state.refresh_tools(Some("vr".into())).await);
    let workspace=read(state.create_workspace_root(serde_json::from_value(json!({"name":"Fixture","type":"private","platform":"linux","path":base,"scanDepth":2,"followSymlinks":false,"excludePatterns":[],"enabled":true})).unwrap()));
    let add = |name: &str, path: &Path| {
        read(state.add_project(ProjectConfigurationInput {
            workspace_root_id: workspace.id.clone(),
            name: name.into(),
            path: path.to_string_lossy().into_owned(),
        }))
    };
    let project = add("First", &private);
    let other = add("Other", &unrelated);
    let init = read(
        state
            .vr_core(
                "project.init",
                None,
                None,
                Some(&json!({"name":"first-pair","private":private,"git":git,"confirm":true})),
            )
            .await,
    );
    let other_init=read(state.vr_core("project.init",None,None,Some(&json!({"name":"other-pair","private":unrelated,"git":tmp.path().join("other-worktree"),"confirm":true}))).await);
    let pair_id = init["pair"]["id"].as_str().unwrap();
    let other_pair = other_init["pair"]["id"].as_str().unwrap();
    let run_git = |argv: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&git)
            .args(argv)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    run_git(&["config", "user.name", "Repository Local"]);
    run_git(&["config", "user.email", "repo@example.invalid"]);
    run_git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-m",
        "fixture",
    ]);
    let head = run_git(&["rev-parse", "HEAD"]);
    let registry_file = store.join("git-accounts.json");
    let baseline = json!({"schemaVersion":1,"accounts":{"reader":{"alias":"reader","login":"example-reader","githubId":47,"ghPath":"/fixture/not-installed/gh","revision":"fixture"}},"routes":[{"id":uuid::Uuid::new_v4(),"pairId":pair_id,"remote":"origin","direction":"fetch","account":"reader","githubId":47,"owner":"example","repository":"demo","endpointHash":"fixture","gitRoot":git,"gitDirIdentity":"fixture"}],"authors":{(other_pair):{"id":uuid::Uuid::new_v4(),"name":"Other author","email":"other@example.invalid"}}});
    fs::write(&registry_file, serde_json::to_vec(&baseline).unwrap()).unwrap();
    let prepare = |project_id: &str, pair_id: &str, change: Value| {
        state.relay_author(
            serde_json::from_value(
                json!({"kind":"prepare","projectId":project_id,"pairId":pair_id,"change":change}),
            )
            .unwrap(),
        )
    };
    let confirm = |project_id: &str, review: &Value| {
        state.relay_author(AuthorRequest::Confirm {
            project_id: project_id.into(),
            pair_id: pair_id.into(),
            confirmation_id: serde_json::from_value(review["data"]["confirmationId"].clone())
                .unwrap(),
        })
    };
    let read_json =
        |file: &Path| -> Value { serde_json::from_slice(&fs::read(file).unwrap()).unwrap() };
    let pack = |result| serde_json::to_value(read(result)).unwrap();
    let bind = json!({"kind":"bind","name":"Reviewed Author","email":"author@example.invalid"});
    assert!(
        matches!(prepare(&other.id,pair_id,bind.clone()).await,ApiResult::Failure{error,..} if error.code==ErrorCode::NotFound)
    );
    let stale = pack(prepare(&project.id, pair_id, bind.clone()).await);
    assert_eq!(
        stale["data"]["before"]["repositoryLocal"]["name"],
        "Repository Local"
    );
    assert_eq!(read_json(&registry_file), baseline);
    run_git(&["config", "user.name", "New Local"]);
    let repo_config = fs::read(git.join(".git/config")).unwrap();
    assert_eq!(pack(confirm(&project.id, &stale).await)["kind"], "rejected");
    assert_eq!(read_json(&registry_file), baseline);
    let approval = pack(prepare(&project.id, pair_id, bind.clone()).await);
    assert_eq!(
        pack(confirm(&other.id, &approval).await)["kind"],
        "rejected"
    );
    let bound = pack(confirm(&project.id, &approval).await);
    assert_eq!(bound["kind"], "applied");
    assert_eq!(bound["data"]["repositoryLocal"]["name"], "New Local");
    assert_eq!(bound["data"]["bound"]["email"], "author@example.invalid");
    assert_eq!(
        pack(confirm(&project.id, &approval).await)["kind"],
        "rejected"
    );
    let actual = read_json(&registry_file);
    for field in ["accounts", "routes"] {
        assert_eq!(actual[field], baseline[field]);
    }
    assert_eq!(
        actual["authors"][other_pair],
        baseline["authors"][other_pair]
    );
    assert!(pack(prepare(&project.id, pair_id, bind).await)["data"]["confirmationId"].is_null());
    let removal = pack(prepare(&project.id, pair_id, json!({"kind":"unbind"})).await);
    let id = serde_json::from_value(removal["data"]["confirmationId"].clone()).unwrap();
    assert_eq!(
        pack(
            state
                .relay_author(AuthorRequest::Discard {
                    confirmation_id: id
                })
                .await
        )["data"],
        true
    );
    assert_eq!(
        pack(confirm(&project.id, &removal).await)["kind"],
        "rejected"
    );
    let removal = pack(prepare(&project.id, pair_id, json!({"kind":"unbind"})).await);
    let result = pack(confirm(&project.id, &removal).await);
    assert_eq!(result["kind"], "applied");
    assert!(result["data"]["bound"].is_null());
    assert_eq!(read_json(&registry_file), baseline);
    assert_eq!(fs::read(git.join(".git/config")).unwrap(), repo_config);
    assert_eq!(run_git(&["rev-parse", "HEAD"]), head);
}
