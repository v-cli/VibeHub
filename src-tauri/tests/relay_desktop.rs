#![cfg(target_os = "linux")]

use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
use vibehub_lib::{
    atlas_protocol::{
        AtlasExcludeRequest, AtlasHandoffRequest, ExcludeAction, ExcludeOutcome, HandoffAction,
        HandoffOutcome, HandoffPhase, HandoffScope, MetadataOutcome, MetadataRequest, ReadFailure,
        ReadRequest, Readout,
    },
    domain::ApiResult,
    error::ErrorCode,
    integration::{
        AppState, AuthorRequest, HandoffRequest, ProjectConfigurationInput, RelayRead,
        WorkspaceRootInput,
    },
    repositories::{
        PairingRepository, ProjectPair, SqliteRepository, StoredManifestEntry, StoredSyncManifest,
        SyncManifestRepository, SyncProfile,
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

fn fixture_git(git: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git")
        .arg("-C")
        .arg(git)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

async fn seed_handoff(base: &Path, git: &Path, home: &Path) -> (AppState, String, String, String) {
    seed_handoff_with_rules(base, git, home, true, true).await
}

async fn seed_handoff_with_rules(
    base: &Path,
    git: &Path,
    home: &Path,
    exclude_scratch: bool,
    establish_baseline: bool,
) -> (AppState, String, String, String) {
    let vr = std::env::var_os("VR_E2E_BIN").expect("use a built, reviewed local VR binary");
    let private = base.join("private");
    fs::create_dir_all(&private).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::copy(vr, home.join("bin/vr")).unwrap();
    let atlas_vr_home = home.join("vr");
    let state = AppState::open_atlas(home.to_path_buf()).unwrap();
    let workspace=read(state.create_workspace_root(serde_json::from_value(json!({"name":"Fixture","type":"private","platform":"linux","path":base,"scanDepth":2,"followSymlinks":false,"excludePatterns":[],"enabled":true})).unwrap()));
    let project = read(state.add_project(ProjectConfigurationInput {
        workspace_root_id: workspace.id,
        name: "Lumen fixture".into(),
        path: private.to_string_lossy().into_owned(),
    }));
    assert_eq!(
        state
            .atlas_read(ReadRequest::Pairs {
                project_id: project.id.clone()
            })
            .await,
        Err(ReadFailure::CapabilityUnavailable)
    );
    assert!(
        !atlas_vr_home.exists(),
        "unapproved tool must not be started"
    );
    read(state.refresh_tools(Some("vr".into())).await);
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
    if exclude_scratch {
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
    }
    let git_run = |args: &[&str]| fixture_git(git, args);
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
    if establish_baseline {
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
    }
    fs::create_dir(private.join("scratch")).unwrap();
    fs::write(private.join("scratch/notes.txt"), "private notes\n").unwrap();
    fs::write(private.join(".env"), "fixture, not a secret\n").unwrap();
    if establish_baseline {
        fs::write(private.join("theme.txt"), "iris\n").unwrap();
    }
    fs::write(private.join("usage.md"), "usage\n").unwrap();
    (
        state,
        project.id,
        project.workspace_root_id,
        pair_id.to_owned(),
    )
}

#[tokio::test]
#[ignore = "seeds a new disposable desktop e2e fixture only"]
async fn seed_atlas_desktop_fixture() {
    let scratch = std::env::var_os("ATLAS_TEST_ROOT").expect("use a new disposable directory");
    let scratch = Path::new(&scratch);
    // Refuse existing fixture data (including stable host or real project data).
    fs::create_dir(scratch.join("candidate")).unwrap();
    let fixture = scratch.join("candidate");
    let mode = std::env::var("ATLAS_TEST_MODE");
    let (state, lumen_id, workspace_root_id, vr_pair_id) = seed_handoff_with_rules(
        &fixture.join("workspace"),
        &fixture.join("worktree"),
        &fixture.join("data/com.v-cli.vibehub.atlas"),
        mode.as_deref() != Ok("exclude"),
        true,
    )
    .await;
    if mode.as_deref() == Ok("handoff") {
        read(state.create_git_identity(serde_json::from_value(json!({
            "name":"Atlas fixture author", "provider":"github", "host":"github.com",
            "authMethod":"https_helper", "commitAuthorName":"Lumen Fixture", "signingMethod":"none"
        })).unwrap()));
        let vr_home = fixture.join("data/com.v-cli.vibehub.atlas/vr");
        // Offline fixture record only; never query GitHub or run gh.
        fs::write(vr_home.join("git-accounts.json"), serde_json::to_vec(&json!({
            "schemaVersion":1, "authors":{}, "routes":[], "accounts":{
                "atlas-reviewer":{"alias":"atlas-reviewer", "login":"fixture-reviewer", "githubId":91,
                    "ghPath":"/not-installed/fixture-gh", "revision":"fixture"}
            }
        })).unwrap()).unwrap();
    }
    if mode.as_deref() == Ok("register") {
        for name in ["import-ready", "another-ready"] {
            let folder = fixture.join("workspace").join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("keep.txt"), "fixture unchanged\n").unwrap();
        }
        for (name, enabled) in [("Disabled fixture", false), ("Offline fixture", true)] {
            let path = fixture.join(name);
            fs::create_dir(&path).unwrap();
            read(state.create_workspace_root(serde_json::from_value(json!({
                "name":name, "path":path, "type":"private", "platform":"linux", "scanDepth":2,
                "followSymlinks":false, "excludePatterns":[], "enabled":enabled
            })).unwrap()));
            if enabled {
                fs::remove_dir(&path).unwrap();
            }
        }
        std::os::unix::fs::symlink(
            fixture.join("Disabled fixture"),
            fixture.join("workspace/escape-link"),
        )
        .unwrap();
    } else if mode.as_deref() == Ok("relocate") {
        for (directory, name) in [
            ("moved", "Relocation workspace"),
            ("duplicate", "Occupied workspace"),
            ("escape", "Out-of-scope fixture"),
        ] {
            let path = fixture.join(directory);
            fs::create_dir(&path).unwrap();
            let child = path.join("private");
            if directory == "escape" {
                std::os::unix::fs::symlink(fixture.join("workspace/private"), &child).unwrap();
            } else {
                fs::create_dir(&child).unwrap();
                fs::write(child.join("keep.txt"), format!("{directory} fixture\n")).unwrap();
            }
            let root = read(state.create_workspace_root(serde_json::from_value(json!({
                "name":name, "path":path, "type":"private", "platform":"linux", "scanDepth":2,
                "followSymlinks":false, "excludePatterns":[], "enabled":true
            })).unwrap()));
            if directory == "duplicate" {
                read(state.add_project(ProjectConfigurationInput {
                    workspace_root_id: root.id,
                    name: "Occupied fixture".into(),
                    path: child.to_str().unwrap().into(),
                }));
            }
        }
    } else if matches!(
        mode.as_deref(),
        Ok("catalog"
            | "hub-unlink"
            | "hub-create"
            | "hub-edit"
            | "hub-profiles"
            | "profile-create")
    ) {
        let add = |name: &str, dir: &str| {
            let path = fixture.join("workspace").join(dir);
            fs::create_dir(&path).unwrap();
            let project = read(state.add_project(ProjectConfigurationInput {
                workspace_root_id: workspace_root_id.clone(),
                name: name.into(),
                path: path.to_str().unwrap().into(),
            }));
            (project, path)
        };
        let (unpaired, _) = add("Unpaired fixture", "unpaired");
        let (_, offline) = add("Offline fixture", "offline");
        fs::remove_dir(&offline).unwrap();
        let (hidden, _) = add("Hidden fixture", "hidden");
        read(state.hide_project(&hidden.id));
        assert_eq!(
            state
                .atlas_read(ReadRequest::ProjectDetail {
                    project_id: hidden.id.clone()
                })
                .await,
            Err(ReadFailure::NotFound)
        );
        let catalog_projects: Vec<_> = (1..=26)
            .map(|id| add(&format!("Z catalog fixture {id:02}"), &format!("z-{id:02}")).0)
            .collect();
        read(
            state
                .vr_core(
                    "project.init",
                    None,
                    None,
                    Some(&json!({
                        "name":"lumen-alt", "private":fixture.join("workspace/private"),
                        "git":fixture.join("alt-tree"), "confirm":true
                    })),
                )
                .await,
        );
        let git_root = read(state.create_workspace_root(serde_json::from_value(json!({
            "name":"Git fixture workspace", "path":fixture, "type":"git", "platform":"linux", "scanDepth":2,
            "followSymlinks":false, "excludePatterns":[], "enabled":true
        })).unwrap()));
        let target = read(state.add_project(ProjectConfigurationInput {
            workspace_root_id: git_root.id.clone(),
            name: "Z Hub Git fixture".into(),
            path: fixture.join("worktree").to_str().unwrap().into(),
        }));
        let register_git = |dir: &str, label: &str| {
            let path = fixture.join(dir);
            fs::create_dir(&path).unwrap();
            fixture_git(&path, &["init", "-b", "main"]);
            read(state.add_project(ProjectConfigurationInput {
                workspace_root_id: git_root.id.clone(),
                name: label.into(),
                path: path.to_str().unwrap().into(),
            }))
        };
        let new_target = matches!(mode.as_deref(), Ok("hub-create" | "hub-edit"))
            .then(|| register_git("hub-new-target", "New Hub target fixture"));
        if new_target.is_some() {
            read(state.create_git_identity(serde_json::from_value(json!({
                "name":"Fixture Git identity", "host":"example.invalid", "provider":"generic",
                "authMethod":"ssh", "signingMethod":"none"
            })).unwrap()));
        }
        let repo =
            SqliteRepository::open(fixture.join("data/com.v-cli.vibehub.atlas/vibegui.sqlite3"))
                .unwrap();
        let now = "2026-12-19T00:00:00Z";
        let shared = SyncProfile::mvp("hub-shared-fixture", "Hub shared fixture Profile", now);
        repo.create_sync_profile(&shared).unwrap();
        let pair = ProjectPair::mvp(
            "hub-fixture-lumen",
            "lumen",
            &lumen_id,
            &target.id,
            &shared.id,
            now,
        );
        let hidden_pair = ProjectPair::mvp(
            "hub-fixture-hidden",
            "Hidden-side link",
            &hidden.id,
            &target.id,
            &shared.id,
            now,
        );
        repo.create_project_pair(&pair).unwrap();
        repo.create_project_pair(&hidden_pair).unwrap();
        let manifest = StoredSyncManifest {
            pair_id: pair.id.clone(),
            version: 1,
            source_version_hash: "fixture".into(),
            target_version_hash: "fixture".into(),
            profile_version_hash: "fixture".into(),
            identity_version_hash: "fixture".into(),
            last_synced_at: now.into(),
            created_at: now.into(),
            entries: ["one.txt", "two.txt"]
                .into_iter()
                .map(|name| {
                    (
                        name.into(),
                        StoredManifestEntry {
                            relative_path: name.into(),
                            size: None,
                            mtime_ms: None,
                            content_hash: None,
                            source_hash: None,
                            target_hash: None,
                            last_synced_at: now.into(),
                        },
                    )
                })
                .collect(),
        };
        repo.save_sync_manifest(&manifest).unwrap();
        let impact = |project_id: String, hub_pair_id: String| {
            state.atlas_read(ReadRequest::HubUnlinkPreview {
                project_id,
                hub_pair_id,
            })
        };
        assert!(
            matches!(impact(lumen_id.clone(), pair.id.clone()).await, Ok(Readout::HubUnlinkPreview(row)) if row.manifest_present && row.manifest_entries == 2 && row.other_profile_references == 1)
        );
        assert_eq!(
            impact(lumen_id, vr_pair_id).await,
            Err(ReadFailure::NotFound)
        );
        assert_eq!(
            impact(unpaired.id, pair.id.clone()).await,
            Err(ReadFailure::NotFound)
        );
        assert_eq!(
            impact(hidden.id, hidden_pair.id.clone()).await,
            Err(ReadFailure::NotFound)
        );
        if mode.as_deref() == Ok("hub-profiles") {
            let unused = SyncProfile::mvp("hub-unused-fixture", "Unused Hub fixture Profile", now);
            repo.create_sync_profile(&unused).unwrap();
            for number in 1..=23 {
                repo.create_sync_profile(&SyncProfile::mvp(
                    format!("hub-list-{number:02}"),
                    format!("ZZ Directory fixture {number:02}"),
                    now,
                ))
                .unwrap();
            }
            for (index, project) in catalog_projects.iter().take(22).enumerate() {
                let mut pair = ProjectPair::mvp(
                    format!("hub-reference-{index:02}"),
                    format!("Z Profile reference {index:02}"),
                    &project.id,
                    &target.id,
                    &shared.id,
                    now,
                );
                if index == 0 {
                    pair.sync_direction = vibehub_lib::repositories::SyncDirection::Bidirectional;
                }
                repo.create_project_pair(&pair).unwrap();
                if index == 0 {
                    repo.save_sync_manifest(&StoredSyncManifest {
                        pair_id: pair.id,
                        entries: Default::default(),
                        ..manifest.clone()
                    })
                    .unwrap();
                }
            }
            repo.save_sync_manifest(&StoredSyncManifest {
                pair_id: hidden_pair.id.clone(),
                entries: Default::default(),
                ..manifest.clone()
            })
            .unwrap();
        }
        if mode.as_deref() == Ok("hub-edit") {
            register_git("hub-edit-target", "Alternate Hub target fixture");
            let alternate = SyncProfile::mvp("hub-edit-profile", "Alternate Hub Profile", now);
            repo.create_sync_profile(&alternate).unwrap();
            repo.create_project_pair(&ProjectPair::mvp(
                "hub-fixture-free",
                "Hub editable fixture",
                &pair.private_project_id,
                &new_target.unwrap().id,
                &shared.id,
                now,
            ))
            .unwrap();
        }
        assert!(
            matches!(impact(target.id, hidden_pair.id).await, Ok(Readout::HubUnlinkPreview(row)) if row.pair.private_project.is_none() && row.manifest_entries == 0 && row.manifest_present == (mode.as_deref() == Ok("hub-profiles")))
        );
        assert_eq!(repo.get_sync_manifest(&pair.id).unwrap(), Some(manifest));
    } else if mode.as_deref() == Ok("measure") {
        let path = fixture.join("workspace/unpaired");
        fs::create_dir(&path).unwrap();
        read(state.add_project(ProjectConfigurationInput {
            workspace_root_id,
            name: "Unpaired fixture".into(),
            path: path.to_str().unwrap().into(),
        }));
    } else if matches!(
        mode.as_deref(),
        Ok("handoff" | "exclude" | "pair-directory")
    ) {
        let private = fixture.join("workspace/orbit");
        let git = fixture.join("orbit-tree");
        fs::create_dir(&private).unwrap();
        read(state.add_project(ProjectConfigurationInput {
            workspace_root_id,
            name: "Orbit fixture".into(),
            path: private.to_str().unwrap().into(),
        }));
        let init = read(
            state
                .vr_core(
                    "project.init",
                    None,
                    None,
                    Some(&json!({
                        "name":"orbit", "private":private, "git":git, "confirm":true
                    })),
                )
                .await,
        );
        let pair_id = init["pair"]["id"].as_str().unwrap();
        fs::write(private.join("conflict.txt"), "baseline\n").unwrap();
        fs::write(git.join("conflict.txt"), "baseline\n").unwrap();
        fixture_git(&git, &["add", "--", "conflict.txt"]);
        fixture_git(
            &git,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "fixture",
            ],
        );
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
        fs::write(private.join("conflict.txt"), "private edit\n").unwrap();
        fs::write(git.join("conflict.txt"), "target edit\n").unwrap();
        fs::write(private.join("would-copy.txt"), "not on target\n").unwrap();
    }
}

#[tokio::test]
#[ignore = "requires reviewed local VR and a disposable workspace"]
async fn atlas_exclude_requires_the_scoped_approval_and_preserves_handoff_review() {
    let tmp = tempdir().unwrap();
    let git = tmp.path().join("tree");
    let (state, project_id, _, pair_id) = seed_handoff_with_rules(
        &tmp.path().join("workspace"),
        &git,
        &tmp.path().join("candidate"),
        false,
        true,
    )
    .await;
    let scope = HandoffScope {
        project_id,
        pair_id,
    };
    let other = HandoffScope {
        project_id: "unregistered".into(),
        ..scope.clone()
    };
    let request = |scope: &HandoffScope, action| {
        state.atlas_exclude(AtlasExcludeRequest {
            scope: scope.clone(),
            action,
        })
    };
    let prepare = || async {
        let ExcludeOutcome::Prepared(review) = request(&scope, ExcludeAction::Prepare {})
            .await
            .unwrap()
            .outcome
        else {
            panic!("expected exclude review");
        };
        review.confirmation_id.unwrap()
    };
    let confirm = |confirmation_id| ExcludeAction::Confirm { confirmation_id };
    let discard = |confirmation_id| ExcludeAction::Discard { confirmation_id };
    let id = prepare().await;
    request(&other, discard(id.clone())).await.unwrap();
    assert_eq!(
        request(&other, confirm(id.clone())).await.unwrap().outcome,
        ExcludeOutcome::Rejected
    );
    let prepared = state
        .atlas_handoff(AtlasHandoffRequest {
            scope: scope.clone(),
            action: HandoffAction::Prepare,
        })
        .await
        .unwrap();
    let HandoffOutcome::Prepared(plan) = prepared.outcome else {
        panic!("expected handoff review");
    };
    let review_id = plan.confirmation_id.unwrap();
    assert_eq!(
        request(&scope, ExcludeAction::Prepare {}).await,
        Err(ReadFailure::ScopeChanged)
    );
    assert_eq!(
        request(&scope, confirm(id)).await.unwrap().outcome,
        ExcludeOutcome::Rejected
    );
    state
        .atlas_handoff(AtlasHandoffRequest {
            scope: scope.clone(),
            action: HandoffAction::Discard { review_id },
        })
        .await
        .unwrap();
    let cancelled = prepare().await;
    request(&scope, discard(cancelled.clone())).await.unwrap();
    assert_eq!(
        request(&scope, confirm(cancelled)).await.unwrap().outcome,
        ExcludeOutcome::Rejected
    );
    let id = prepare().await;
    request(&other, discard(id.clone())).await.unwrap();
    assert_eq!(
        request(&other, confirm(id.clone())).await.unwrap().outcome,
        ExcludeOutcome::Rejected
    );
    assert!(
        matches!(request(&scope, confirm(id.clone())).await.unwrap().outcome,
        ExcludeOutcome::Applied(profile) if profile.excludes.iter().any(|rule| rule == "scratch/"))
    );
    assert_eq!(
        state
            .atlas_read(ReadRequest::HandoffPreview {
                project_id: scope.project_id.clone(),
                pair_id: scope.pair_id.clone(),
            })
            .await,
        Err(ReadFailure::BaselineReviewRequired)
    );
    assert_eq!(
        request(&scope, confirm(id)).await.unwrap().outcome,
        ExcludeOutcome::Rejected
    );
    assert!(tmp
        .path()
        .join("workspace/private/scratch/notes.txt")
        .is_file());
    assert!(!git.join("scratch").exists());
}

#[tokio::test]
#[ignore = "requires reviewed local VR and a disposable workspace"]
async fn atlas_pair_directory_rule_only_excludes_the_reviewed_subtree() {
    let tmp = tempdir().unwrap();
    let base = tmp.path().join("workspace");
    let git = tmp.path().join("tree");
    let (state, project_id, _, pair_id) =
        seed_handoff_with_rules(&base, &git, &tmp.path().join("candidate"), false, false).await;
    let scope = HandoffScope {
        project_id,
        pair_id,
    };
    for dir in ["docs/drafts", "docs/final", "nested/docs/drafts"] {
        let folder = base.join("private").join(dir);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("note.txt"), "fixture").unwrap();
    }
    let send = |action| {
        state.atlas_exclude(AtlasExcludeRequest {
            scope: scope.clone(),
            action,
        })
    };
    let preview = || async {
        let Readout::HandoffPreview(data) = state
            .atlas_read(ReadRequest::HandoffPreview {
                project_id: scope.project_id.clone(),
                pair_id: scope.pair_id.clone(),
            })
            .await
            .unwrap()
        else {
            panic!("expected unsaved preview")
        };
        data.preview
            .operations
            .into_iter()
            .map(|row| row.path)
            .collect::<Vec<_>>()
    };
    let prepare = |directory: &str| {
        send(ExcludeAction::PrepareDirectory {
            directory: directory.into(),
        })
    };
    assert_eq!(prepare("../docs").await, Err(ReadFailure::InvalidArgument));
    let ExcludeOutcome::Prepared(stale) = prepare("docs/final").await.unwrap().outcome else {
        panic!("expected competing review")
    };
    let ExcludeOutcome::Prepared(review) = prepare("docs/drafts").await.unwrap().outcome else {
        panic!("expected directory review")
    };
    assert!(preview().await.contains(&"docs/drafts/note.txt".into()));
    let confirmation_id = review.confirmation_id.unwrap();
    assert_eq!(review.proposed.excludes, ["docs/drafts/**"]);
    assert_eq!(
        send(ExcludeAction::Confirm { confirmation_id })
            .await
            .unwrap()
            .outcome,
        ExcludeOutcome::Applied(review.proposed)
    );
    let after = preview().await;
    assert!(!after.contains(&"docs/drafts/note.txt".into()));
    assert!(after.contains(&"docs/final/note.txt".into()));
    assert!(after.contains(&"nested/docs/drafts/note.txt".into()));
    assert_eq!(
        send(ExcludeAction::Confirm {
            confirmation_id: stale.confirmation_id.unwrap()
        })
        .await
        .unwrap()
        .outcome,
        ExcludeOutcome::Rejected
    );
    assert_eq!(preview().await, after);
    assert!(base.join("private/docs/drafts/note.txt").is_file());
    assert!(!git.join("docs").exists());
}

