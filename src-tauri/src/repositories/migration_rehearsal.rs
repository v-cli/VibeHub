//! P6 rehearsal; all files (including legacy inputs) are synthetic and disposable.
use super::{
    migrations::{migrate_through, migration_plan},
    SqliteRepository, LATEST_SCHEMA_VERSION,
};
use crate::{
    domain::ApiResult, error::ErrorCode, integration::AppState,
    services::pre_sync_snapshot::DiskSnapshot,
};
use rusqlite::{params, Connection, OpenFlags};
use std::{
    fs,
    path::{Path, PathBuf},
};

const DB: &str = "vibegui.sqlite3";
const NOW: &str = "2026-08-15T12:00:00Z";

fn seed_legacy(db: &Path, project: &Path, worktree: &Path) {
    let mut conn = Connection::open(db).unwrap();
    migrate_through(&mut conn, 8).unwrap();
    for (key, path, kind) in [("local", project, "private"), ("export", worktree, "git")] {
        conn.execute("INSERT INTO workspace_roots(id,path,display_name,created_at,updated_at,root_type,path_key) VALUES (?1,?2,?1,?3,?3,?4,?2)", params![key,path.to_str().unwrap(),NOW,kind]).unwrap();
        conn.execute("INSERT INTO projects(id,workspace_root_id,name,path,kind,path_key,scan_path_key,created_at,updated_at) VALUES (?1,?2,?1,?3,?4,?3,?3,?5,?5)", params![format!("project-{key}"),key,path.to_str().unwrap(),if kind == "git" { "git" } else { "plain" },NOW]).unwrap();
    }
    conn.execute("INSERT INTO sync_profiles(id,name,delete_policy,symlink_policy,line_ending_policy,permission_policy,created_at,updated_at) VALUES ('profile-legacy','Legacy profile','never','skip','preserve','preserve',?1,?1)", [NOW]).unwrap();
    conn.execute("INSERT INTO project_pairs(id,name,private_project_id,git_project_id,sync_direction,sync_profile_id,created_at,updated_at) VALUES ('legacy-pair','Legacy pair','project-local','project-export','private_to_git','profile-legacy',?1,?1)", [NOW]).unwrap();
    conn.execute(
        "INSERT INTO app_settings(key,value_json,updated_at) VALUES ('rehearsal.seed','true',?1)",
        [NOW],
    )
    .unwrap();
}

