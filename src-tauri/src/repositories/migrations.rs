use super::error::{RepositoryError, RepositoryResult};
use rusqlite::{params, Connection, OptionalExtension};

const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../../migrations/0001_initial.sql")),
    (
        2,
        include_str!("../../migrations/0002_tool_health_states.sql"),
    ),
    (3, include_str!("../../migrations/0003_project_index.sql")),
    (4, include_str!("../../migrations/0004_git_identities.sql")),
    (
        5,
        include_str!("../../migrations/0005_pairing_profiles.sql"),
    ),
    (6, include_str!("../../migrations/0006_sync_manifests.sql")),
    (7, include_str!("../../migrations/0007_workspace_roots.sql")),
    (
        8,
        include_str!("../../migrations/0008_project_overrides.sql"),
    ),
    (
        9,
        include_str!("../../migrations/0009_safe_default_sync_profile.sql"),
    ),
    (
        10,
        include_str!("../../migrations/0010_pair_source_mapping.sql"),
    ),
    (
        11,
        include_str!("../../migrations/0011_sync_profile_boundaries.sql"),
    ),
];

pub const LATEST_SCHEMA_VERSION: i64 = 11;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationPlan {
    pub current_version: i64,
    pub target_version: i64,
    pub pending_versions: Vec<i64>,
}

impl MigrationPlan {
    pub fn requires_backup(&self) -> bool {
        !self.pending_versions.is_empty() && self.current_version > 0
    }
}

/// Performs a read-only compatibility check. A database created by a newer app
/// is rejected instead of being opened and potentially downgraded.
pub fn migration_plan(connection: &Connection) -> RepositoryResult<MigrationPlan> {
    let has_migration_table = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |_| Ok(()),
        )
        .optional()
        .map_err(RepositoryError::database)?
        .is_some();
    let current_version = if has_migration_table {
        let (min, max, count): (i64, i64, i64) = connection
            .query_row(
                "SELECT COALESCE(MIN(version), 0), COALESCE(MAX(version), 0), COUNT(*) FROM schema_migrations",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(RepositoryError::database)?;
        if max > LATEST_SCHEMA_VERSION {
            return Err(RepositoryError::conflict(
                "The local database was created by a newer VibeHub version.",
            ));
        }
        if count > 0 && (min != 1 || count != max) {
            return Err(RepositoryError::conflict("The VibeHub migration history is incomplete or invalid. Use an intact backup; the database was not upgraded."));
        }
        max
    } else {
        0
    };
    if current_version == 0 {
        let user_objects: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name NOT GLOB 'sqlite_*' AND name <> 'schema_migrations')",
            [], |row| row.get(0),
        ).map_err(RepositoryError::database)?;
        if user_objects {
            return Err(RepositoryError::conflict(
                "The database has no supported VibeHub schema history. It was not upgraded.",
            ));
        }
    }
    Ok(MigrationPlan {
        current_version,
        target_version: LATEST_SCHEMA_VERSION,
        pending_versions: MIGRATIONS
            .iter()
            .map(|(version, _)| *version)
            .filter(|version| *version > current_version)
            .collect(),
    })
}

/// Enables connection invariants and atomically upgrades an empty or older DB.
/// Failed migration transactions are rolled back by SQLite before returning.
pub fn migrate(connection: &mut Connection) -> RepositoryResult<()> {
    migrate_with_backup(connection, |_| Ok(()))
}

/// Run the backup callback with SQLite's writer lock held, while the old
/// database can still be read from a separate connection.
pub(crate) fn migrate_with_backup<T>(
    connection: &mut Connection,
    before: impl FnOnce(&MigrationPlan) -> RepositoryResult<T>,
) -> RepositoryResult<T> {
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(RepositoryError::database)?;

    if !foreign_keys_enabled(connection)? {
        return Err(RepositoryError::database(
            "SQLite foreign key enforcement could not be enabled",
        ));
    }

    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(RepositoryError::database)?;
    let plan = migration_plan(&transaction)?;
    let result = before(&plan)?;
    if plan.pending_versions.is_empty() {
        return Ok(result);
    }
    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            ) STRICT;",
        )
        .map_err(RepositoryError::database)?;

    for (version, sql) in MIGRATIONS
        .iter()
        .filter(|(version, _)| *version > plan.current_version)
    {
        transaction
            .execute_batch(sql)
            .map_err(RepositoryError::database)?;
        transaction
            .execute(
                "INSERT INTO schema_migrations(version) VALUES (?1)",
                params![version],
            )
            .map_err(RepositoryError::database)?;
    }
    transaction.commit().map_err(RepositoryError::database)?;
    Ok(result)
}

pub fn foreign_keys_enabled(connection: &Connection) -> RepositoryResult<bool> {
    connection
        .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, bool>(0))
        .map_err(RepositoryError::database)
}

#[cfg(test)]
pub(crate) fn migrate_through(
    connection: &mut Connection,
    target_version: i64,
) -> RepositoryResult<()> {
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             ) STRICT;",
        )
        .map_err(RepositoryError::database)?;
    for (version, sql) in MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= target_version)
    {
        let transaction = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        transaction
            .execute_batch(sql)
            .map_err(RepositoryError::database)?;
        transaction
            .execute(
                "INSERT INTO schema_migrations(version) VALUES (?1)",
                params![version],
            )
            .map_err(RepositoryError::database)?;
        transaction.commit().map_err(RepositoryError::database)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn apply_test_migration(
    connection: &mut Connection,
    version: i64,
    sql: &str,
) -> RepositoryResult<()> {
    let transaction = connection
        .transaction()
        .map_err(RepositoryError::database)?;
    transaction
        .execute_batch(sql)
        .map_err(RepositoryError::database)?;
    transaction
        .execute(
            "INSERT INTO schema_migrations(version) VALUES (?1)",
            params![version],
        )
        .map_err(RepositoryError::database)?;
    transaction.commit().map_err(RepositoryError::database)
}
