use super::migrations::{
    apply_test_migration, foreign_keys_enabled, migrate, migrate_through, migration_plan,
    LATEST_SCHEMA_VERSION,
};
use super::*;
use crate::error::ErrorCode;
use rusqlite::{params, Connection};
use serde_json::json;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

const NOW: &str = "2026-08-15T12:00:00Z";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn setting() -> AppSetting {
    AppSetting {
        key: "appearance.theme".to_owned(),
        value: json!("dark"),
        updated_at: NOW.to_owned(),
    }
}

fn tool() -> ToolInstallation {
    ToolInstallation {
        id: "tool-0001".to_owned(),
        tool_name: "git".to_owned(),
        executable_path: "test-fixtures/bin/git".to_owned(),
        version: Some("2.51.0".to_owned()),
        protocol_version: None,
        capabilities: vec!["version".to_owned(), "status".to_owned()],
        health_status: ToolHealthStatus::Healthy,
        last_checked_at: NOW.to_owned(),
    }
}

fn project(id: &str, root: &str, path: &str) -> Project {
    Project {
        id: id.to_owned(),
        workspace_root_id: root.to_owned(),
        name: path.rsplit('/').next().unwrap().to_owned(),
        path: path.to_owned(),
        path_key: path.to_owned(),
        kind: "plain".to_owned(),
        labels: Vec::new(),
        favorite: false,
        missing: false,
        hidden: false,
        manually_configured: false,
        scan_path_key: path.to_owned(),
        last_modified_at: Some(NOW.to_owned()),
        last_indexed_at: Some(NOW.to_owned()),
        size_bytes: None,
        git_status: None,
        vv_status: None,
        remote_status: None,
        created_at: NOW.to_owned(),
        updated_at: NOW.to_owned(),
    }
}

fn insert_root(repository: &SqliteRepository, id: &str) {
    repository
        .with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO workspace_roots(id, path, display_name, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
                    params![id, format!("/roots/{id}"), id, NOW],
                )
                .map(|_| ())
                .map_err(RepositoryError::database)
        })
        .unwrap();
}

fn git_identity(id: &str) -> GitIdentity {
    GitIdentity {
        id: id.to_owned(),
        name: format!("identity-{id}"),
        provider: "github".to_owned(),
        host: "github.com".to_owned(),
        username: Some("octocat".to_owned()),
        email: Some("auth@example.test".to_owned()),
        auth_method: GitAuthMethod::TokenReference,
        credential_reference: Some(format!("vibegui.identity.{id}")),
        ssh_host_alias: None,
        commit_author_name: Some("Example Author".to_owned()),
        commit_author_email: Some("author@example.test".to_owned()),
        signing_method: SigningMethod::Ssh,
        signing_key_reference: Some(format!("vibegui.signing.{id}")),
        created_at: NOW.to_owned(),
        updated_at: NOW.to_owned(),
    }
}

fn insert_pairing_project(
    repository: &SqliteRepository,
    id: &str,
    root: &str,
    path: &str,
    kind: &str,
) {
    let mut value = project(id, root, path);
    value.kind = kind.to_owned();
    repository.create_project(&value).unwrap();
}

fn task(id: &str) -> Task {
    Task {
        id: id.to_owned(),
        request_id: format!("request-{id}"),
        task_type: "tool_check".to_owned(),
        project_id: None,
        status: TaskStatus::Queued,
        risk_level: "low".to_owned(),
        progress: 0.0,
        command_preview: "git --version".to_owned(),
        created_at: NOW.to_owned(),
        started_at: None,
        finished_at: None,
        error_code: None,
    }
}

fn transition(
    task_id: &str,
    next_status: TaskStatus,
    progress: f64,
    started_at: Option<&str>,
    finished_at: Option<&str>,
    error_code: Option<&str>,
) -> TaskTransition {
    TaskTransition {
        task_id: task_id.to_owned(),
        next_status,
        progress,
        started_at: started_at.map(str::to_owned),
        finished_at: finished_at.map(str::to_owned),
        error_code: error_code.map(str::to_owned),
    }
}

fn audit(id: &str, task_id: &str, summary: &str) -> AuditEntry {
    AuditEntry {
        id: id.to_owned(),
        task_id: Some(task_id.to_owned()),
        event_type: "status_changed".to_owned(),
        summary: summary.to_owned(),
        details: json!({"message": summary}),
        created_at: NOW.to_owned(),
    }
}

#[test]
fn audit_ipc_models_serialize_with_camel_case_fields() {
    let entry = serde_json::to_value(audit("audit-1", "task-1", "recorded")).unwrap();
    assert_eq!(entry["taskId"], "task-1");
    assert_eq!(entry["eventType"], "status_changed");
    assert_eq!(entry["createdAt"], NOW);
    assert!(entry.get("event_type").is_none());

    let query: AuditQuery = serde_json::from_value(json!({
        "taskId": "task-1",
        "limit": 200
    }))
    .unwrap();
    assert_eq!(query.task_id.as_deref(), Some("task-1"));
    assert_eq!(query.limit, 200);
}