fn read_only(db: &Path) -> Connection {
    assert!(db.is_file());
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

fn one_backup(data: &Path) -> PathBuf {
    let entries: Vec<_> = fs::read_dir(data.join("backups/migrations"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries.len(), 1, "only a completed backup is published");
    entries.into_iter().next().unwrap()
}

/// Checks a separate restored copy using v8-compatible SQL, without invoking the
/// current repository constructor (that would upgrade the backup again).
fn assert_legacy_readable(db: &Path, expected_marker: i64) {
    let conn = read_only(db);
    assert_eq!(migration_plan(&conn).unwrap().current_version, 8);
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let row: (String, String, String) = conn
        .query_row(
            "SELECT id, private_project_id, git_project_id FROM project_pairs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "legacy-pair".into(),
            "project-local".into(),
            "project-export".into()
        )
    );
    let marker: i64 = conn
        .query_row(
            "SELECT count(*) FROM app_settings WHERE key = 'rehearsal.before_upgrade'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(marker, expected_marker);
    let later: i64 = conn
        .query_row(
            "SELECT count(*) FROM app_settings WHERE key = 'rehearsal.after_upgrade'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(later, 0, "restore reverts Hub metadata, not external data");
}

#[tokio::test]
async fn migration_rehearsal_upgrades_and_restores_disposable_v8_copy() {
    let temp = tempfile::tempdir().unwrap();
    // macOS may expose the temporary root through a /var symlink. Use its real
    // path for the fixture; production snapshot checks still reject links.
    let root = fs::canonicalize(temp.path()).unwrap();
    let tree = root.join("private project");
    let git_tree = root.join("git tree");
    let legacy = root.join("source.sqlite3");
    let working = root.join("working");
    for dir in [&tree, &git_tree, &working] {
        fs::create_dir(dir).unwrap();
    }
    fs::write(tree.join("example.txt"), b"original fixture").unwrap();
    seed_legacy(&legacy, &tree, &git_tree);
    let original = fs::read(&legacy).unwrap();
    let active_db = working.join(DB);
    fs::copy(&legacy, &active_db).unwrap();
    let wal = Connection::open(&active_db).unwrap();
    wal.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    wal.execute("INSERT INTO app_settings(key,value_json,updated_at) VALUES ('rehearsal.before_upgrade','true',?1)", [NOW]).unwrap();
    assert!(working.join(format!("{DB}-wal")).metadata().unwrap().len() > 0);

    let safety = working
        .join("safety-snapshots")
        .join(blake3::hash(b"project-local").to_hex().as_str());
    fs::create_dir_all(&safety).unwrap();
    let record = DiskSnapshot {
        storage_root: safety,
    }
    .capture(&tree, &uuid::Uuid::new_v4().to_string())
    .unwrap();
    let record_id = record.file_name().unwrap().to_str().unwrap().to_owned();
    let vr_root = temp.path().join("isolated-vibe");
    let app = AppState::open(working.clone(), vr_root.clone()).unwrap();
    assert!(
        matches!(app.list_project_pairs(), ApiResult::Success { data, .. } if data.len() == 1 && data[0].id == "legacy-pair")
    );
    assert!(
        matches!(app.vr_overview("legacy-pair").await, ApiResult::Failure { error, .. } if error.code == ErrorCode::ProtocolMismatch)
    );
    assert!(
        matches!(app.list_safety_snapshots("project-local"), ApiResult::Success { data, .. } if data == [record_id])
    );
    assert!(!vr_root.join("vr").exists());
    let backup = one_backup(&working);
    assert_legacy_readable(&backup, 1); // Captures the committed WAL row.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&backup).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    assert_eq!(
        migration_plan(&wal).unwrap().current_version,
        LATEST_SCHEMA_VERSION
    );
    wal.execute("INSERT INTO app_settings(key,value_json,updated_at) VALUES ('rehearsal.after_upgrade','true',?1)", [NOW]).unwrap();
    drop(app);
    drop(wal);
    let backup_bytes = fs::read(&backup).unwrap();
    let restored = temp.path().join("restored-v8.sqlite3");
    fs::copy(&backup, &restored).unwrap();
    assert_legacy_readable(&restored, 1);
    assert_eq!(fs::read(&backup).unwrap(), backup_bytes);
    assert_eq!(fs::read(&legacy).unwrap(), original);
    assert!(record.is_dir());
    assert_eq!(
        fs::read(tree.join("example.txt")).unwrap(),
        b"original fixture"
    );
    assert!(fs::read_dir(&git_tree).unwrap().next().is_none());
}

#[test]
fn migration_rehearsal_failure_rolls_back_the_whole_batch_and_keeps_backup() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(DB);
    seed_legacy(
        &path,
        Path::new("/fixture/private"),
        Path::new("/fixture/worktree"),
    );
    let conn = Connection::open(&path).unwrap();
    // Force migration 11 to fail after 9 and 10 would have run successfully.
    conn.execute_batch(
        "ALTER TABLE sync_profiles ADD COLUMN required_rules_json TEXT NOT NULL DEFAULT '[]';",
    )
    .unwrap();
    drop(conn);
    let backup_dir = temp.path().join("backups/migrations");
    assert!(SqliteRepository::open_with_migration_backup(&path, &backup_dir).is_err());
    let backup = one_backup(temp.path());
    assert_legacy_readable(&backup, 0);
    assert_legacy_readable(&path, 0);
    for p in [&path, &backup] {
        let check = read_only(p);
        let cols: i64 = check.query_row("SELECT count(*) FROM pragma_table_info('project_pairs') WHERE name = 'source_subpath'", [], |r| r.get(0)).unwrap();
        assert_eq!(
            cols, 0,
            "migration 10 must not survive a migration 11 failure"
        );
    }
}

#[test]
fn migration_rehearsal_rejects_invalid_ledgers_and_backup_destination() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(DB);
    seed_legacy(
        &path,
        Path::new("/fixture/private"),
        Path::new("/fixture/worktree"),
    );
    let invalid_destination = temp.path().join("not-a-directory");
    fs::write(&invalid_destination, b"leave me alone").unwrap();
    assert!(SqliteRepository::open_with_migration_backup(&path, &invalid_destination).is_err());
    assert_legacy_readable(&path, 0);
    let conn = Connection::open(&path).unwrap();
    conn.execute("DELETE FROM schema_migrations WHERE version = 2", [])
        .unwrap();
    drop(conn);
    let original = fs::read(&path).unwrap();
    assert_eq!(
        SqliteRepository::open(&path).err().unwrap().code(),
        ErrorCode::Conflict
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!temp.path().join("backups/migrations").exists());

    let unrelated = temp.path().join("unversioned.sqlite3");
    let conn = Connection::open(&unrelated).unwrap();
    conn.execute_batch(
        "CREATE TABLE user_data(value TEXT); INSERT INTO user_data VALUES ('fixture');",
    )
    .unwrap();
    drop(conn);
    let original = fs::read(&unrelated).unwrap();
    assert_eq!(
        SqliteRepository::open(&unrelated).err().unwrap().code(),
        ErrorCode::Conflict
    );
    assert_eq!(fs::read(&unrelated).unwrap(), original);
}
