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
        connection
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(RepositoryError::database)?
    } else {
        0
    };
    if current_version > LATEST_SCHEMA_VERSION {
        return Err(RepositoryError::conflict(
            "The local database was created by a newer VibeHub version.",
        ));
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
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(RepositoryError::database)?;

    if !foreign_keys_enabled(connection)? {
        return Err(RepositoryError::database(
            "SQLite foreign key enforcement could not be enabled",
        ));
    }

    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            ) STRICT;",
        )
        .map_err(RepositoryError::database)?;

    for (version, sql) in MIGRATIONS {
        let applied = connection
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = ?1",
                params![version],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(RepositoryError::database)?
            .is_some();
        if applied {
            continue;
        }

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