#[test]
fn empty_memory_database_upgrades_and_restart_is_idempotent() {
    let mut connection = Connection::open_in_memory().unwrap();
    migrate(&mut connection).unwrap();
    migrate(&mut connection).unwrap();

    let table_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master
             WHERE type = 'table' AND name IN (
                'app_settings', 'workspace_roots', 'projects', 'project_pairs',
                'sync_profiles', 'tool_installations', 'tasks', 'audit_entries'
             )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(table_count, 8);
    assert!(foreign_keys_enabled(&connection).unwrap());

    let (name, exclude_rules, sensitive_rules): (String, String, String) = connection
        .query_row(
            "SELECT name, exclude_rules_json, sensitive_rules_json FROM sync_profiles",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(name, "Safe default");
    assert!(exclude_rules.contains("node_modules/**"));
    assert!(sensitive_rules.contains(".env"));
}

#[test]
fn safe_default_profile_seed_preserves_existing_profiles() {
    let mut connection = Connection::open_in_memory().unwrap();
    migrate_through(&mut connection, 8).unwrap();
    connection
        .execute(
            "INSERT INTO sync_profiles (
                id, name, include_rules_json, exclude_rules_json, sensitive_rules_json,
                delete_policy, symlink_policy, line_ending_policy, permission_policy,
                pre_hooks_json, post_hooks_json, created_at, updated_at, version
             ) VALUES (
                'custom', 'My profile', '[]', '[]', '[]', 'never', 'skip',
                'preserve', 'preserve', '[]', '[]', ?1, ?1, 1
             )",
            [NOW],
        )
        .unwrap();

    migrate(&mut connection).unwrap();

    let names: Vec<String> = connection
        .prepare("SELECT name FROM sync_profiles ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(names, vec!["My profile"]);
}

#[test]
fn migration_dry_run_reports_pending_versions_and_rejects_newer_schema() {
    let mut connection = Connection::open_in_memory().unwrap();
    let empty = migration_plan(&connection).unwrap();
    assert_eq!(empty.current_version, 0);
    assert_eq!(empty.target_version, LATEST_SCHEMA_VERSION);
    assert_eq!(
        empty.pending_versions,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
    );
    assert!(!empty.requires_backup());

    migrate(&mut connection).unwrap();
    let current = migration_plan(&connection).unwrap();
    assert!(current.pending_versions.is_empty());

    connection
        .execute(
            "INSERT INTO schema_migrations(version) VALUES (?1)",
            [LATEST_SCHEMA_VERSION + 1],
        )
        .unwrap();
    assert_eq!(
        migration_plan(&connection).unwrap_err().code(),
        ErrorCode::Conflict
    );
}

#[test]
fn migration_works_for_database_in_temporary_directory() {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "vibegui-repository-test-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let database_path = directory.join("index.sqlite3");

    let repository = SqliteRepository::open(&database_path).unwrap();
    repository.upsert_setting(&setting()).unwrap();
    drop(repository);

    let reopened = SqliteRepository::open(&database_path).unwrap();
    assert_eq!(
        reopened.get_setting("appearance.theme").unwrap(),
        Some(setting())
    );
    drop(reopened);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn online_backup_is_consistent_and_integrity_checked() {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "vibegui-repository-backup-test-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let database_path = directory.join("index.sqlite3");
    let backup_path = directory.join("backups/index.sqlite3.bak");

    let repository = SqliteRepository::open(&database_path).unwrap();
    repository.upsert_setting(&setting()).unwrap();
    assert_eq!(repository.backup_to(&backup_path).unwrap(), backup_path);
    repository.verify_integrity().unwrap();
    drop(repository);

    let backup = SqliteRepository::open(&backup_path).unwrap();
    assert_eq!(
        backup.get_setting("appearance.theme").unwrap(),
        Some(setting())
    );
    drop(backup);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn existing_database_is_backed_up_before_schema_upgrade() {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "vibegui-pre-upgrade-backup-test-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let database_path = directory.join("index.sqlite3");
    let backup_directory = directory.join("migration-backups");

    let mut connection = Connection::open(&database_path).unwrap();
    migrate_through(&mut connection, 5).unwrap();
    drop(connection);

    let (repository, backup) =
        SqliteRepository::open_with_migration_backup(&database_path, &backup_directory).unwrap();
    assert!(repository
        .migration_plan()
        .unwrap()
        .pending_versions
        .is_empty());
    let backup = backup.expect("upgrade must create a backup");
    let backup_connection = Connection::open(backup).unwrap();
    assert_eq!(
        migration_plan(&backup_connection).unwrap().current_version,
        5
    );
    drop(backup_connection);
    drop(repository);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn corrupt_database_is_rejected_before_migration() {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "vibegui-repository-corrupt-test-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let database_path = directory.join("index.sqlite3");
    fs::write(&database_path, b"not a sqlite database").unwrap();

    let error = SqliteRepository::open(&database_path).err().unwrap();
    assert_eq!(error.code(), ErrorCode::DatabaseError);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn failed_migration_rolls_back_its_schema_changes() {
    let mut connection = Connection::open_in_memory().unwrap();
    migrate(&mut connection).unwrap();

    let result = apply_test_migration(
        &mut connection,
        999,
        "CREATE TABLE must_rollback(id TEXT); INSERT INTO missing_table VALUES ('x');",
    );
    assert!(result.is_err());

    let table_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'must_rollback'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let version_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM schema_migrations WHERE version = 999",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(table_count, 0);
    assert_eq!(version_count, 0);
}

#[test]
fn database_causes_do_not_cross_the_public_error_boundary() {
    let error = RepositoryError::database("Authorization: Bearer diagnostic-secret");

    assert_eq!(error.code(), ErrorCode::DatabaseError);
    assert!(!error.to_string().contains("diagnostic-secret"));
    assert!(!format!("{error:?}").contains("diagnostic-secret"));
    assert!(!error.to_api_error().message.contains("diagnostic-secret"));
    assert!(error.diagnostic().unwrap().contains("diagnostic-secret"));
}

#[test]
fn settings_repository_supports_crud_and_rejects_secrets() {
    let repository = SqliteRepository::in_memory().unwrap();
    let mut value = setting();
    repository.upsert_setting(&value).unwrap();
    assert_eq!(
        repository.get_setting(&value.key).unwrap(),
        Some(value.clone())
    );

    value.value = json!({"density": "compact"});
    repository.upsert_setting(&value).unwrap();
    assert_eq!(repository.list_settings().unwrap(), vec![value.clone()]);
    assert!(repository.delete_setting(&value.key).unwrap());
    assert!(!repository.delete_setting(&value.key).unwrap());

    let secret = AppSetting {
        key: "forbidden".to_owned(),
        value: json!("Authorization: Bearer secret"),
        updated_at: NOW.to_owned(),
    };
    let error = repository.upsert_setting(&secret).unwrap_err();
    assert_eq!(error.code(), ErrorCode::InvalidArgument);

    let invalid_time = AppSetting {
        key: "invalid-time".to_owned(),
        value: json!(true),
        updated_at: "2026-08-15 12:00:00".to_owned(),
    };
    assert_eq!(
        repository.upsert_setting(&invalid_time).unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn tool_repository_supports_crud_and_unique_installations() {
    let repository = SqliteRepository::in_memory().unwrap();
    let mut value = tool();
    repository.upsert_tool(&value).unwrap();
    assert_eq!(repository.get_tool(&value.id).unwrap(), Some(value.clone()));

    value.version = Some("2.52.0".to_owned());
    repository.upsert_tool(&value).unwrap();
    assert_eq!(repository.list_tools().unwrap(), vec![value.clone()]);

    let duplicate_location = ToolInstallation {
        id: "tool-0002".to_owned(),
        ..value.clone()
    };
    let error = repository.upsert_tool(&duplicate_location).unwrap_err();
    assert_eq!(error.code(), ErrorCode::DatabaseError);
    assert_eq!(error.to_api_error().code, ErrorCode::DatabaseError);
    assert!(!error.to_string().contains("UNIQUE"));

    assert!(repository.delete_tool(&value.id).unwrap());
    assert!(repository.list_tools().unwrap().is_empty());
}

#[test]
fn project_index_survives_repository_restart() {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "vibegui-project-index-test-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let database_path = directory.join("index.sqlite3");
    let repository = SqliteRepository::open(&database_path).unwrap();
    insert_root(&repository, "root-persisted");
    repository
        .create_project(&project(
            "persisted-project",
            "root-persisted",
            "/roots/root-persisted/persistent",
        ))
        .unwrap();
    drop(repository);

    let reopened = SqliteRepository::open(&database_path).unwrap();
    assert_eq!(
        reopened
            .get_project("persisted-project")
            .unwrap()
            .unwrap()
            .name,
        "persistent"
    );
    drop(reopened);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn changing_workspace_path_rebases_indexed_projects() {
    let repository = SqliteRepository::in_memory().unwrap();
    insert_root(&repository, "root-rebase");
    repository
        .create_project(&project(
            "inside",
            "root-rebase",
            "/roots/root-rebase/project",
        ))
        .unwrap();

    let mut root = repository
        .get_workspace_root("root-rebase")
        .unwrap()
        .unwrap();
    root.path = "/roots/root-rebased".to_owned();
    root.path_key = root.path.clone();
    root.last_scanned_at = Some(123);
    root.updated_at = "2026-08-15T12:01:00Z".to_owned();
    repository.update_workspace_root(&root).unwrap();

    let rebased = repository.get_project("inside").unwrap().unwrap();
    let expected = std::path::Path::new("/roots/root-rebased").join("project");
    assert_eq!(std::path::Path::new(&rebased.path), expected);
    assert_eq!(std::path::Path::new(&rebased.path_key), expected);
    assert!(rebased.missing);
    assert_eq!(
        repository
            .get_workspace_root("root-rebase")
            .unwrap()
            .unwrap()
            .last_scanned_at,
        Some(123)
    );
}

#[test]
fn project_repository_supports_crud_filters_and_pagination() {
    let repository = SqliteRepository::in_memory().unwrap();
    insert_root(&repository, "root-a");
    insert_root(&repository, "root-b");
    for index in 0..120 {
        let root = if index % 2 == 0 { "root-a" } else { "root-b" };
        let mut value = project(
            &format!("project-{index:03}"),
            root,
            &format!("/roots/{root}/project-{index:03}"),
        );
        value.kind = if index % 3 == 0 { "git" } else { "plain" }.to_owned();
        value.labels = if index % 5 == 0 {
            vec!["important".to_owned()]
        } else {
            Vec::new()
        };
        value.favorite = index % 7 == 0;
        repository.create_project(&value).unwrap();
    }

    let page = repository
        .list_projects(&ProjectQuery {
            workspace_root_id: Some("root-a".to_owned()),
            kind: Some("git".to_owned()),
            label: Some("important".to_owned()),
            offset: 1,
            limit: 3,
            ..ProjectQuery::default()
        })
        .unwrap();
    assert_eq!(page.total, 4);
    assert_eq!(page.items.len(), 3);
    assert!(page
        .items
        .iter()
        .all(|item| item.workspace_root_id == "root-a"));

    let updated = repository
        .update_project_metadata(
            "project-000",
            &ProjectMetadataUpdate {
                name: Some("renamed 🚀".to_owned()),
                labels: Some(vec!["release".to_owned()]),
                favorite: Some(true),
            },
            "2026-08-15T13:00:00Z",
        )
        .unwrap()
        .unwrap();
    assert_eq!(updated.name, "renamed 🚀");
    assert_eq!(updated.labels, vec!["release"]);
    assert!(repository.delete_project("project-119").unwrap());
}

#[test]
fn project_index_is_incremental_marks_missing_and_rolls_back_cancelled_scans() {
    let repository = SqliteRepository::in_memory().unwrap();
    insert_root(&repository, "root-index");
    let entry = |id: &str, name: &str, key: &str, kind: &str| ProjectIndexEntry {
        id: id.to_owned(),
        workspace_root_id: "root-index".to_owned(),
        name: name.to_owned(),
        path: format!("/root/{name}"),
        path_key: key.to_owned(),
        kind: kind.to_owned(),
        last_modified_at: Some(NOW.to_owned()),
    };
    let first = vec![
        entry("one", "same", "/root/one", "plain"),
        entry("two", "same-name", "/root/two", "git"),
    ];
    let stats = repository
        .apply_project_index("root-index", &first, NOW, &|| false)
        .unwrap();
    assert_eq!((stats.new, stats.updated, stats.unchanged), (2, 0, 0));

    let repeated = repository
        .apply_project_index("root-index", &first, "2026-08-15T12:01:00Z", &|| false)
        .unwrap();
    assert_eq!(repeated.unchanged, 2);

    let changed = vec![entry("ignored-new-id", "renamed", "/root/one", "vv")];
    let stats = repository
        .apply_project_index("root-index", &changed, "2026-08-15T12:02:00Z", &|| false)
        .unwrap();
    assert_eq!((stats.updated, stats.missing), (1, 1));
    assert_eq!(repository.get_project("one").unwrap().unwrap().kind, "vv");
    assert!(repository.get_project("two").unwrap().unwrap().missing);

    let visible = repository
        .list_projects(&ProjectQuery {
            sort: ProjectSort::LastModified,
            descending: true,
            limit: 1,
            ..ProjectQuery::default()
        })
        .unwrap();
    assert_eq!(visible.items[0].id, "one");
    assert!(!visible.items[0].missing);

    let missing_only = repository
        .list_projects(&ProjectQuery {
            missing: Some(true),
            ..ProjectQuery::default()
        })
        .unwrap();
    assert_eq!(missing_only.items.len(), 1);
    assert_eq!(missing_only.items[0].id, "two");

    let before = repository.list_projects(&ProjectQuery::default()).unwrap();
    let cancelled = repository.apply_project_index(
        "root-index",
        &[entry("three", "three", "/root/three", "plain")],
        "2026-08-15T12:03:00Z",
        &|| true,
    );
    assert_eq!(cancelled.unwrap_err().code(), ErrorCode::ProcessCancelled);
    assert_eq!(
        repository.list_projects(&ProjectQuery::default()).unwrap(),
        before
    );
}

#[test]
fn git_identity_repository_keeps_secrets_out_and_blocks_bound_delete() {
    let repository = SqliteRepository::in_memory().unwrap();
    repository
        .with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO workspace_roots(id, path, display_name, created_at, updated_at)
                     VALUES ('root-id', '/tmp/root', 'Root', ?1, ?1)",
                    params![NOW],
                )
                .map_err(RepositoryError::database)?;
            connection
                .execute(
                    "INSERT INTO projects(id, workspace_root_id, name, path, path_key, kind,
                        created_at, updated_at) VALUES
                     ('project-id', 'root-id', 'Project', '/tmp/root/project', '/tmp/root/project',
                        'git', ?1, ?1)",
                    params![NOW],
                )
                .map_err(RepositoryError::database)?;
            Ok(())
        })
        .unwrap();

    let identity = git_identity("one");
    repository.create_git_identity(&identity).unwrap();
    assert_eq!(
        repository.get_git_identity(&identity.id).unwrap(),
        Some(identity.clone())
    );

    let binding = RemoteBinding {
        id: "remote-one".to_owned(),
        project_id: "project-id".to_owned(),
        name: "origin".to_owned(),
        provider: "github".to_owned(),
        url: "https://github.com/example/repo.git".to_owned(),
        branch: Some("main".to_owned()),
        git_identity_id: Some(identity.id.clone()),
        is_default: true,
        last_fetch_at: None,
        last_push_at: None,
        created_at: NOW.to_owned(),
        updated_at: NOW.to_owned(),
    };
    repository.upsert_remote_binding(&binding).unwrap();
    assert_eq!(
        repository.list_remote_bindings(Some("project-id")).unwrap(),
        vec![binding.clone()]
    );
    assert_eq!(
        repository
            .delete_git_identity(&identity.id)
            .unwrap_err()
            .code(),
        ErrorCode::Conflict
    );
    repository.delete_remote_binding(&binding.id).unwrap();
    assert!(repository.delete_git_identity(&identity.id).unwrap());

    let mut secret = git_identity("secret");
    secret.credential_reference = Some("ghp_fake_secret_must_not_persist".to_owned());
    assert_eq!(
        repository.create_git_identity(&secret).unwrap_err().code(),
        ErrorCode::InvalidArgument
    );

    let mut unsafe_binding = binding;
    unsafe_binding.id = "remote-unsafe".to_owned();
    unsafe_binding.git_identity_id = None;
    unsafe_binding.url = "https://user:password@github.com/example/repo.git".to_owned();
    assert_eq!(
        repository
            .upsert_remote_binding(&unsafe_binding)
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn hub_profile_impact_counts_hidden_references_without_project_or_pair_details() {
    use crate::atlas_protocol::{HubProfileReferenceCounts, HUB_PROFILE_PAGE_SIZE};
    let repo = SqliteRepository::in_memory().unwrap();
    repo.with_connection(|db| {
        db.execute(
            "INSERT INTO workspace_roots(id,path,path_key,display_name,root_type,created_at,updated_at)
             VALUES ('private','/private','/private','Private','private',?1,?1), ('git','/git','/git','Git','git',?1,?1)", [NOW],
        ).map_err(RepositoryError::database)?;
        Ok(())
    }).unwrap();
    let shared = SyncProfile::mvp("shared%profile", "Shared % profile", NOW);
    repo.create_sync_profile(&shared).unwrap();
    for index in 0..=HUB_PROFILE_PAGE_SIZE {
        repo.create_sync_profile(&SyncProfile::mvp(
            format!("test-{index:02}"),
            format!("Test profile {index:02}"),
            NOW,
        ))
        .unwrap();
    }
    let first = repo.atlas_hub_profiles(1, "test profile").unwrap();
    let second = repo.atlas_hub_profiles(2, "test profile").unwrap();
    assert_eq!(first.total, u64::from(HUB_PROFILE_PAGE_SIZE) + 1);
    assert_eq!(first.items.len(), HUB_PROFILE_PAGE_SIZE as usize);
    assert_eq!(
        second.items[0].id,
        format!("test-{:02}", HUB_PROFILE_PAGE_SIZE)
    );
    assert_eq!(
        repo.atlas_hub_profiles(1, "%").unwrap().items[0].id,
        shared.id
    );

    insert_pairing_project(&repo, "target", "git", "/git/tree", "git");
    for (index, id) in [
        "visible-empty",
        "visible-none",
        "hidden-empty",
        "hidden-none",
    ]
    .into_iter()
    .enumerate()
    {
        insert_pairing_project(&repo, id, "private", &format!("/private/{id}"), "plain");
        repo.create_project_pair(&ProjectPair::mvp(
            id,
            format!("Pair {id}"),
            id,
            "target",
            &shared.id,
            NOW,
        ))
        .unwrap();
        if index % 2 == 0 {
            repo.save_sync_manifest(&StoredSyncManifest {
                pair_id: id.into(),
                version: 1,
                source_version_hash: "source".into(),
                target_version_hash: "target".into(),
                profile_version_hash: "profile".into(),
                identity_version_hash: "identity".into(),
                last_synced_at: NOW.into(),
                created_at: NOW.into(),
                entries: Default::default(),
            })
            .unwrap();
        }
        if index >= 2 {
            repo.set_project_hidden(id, true, NOW).unwrap();
        }
    }
    let impact = repo
        .atlas_hub_profile_impact(&shared.id, 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        impact.references,
        HubProfileReferenceCounts {
            visible_with_manifest: 1,
            visible_without_manifest: 1,
            restricted_with_manifest: 1,
            restricted_without_manifest: 1,
        }
    );
    assert_eq!(
        impact
            .items
            .iter()
            .map(|row| (row.hub_pair_id.as_str(), row.manifest_entries))
            .collect::<Vec<_>>(),
        [("visible-empty", Some(0)), ("visible-none", None)]
    );
    let wire = serde_json::to_string(&impact).unwrap();
    assert!(!wire.contains("hidden-empty") && !wire.contains("hidden-none"));
    assert!(repo
        .atlas_hub_profile_impact("vr-profile", 1)
        .unwrap()
        .is_none());
    let unused = repo
        .atlas_hub_profile_impact("test-00", 1)
        .unwrap()
        .unwrap();
    assert_eq!(unused.references, HubProfileReferenceCounts::default());
    assert!(unused.items.is_empty());
}

#[test]
fn pairing_crud_persists_multiple_git_roots_and_versions_profiles() {
    let repository = SqliteRepository::in_memory().unwrap();
    for (id, path, name) in [
        ("private-root", "/roots/private", "Private"),
        ("git-llm", "/roots/_GitOps_llm_", "Git LLM"),
        ("git-next", "/roots/_GitOps_next_", "Git Next"),
    ] {
        repository.with_connection(|connection| {
            connection.execute(
                "INSERT INTO workspace_roots(id, path, display_name, root_type, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                params![id, path, name, if id.starts_with("git-") { "git" } else { "private" }, NOW],
            ).map(|_| ()).map_err(RepositoryError::database)
        }).unwrap();
    }
    insert_pairing_project(
        &repository,
        "private",
        "private-root",
        "/roots/private/app",
        "plain",
    );
    insert_pairing_project(
        &repository,
        "git-one",
        "git-llm",
        "/roots/_GitOps_llm_/app",
        "git",
    );
    insert_pairing_project(
        &repository,
        "git-two",
        "git-next",
        "/roots/_GitOps_next_/app",
        "git_and_vv",
    );

    let profile = SyncProfile::mvp("profile", "Custom safe profile", NOW);
    repository.create_sync_profile(&profile).unwrap();
    assert_eq!(
        repository.get_sync_profile("profile").unwrap(),
        Some(profile.clone())
    );

    let pair_one = ProjectPair::mvp("pair-one", "LLM", "private", "git-one", "profile", NOW);
    let mut pair_two = ProjectPair::mvp("pair-two", "Next", "private", "git-two", "profile", NOW);
    pair_two.source_subpath = Some("packages/next".to_owned());
    repository.create_project_pair(&pair_one).unwrap();
    repository.create_project_pair(&pair_two).unwrap();
    let stored_pairs = repository.list_project_pairs().unwrap();
    assert_eq!(stored_pairs.len(), 2);
    assert_eq!(
        stored_pairs
            .iter()
            .find(|pair| pair.id == "pair-two")
            .and_then(|pair| pair.source_subpath.as_deref()),
        Some("packages/next")
    );
    assert_eq!(
        repository
            .preview_remove_project_pair("pair-one")
            .unwrap()
            .unwrap()
            .pair_name,
        "LLM"
    );

    let scoped = repository.atlas_hub_pairs("private").unwrap().unwrap();
    assert!(!scoped.truncated);
    assert_eq!(
        scoped
            .items
            .iter()
            .map(|pair| pair.id.as_str())
            .collect::<Vec<_>>(),
        ["pair-one", "pair-two"]
    );
    assert!(repository
        .atlas_hub_unlink_impact("git-two", "pair-one")
        .unwrap()
        .is_none());
    let impact = repository
        .atlas_hub_unlink_impact("git-one", "pair-one")
        .unwrap()
        .unwrap();
    assert_eq!(impact.other_profile_references, 1);
    assert!(!impact.manifest_present && impact.manifest_entries == 0);
    repository.set_project_hidden("git-one", true, NOW).unwrap();
    assert!(repository.atlas_hub_pairs("git-one").unwrap().is_none());
    assert!(repository
        .atlas_hub_unlink_impact("private", "pair-one")
        .unwrap()
        .unwrap()
        .pair
        .git_project
        .is_none());
    repository
        .set_project_hidden("git-one", false, NOW)
        .unwrap();
    assert_eq!(repository.list_project_pairs().unwrap(), stored_pairs);

    let mut changed = profile;
    changed.exclude_rules.push("target/**".to_owned());
    changed.required_rules.push("README.md".to_owned());
    changed.preserved_rules.push("generated/**".to_owned());
    changed.forbidden_rules.push("private/**".to_owned());
    changed.updated_at = "2026-08-15T13:00:00Z".to_owned();
    let changed = repository.update_sync_profile(&changed).unwrap();
    assert_eq!(changed.version, 2);
    let stored_profile = repository.get_sync_profile("profile").unwrap().unwrap();
    assert_eq!(stored_profile.required_rules, vec!["README.md"]);
    assert_eq!(stored_profile.preserved_rules, vec!["generated/**"]);
    assert_eq!(stored_profile.forbidden_rules, vec!["private/**"]);
    assert_eq!(repository.update_sync_profile(&changed).unwrap().version, 3);

    let stale = SyncProfile {
        version: 1,
        ..changed
    };
    assert_eq!(
        repository.update_sync_profile(&stale).unwrap_err().code(),
        ErrorCode::Conflict
    );
    assert_eq!(
        repository
            .remove_sync_profile("profile")
            .unwrap_err()
            .code(),
        ErrorCode::Conflict
    );
    assert!(repository.remove_project_pair("pair-one").unwrap());
    assert!(repository.remove_project_pair("pair-two").unwrap());
    assert!(repository.remove_sync_profile("profile").unwrap());
}

#[test]
fn pairing_survives_repository_restart() {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "vibegui-pairing-test-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let database_path = directory.join("index.sqlite3");
    let repository = SqliteRepository::open(&database_path).unwrap();
    repository
        .with_connection(|connection| {
            connection.execute(
            "INSERT INTO workspace_roots(id, path, display_name, root_type, created_at, updated_at)
             VALUES ('private-root', '/private', 'Private', 'private', ?1, ?1),
                    ('git-root', '/git', 'Git', 'git', ?1, ?1)", params![NOW],
        ).map(|_| ()).map_err(RepositoryError::database)
        })
        .unwrap();
    insert_pairing_project(
        &repository,
        "private",
        "private-root",
        "/private/app",
        "plain",
    );
    insert_pairing_project(&repository, "git", "git-root", "/git/app", "git");
    repository
        .create_sync_profile(&SyncProfile::mvp("profile", "Default", NOW))
        .unwrap();
    repository
        .create_project_pair(&ProjectPair::mvp(
            "pair",
            "Persisted",
            "private",
            "git",
            "profile",
            NOW,
        ))
        .unwrap();
    drop(repository);

    let reopened = SqliteRepository::open(&database_path).unwrap();
    assert_eq!(reopened.list_project_pairs().unwrap().len(), 1);
    assert_eq!(reopened.list_sync_profiles().unwrap().len(), 2);
    let initial = StoredSyncManifest {
        pair_id: "pair".into(),
        version: 1,
        source_version_hash: "source".into(),
        target_version_hash: "target".into(),
        profile_version_hash: "profile".into(),
        identity_version_hash: "identity".into(),
        last_synced_at: NOW.into(),
        created_at: NOW.into(),
        entries: Default::default(),
    };
    assert!(reopened
        .compare_and_save_sync_manifest(None, &initial)
        .unwrap());
    // Separate connection simulates another process changing the same version.
    let competitor = SqliteRepository::open(&database_path).unwrap();
    let mut external = initial.clone();
    external.source_version_hash = "external".into();
    competitor.save_sync_manifest(&external).unwrap();
    let mut candidate = initial.clone();
    candidate.version = 2;
    assert!(!reopened
        .compare_and_save_sync_manifest(Some(&initial), &candidate)
        .unwrap());
    assert_eq!(
        competitor.get_sync_manifest("pair").unwrap(),
        Some(external.clone())
    );
    assert!(reopened
        .compare_and_save_sync_manifest(Some(&external), &candidate)
        .unwrap());
    // Entry validation fails after header update; transaction must roll it back.
    let mut invalid = candidate.clone();
    invalid.version = 3;
    invalid.entries.insert(
        "../bad".into(),
        StoredManifestEntry {
            relative_path: "../bad".into(),
            size: None,
            mtime_ms: None,
            content_hash: None,
            source_hash: None,
            target_hash: None,
            last_synced_at: NOW.into(),
        },
    );
    assert!(reopened
        .compare_and_save_sync_manifest(Some(&candidate), &invalid)
        .is_err());
    assert_eq!(
        competitor.get_sync_manifest("pair").unwrap(),
        Some(candidate)
    );
    drop(competitor);
    drop(reopened);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn pairing_rejects_wrong_kind_nested_paths_duplicate_pairs_and_shell_hooks() {
    let repository = SqliteRepository::in_memory().unwrap();
    insert_root(&repository, "private-root");
    repository
        .with_connection(|connection| {
            connection.execute(
            "INSERT INTO workspace_roots(id, path, display_name, root_type, created_at, updated_at)
             VALUES ('git-root', '/roots/_GitOps_test_', 'Git Root', 'git', ?1, ?1)", params![NOW],
        ).map(|_| ()).map_err(RepositoryError::database)
        })
        .unwrap();
    insert_pairing_project(
        &repository,
        "private",
        "private-root",
        "/roots/private-root/app",
        "plain",
    );
    insert_pairing_project(
        &repository,
        "nested",
        "git-root",
        "/roots/private-root/app/output",
        "git",
    );
    insert_pairing_project(
        &repository,
        "plain-git",
        "git-root",
        "/roots/_GitOps_test_/plain",
        "plain",
    );
    insert_pairing_project(
        &repository,
        "valid-git",
        "git-root",
        "/roots/_GitOps_test_/valid",
        "git",
    );
    repository
        .create_sync_profile(&SyncProfile::mvp("profile", "Default", NOW))
        .unwrap();

    let nested = ProjectPair::mvp("nested-pair", "Nested", "private", "nested", "profile", NOW);
    assert_eq!(
        repository.create_project_pair(&nested).unwrap_err().code(),
        ErrorCode::Conflict
    );
    let wrong_kind = ProjectPair::mvp(
        "wrong-kind",
        "Wrong",
        "private",
        "plain-git",
        "profile",
        NOW,
    );
    assert_eq!(
        repository
            .create_project_pair(&wrong_kind)
            .unwrap_err()
            .code(),
        ErrorCode::Conflict
    );

    let mut unsafe_subpath = ProjectPair::mvp(
        "unsafe-subpath",
        "Unsafe subpath",
        "private",
        "valid-git",
        "profile",
        NOW,
    );
    unsafe_subpath.source_subpath = Some("../outside".to_owned());
    assert_eq!(
        repository
            .create_project_pair(&unsafe_subpath)
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    unsafe_subpath.source_subpath = Some("packages\\windows-only".to_owned());
    assert_eq!(
        repository
            .create_project_pair(&unsafe_subpath)
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );

    let valid = ProjectPair::mvp("valid", "Valid", "private", "valid-git", "profile", NOW);
    repository.create_project_pair(&valid).unwrap();
    let duplicate = ProjectPair {
        id: "duplicate".to_owned(),
        name: "Duplicate".to_owned(),
        ..valid
    };
    assert_eq!(
        repository
            .create_project_pair(&duplicate)
            .unwrap_err()
            .code(),
        ErrorCode::DatabaseError
    );

    let mut unsafe_profile = SyncProfile::mvp("unsafe", "Unsafe", NOW);
    unsafe_profile.pre_hooks = vec!["git status && rm -rf /".to_owned()];
    assert_eq!(
        repository
            .create_sync_profile(&unsafe_profile)
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn default_pairing_profile_never_deletes_and_keeps_sensitive_checks() {
    let profile = SyncProfile::mvp("safe", "Safe", NOW);
    assert_eq!(profile.delete_policy, "never");
    assert!(profile.sensitive_rules.iter().any(|rule| rule == ".env"));
    assert!(profile.sensitive_rules.iter().any(|rule| rule == "*.key"));
}

#[test]
fn task_repository_redacts_preview_and_supports_crud() {
    let repository = SqliteRepository::in_memory().unwrap();
    let mut value = task("task-redaction");
    value.command_preview = "clone https://user:token@example.com/repo.git\nAuthorization: Bearer secret\n-----BEGIN PRIVATE KEY-----\nkey body\n-----END PRIVATE KEY-----".to_owned();
    repository.create_task(&value).unwrap();

    let stored = repository.get_task(&value.id).unwrap().unwrap();
    assert!(!stored.command_preview.contains("user:token"));
    assert!(!stored.command_preview.contains("Bearer secret"));
    assert!(!stored.command_preview.contains("key body"));
    assert!(stored.command_preview.contains("[REDACTED]"));
    assert_eq!(repository.list_tasks().unwrap().len(), 1);
    assert!(repository.delete_task(&value.id).unwrap());
}

#[test]
fn queued_task_can_wait_for_confirmation_before_execution() {
    let repository = SqliteRepository::in_memory().unwrap();
    let value = task("task-confirmation");
    repository.create_task(&value).unwrap();
    repository
        .transition_with_audit(
            &transition(
                &value.id,
                TaskStatus::WaitingConfirmation,
                0.0,
                None,
                None,
                None,
            ),
            &audit("audit-confirmation", &value.id, "waiting_confirmation"),
        )
        .unwrap();
    assert_eq!(
        repository.get_task(&value.id).unwrap().unwrap().status,
        TaskStatus::WaitingConfirmation
    );
}

#[test]
fn task_status_transitions_cover_all_terminal_states() {
    for (suffix, terminal, error_code) in [
        ("success", TaskStatus::Succeeded, None),
        ("failure", TaskStatus::Failed, Some("INTERNAL_ERROR")),
        ("cancel", TaskStatus::Cancelled, Some("PROCESS_CANCELLED")),
    ] {
        let repository = SqliteRepository::in_memory().unwrap();
        let task_id = format!("task-{suffix}");
        repository.create_task(&task(&task_id)).unwrap();
        repository
            .transition_with_audit(
                &transition(&task_id, TaskStatus::Running, 0.2, Some(NOW), None, None),
                &audit(&format!("audit-{suffix}-running"), &task_id, "running"),
            )
            .unwrap();
        repository
            .transition_with_audit(
                &transition(
                    &task_id,
                    terminal,
                    1.0,
                    None,
                    Some("2026-08-15T12:01:00Z"),
                    error_code,
                ),
                &audit(&format!("audit-{suffix}-done"), &task_id, "done"),
            )
            .unwrap();
        assert_eq!(
            repository.get_task(&task_id).unwrap().unwrap().status,
            terminal
        );
    }
}

#[test]
fn illegal_domain_and_database_task_statuses_are_rejected() {
    let repository = SqliteRepository::in_memory().unwrap();
    let value = task("task-invalid-status");
    repository.create_task(&value).unwrap();

    let transition_error = repository
        .transition_with_audit(
            &transition(&value.id, TaskStatus::Succeeded, 1.0, None, Some(NOW), None),
            &audit("audit-invalid", &value.id, "invalid"),
        )
        .unwrap_err();
    assert_eq!(transition_error.code(), ErrorCode::InvalidArgument);

    let database_error = repository
        .with_connection(|connection| {
            connection
                .execute(
                    "UPDATE tasks SET status = ?2 WHERE id = ?1",
                    params![value.id, "not_a_status"],
                )
                .map(|_| ())
                .map_err(RepositoryError::database)
        })
        .unwrap_err();
    assert_eq!(database_error.code(), ErrorCode::DatabaseError);
}

#[test]
fn task_transition_and_audit_are_atomic_and_audit_is_redacted() {
    let repository = SqliteRepository::in_memory().unwrap();
    let first = task("task-first");
    let second = task("task-second");
    repository.create_task(&first).unwrap();
    repository.create_task(&second).unwrap();

    repository
        .transition_with_audit(
            &transition(&first.id, TaskStatus::Running, 0.1, Some(NOW), None, None),
            &audit("shared-audit-id", &first.id, "Authorization: Bearer secret"),
        )
        .unwrap();

    let duplicate_audit = audit(
        "shared-audit-id",
        &second.id,
        "https://user:token@example.com/repo.git -----BEGIN PRIVATE KEY----- secret",
    );
    let error = repository
        .transition_with_audit(
            &transition(&second.id, TaskStatus::Running, 0.1, Some(NOW), None, None),
            &duplicate_audit,
        )
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::DatabaseError);
    assert_eq!(
        repository.get_task(&second.id).unwrap().unwrap().status,
        TaskStatus::Queued
    );

    repository
        .with_connection(|connection| {
            let (summary, details): (String, String) = connection
                .query_row(
                    "SELECT summary, details_json FROM audit_entries WHERE id = ?1",
                    params!["shared-audit-id"],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(RepositoryError::database)?;
            assert!(!summary.contains("Bearer secret"));
            assert!(!details.contains("Bearer secret"));
            Ok(())
        })
        .unwrap();
}