#[tokio::test]
#[ignore = "requires reviewed local VR and a disposable workspace"]
async fn atlas_exclude_fresh_pair_drops_scratch_from_preview() {
    let tmp = tempdir().unwrap();
    let base = tmp.path().join("workspace");
    let git = tmp.path().join("tree");
    let (state, project_id, _, pair_id) =
        seed_handoff_with_rules(&base, &git, &tmp.path().join("candidate"), false, false).await;
    let scope = HandoffScope {
        project_id,
        pair_id,
    };
    let preview = || async {
        let Readout::HandoffPreview(data) = state
            .atlas_read(ReadRequest::HandoffPreview {
                project_id: scope.project_id.clone(),
                pair_id: scope.pair_id.clone(),
            })
            .await
            .unwrap()
        else {
            panic!("expected fresh unsaved preview");
        };
        data.preview
            .operations
            .into_iter()
            .map(|row| row.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(preview().await, ["scratch/notes.txt", "usage.md"]);
    let ExcludeOutcome::Prepared(review) = state
        .atlas_exclude(AtlasExcludeRequest {
            scope: scope.clone(),
            action: ExcludeAction::Prepare {},
        })
        .await
        .unwrap()
        .outcome
    else {
        panic!("expected exclude review");
    };
    assert!(matches!(
        state
            .atlas_exclude(AtlasExcludeRequest {
                scope: scope.clone(),
                action: ExcludeAction::Confirm {
                    confirmation_id: review.confirmation_id.unwrap()
                },
            })
            .await
            .unwrap()
            .outcome,
        ExcludeOutcome::Applied(_)
    ));
    assert_eq!(preview().await, ["usage.md"]);
    assert_eq!(
        fs::read_to_string(base.join("private/scratch/notes.txt")).unwrap(),
        "private notes\n"
    );
    assert!(!git.join("scratch").exists());
}

#[tokio::test]
#[ignore = "requires reviewed local VR and a disposable workspace"]
async fn atlas_visibility_restoration_never_revives_old_copy_approval() {
    let dir = tempdir().unwrap();
    let git = dir.path().join("tree");
    let (state, project_id, _, pair_id) = seed_handoff(
        &dir.path().join("workspace"),
        &git,
        &dir.path().join("candidate"),
    )
    .await;
    let scope = HandoffScope {
        project_id: project_id.clone(),
        pair_id,
    };
    let request = |action| {
        state.atlas_handoff(AtlasHandoffRequest {
            scope: scope.clone(),
            action,
        })
    };
    let HandoffOutcome::Prepared(plan) = request(HandoffAction::Prepare).await.unwrap().outcome
    else {
        panic!("expected review");
    };
    let approval = plan.confirmation_id.unwrap();
    let set = |hidden| {
        let MetadataOutcome::VisibilityPrepared { review_id, .. } = state
            .atlas_metadata(MetadataRequest::PrepareVisibility {
                project_id: project_id.clone(),
                hidden,
            })
            .unwrap()
        else {
            panic!("expected visibility review");
        };
        assert_eq!(
            state.atlas_metadata(MetadataRequest::Confirm {
                project_id: project_id.clone(),
                review_id
            }),
            Ok(MetadataOutcome::VisibilityUpdated {
                project_id: project_id.clone(),
                hidden
            })
        );
    };
    set(true);
    assert_eq!(
        state
            .atlas_read(ReadRequest::Pairs {
                project_id: project_id.clone()
            })
            .await,
        Err(ReadFailure::NotFound)
    );
    set(false);
    assert_eq!(
        request(HandoffAction::Confirm {
            confirmation_id: approval
        })
        .await
        .unwrap()
        .outcome,
        HandoffOutcome::Rejected
    );
    assert!(!git.join("usage.md").exists());
    assert_eq!(
        fs::read_to_string(git.join("theme.txt")).unwrap(),
        "slate\n"
    );
    assert!(
        matches!(state.atlas_read(ReadRequest::Pairs { project_id }).await,
        Ok(Readout::Pairs(page)) if page.items.iter().any(|pair| pair.id == scope.pair_id))
    );
}

#[tokio::test]
#[ignore = "requires reviewed local VR and a disposable workspace"]
async fn atlas_handoff_scoped_approval_and_readback() {
    let tmp = tempdir().unwrap();
    let git = tmp.path().join("tree");
    let (state, project_id, _, pair_id) = seed_handoff(
        &tmp.path().join("workspace"),
        &git,
        &tmp.path().join("candidate"),
    )
    .await;
    let scope = HandoffScope {
        project_id,
        pair_id,
    };
    let request = |scope: &HandoffScope, action| {
        state.atlas_handoff(AtlasHandoffRequest {
            scope: scope.clone(),
            action,
        })
    };
    let prepare = || async {
        let HandoffOutcome::Prepared(plan) = request(&scope, HandoffAction::Prepare)
            .await
            .unwrap()
            .outcome
        else {
            panic!("expected plan")
        };
        plan.confirmation_id.unwrap()
    };
    let confirm = |confirmation_id| HandoffAction::Confirm { confirmation_id };
    let wrong = HandoffScope {
        project_id: "unregistered".into(),
        ..scope.clone()
    };
    let id = prepare().await;
    // A wrong scope cannot consume or invalidate the live approval.
    request(
        &wrong,
        HandoffAction::Discard {
            review_id: id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        request(&wrong, confirm(id.clone())).await.unwrap().outcome,
        HandoffOutcome::Rejected
    );
    request(
        &scope,
        HandoffAction::Discard {
            review_id: id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        request(&scope, confirm(id)).await.unwrap().outcome,
        HandoffOutcome::Rejected
    );
    assert!(!git.join("usage.md").exists());
    let id = prepare().await;
    let reply = request(&scope, confirm(id.clone())).await.unwrap();
    assert_eq!(reply.scope, scope);
    assert!(
        matches!(reply.outcome, HandoffOutcome::Pending(pending) if pending.phase == HandoffPhase::ReadBack && pending.copied == 2)
    );
    assert_eq!(
        request(&scope, confirm(id)).await.unwrap().outcome,
        HandoffOutcome::Rejected
    );
    let HandoffOutcome::Final(diff) = request(&scope, HandoffAction::ReadFinal)
        .await
        .unwrap()
        .outcome
    else {
        panic!("expected final diff")
    };
    let review_id = diff.review_id.unwrap();
    request(
        &wrong,
        HandoffAction::Discard {
            review_id: review_id.clone(),
        },
    )
    .await
    .unwrap();
    let final_action = HandoffAction::RecordFinal {
        review_id,
        untracked_reviewed: true,
    };
    assert!(
        matches!(request(&scope, final_action.clone()).await.unwrap().outcome, HandoffOutcome::Recorded(receipt) if receipt.copied == 2 && receipt.untracked == 1)
    );
    assert_eq!(
        request(&scope, final_action).await,
        Err(ReadFailure::ScopeChanged)
    );
}

#[tokio::test]
#[ignore = "requires reviewed VR and isolated VIBEREMOTE_HOME"]
async fn real_relay_handoff_copies_then_separately_reviews_and_blocks_conflicts() {
    let isolated = std::env::var_os("VIBEREMOTE_HOME").unwrap();
    assert!(Path::new(&isolated).read_dir().unwrap().next().is_none());
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("hub");
    let base = tmp.path().join("workspace");
    let private = base.join("private");
    let git = tmp.path().join("worktree");
    let atlas_vr_home = home.join("vr");
    let (state, project_id, workspace_root_id, pair_id) = seed_handoff(&base, &git, &home).await;
    let (project_id, pair_id) = (&project_id, pair_id.as_str());
    let git_run = |args: &[&str]| fixture_git(&git, args);
    let head = git_run(&["rev-parse", "HEAD"]);
    let index = fs::read(git.join(".git/index")).unwrap();

    // The candidate reuses the real project/Pair checks but must not save a
    // review, touch the worktree, or create a pending/approval session.
    let plans = atlas_vr_home.join("plans");
    let plan_count = fs::read_dir(&plans).unwrap().count();
    let state_file = atlas_vr_home.join("state.json");
    assert!(Path::new(&isolated).read_dir().unwrap().next().is_none());
    let registry_before = fs::read(&state_file).unwrap();
    let atlas_preview = |project_id: &str| {
        state.atlas_read(ReadRequest::HandoffPreview {
            project_id: project_id.into(),
            pair_id: pair_id.into(),
        })
    };
    let Readout::Projects(projects) = state
        .atlas_read(ReadRequest::Projects { page: 1 })
        .await
        .unwrap()
    else {
        panic!("expected projects")
    };
    assert_eq!(projects.items[0].id, *project_id);
    let Readout::Pairs(pairs) = state
        .atlas_read(ReadRequest::Pairs {
            project_id: project_id.into(),
        })
        .await
        .unwrap()
    else {
        panic!("expected Pairs")
    };
    assert_eq!(pairs.items[0].id, pair_id);
    let Readout::HandoffPreview(atlas) = atlas_preview(project_id).await.unwrap() else {
        panic!("expected preview")
    };
    assert_eq!(atlas.pair_id, pair_id);
    assert_eq!(atlas.preview.operations.len(), 2);
    assert!(!plans
        .join(format!("{}.json", atlas.preview.plan_id))
        .exists());
    assert_eq!(fs::read_dir(&plans).unwrap().count(), plan_count);
    assert_eq!(fs::read(&state_file).unwrap(), registry_before);
    assert_eq!(fs::read(git.join(".git/index")).unwrap(), index);
    assert!(!git.join("usage.md").exists());
    let unrelated = base.join("unrelated");
    fs::create_dir(&unrelated).unwrap();
    let unrelated = read(state.add_project(ProjectConfigurationInput {
        workspace_root_id,
        name: "Unrelated fixture".into(),
        path: unrelated.to_string_lossy().into_owned(),
    }));
    assert_eq!(
        atlas_preview(&unrelated.id).await,
        Err(ReadFailure::NotFound)
    );
    let pending = read(
        state
            .relay_handoff(HandoffRequest::State {
                project_id: project_id.into(),
                pair_id: pair_id.into(),
            })
            .await,
    );
    assert_eq!(
        serde_json::to_value(pending).unwrap(),
        json!({"kind":"state","data":null})
    );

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
