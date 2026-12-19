//! Read-only projection of shared Hub profiles and their SQLite references.
use super::*;
use crate::atlas_protocol::{
    HubProfileImpact, HubProfilePage, HubProfileReference, HubProfileReferenceCounts,
    HubProfileSummary, HUB_PROFILE_PAGE_SIZE,
};

fn profile_summary(row: &Row<'_>) -> rusqlite::Result<HubProfileSummary> {
    Ok(HubProfileSummary {
        id: row.get(0)?,
        name: row.get(1)?,
        version: row.get(2)?,
        delete_policy: row.get(3)?,
    })
}

// Both sides must be visible before returning a Pair's ID or names. References
// with a hidden (or unavailable catalog) endpoint still count against the profile.
const LINKS: &str = "WITH links AS (
    SELECT p.id, p.name, source.name AS private_name, target.name AS git_name,
           p.sync_direction,
           coalesce(source.hidden, 1) = 0 AND coalesce(target.hidden, 1) = 0 AS visible,
           manifest.pair_id IS NOT NULL AS has_manifest
    FROM project_pairs p
    LEFT JOIN projects source ON source.id = p.private_project_id
    LEFT JOIN projects target ON target.id = p.git_project_id
    LEFT JOIN pair_sync_manifests manifest ON manifest.pair_id = p.id
    WHERE p.sync_profile_id = ?1
)";

fn page_offset(page: u32) -> u64 {
    u64::from(page.saturating_sub(1)) * u64::from(HUB_PROFILE_PAGE_SIZE)
}

fn profile_name_exists(db: &Connection, name: &str) -> RepositoryResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_profiles WHERE name = ?1)",
        [name],
        |row| row.get(0),
    )
    .map_err(RepositoryError::database)
}

impl SqliteRepository {
    pub(crate) fn atlas_profile_name_exists(&self, name: &str) -> RepositoryResult<bool> {
        profile_name_exists(&*self.lock()?, name)
    }

    pub(crate) fn atlas_create_profile(&self, profile: &SyncProfile) -> RepositoryResult<bool> {
        validate_sync_profile(profile)?;
        if profile.version != 1 {
            return Err(RepositoryError::invalid(
                "A new sync profile must start at version one.",
            ));
        }
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        if profile_name_exists(&tx, &profile.name)? {
            return Ok(false);
        }
        insert_sync_profile_with_audit(&tx, profile)?;
        tx.commit().map_err(RepositoryError::database)?;
        Ok(true)
    }

    pub(crate) fn atlas_hub_profiles(
        &self,
        page: u32,
        search: &str,
    ) -> RepositoryResult<HubProfilePage> {
        const FILTER: &str =
            "WHERE ?1 = '' OR instr(lower(name), lower(?1)) > 0 OR instr(lower(id), lower(?1)) > 0";
        let mut connection = self.lock()?;
        let tx = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let needle = search.trim();
        let total = tx
            .query_row(
                &format!("SELECT count(*) FROM sync_profiles {FILTER}"),
                [needle],
                |row| row.get(0),
            )
            .map_err(RepositoryError::database)?;
        let mut rows = tx
            .prepare(&format!(
                "SELECT id, name, version, delete_policy FROM sync_profiles {FILTER}
             ORDER BY name COLLATE NOCASE, id LIMIT ?2 OFFSET ?3",
            ))
            .map_err(RepositoryError::database)?;
        let items = rows
            .query_map(
                params![needle, HUB_PROFILE_PAGE_SIZE, page_offset(page)],
                profile_summary,
            )
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(HubProfilePage {
            search: search.into(),
            page,
            total,
            items,
        })
    }

    pub(crate) fn atlas_hub_profile_impact(
        &self,
        id: &str,
        page: u32,
    ) -> RepositoryResult<Option<HubProfileImpact>> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction()
            .map_err(RepositoryError::database)?;
        let profile = tx
            .query_row(
                "SELECT id, name, version, delete_policy FROM sync_profiles WHERE id = ?1",
                [id],
                profile_summary,
            )
            .optional()
            .map_err(RepositoryError::database)?;
        let Some(profile) = profile else {
            return Ok(None);
        };
        let references = tx
            .query_row(
                &format!(
                    "{LINKS} SELECT count(*) FILTER (WHERE visible AND has_manifest),
                            count(*) FILTER (WHERE visible AND NOT has_manifest),
                            count(*) FILTER (WHERE NOT visible AND has_manifest),
                            count(*) FILTER (WHERE NOT visible AND NOT has_manifest)
                     FROM links",
                ),
                [id],
                |row| {
                    Ok(HubProfileReferenceCounts {
                        visible_with_manifest: row.get(0)?,
                        visible_without_manifest: row.get(1)?,
                        restricted_with_manifest: row.get(2)?,
                        restricted_without_manifest: row.get(3)?,
                    })
                },
            )
            .map_err(RepositoryError::database)?;
        let mut rows = tx.prepare(&format!(
            "{LINKS} SELECT id, name, private_name, git_name, sync_direction = 'bidirectional',
                            CASE WHEN has_manifest THEN (SELECT count(*) FROM pair_sync_manifest_entries e WHERE e.pair_id = links.id) END
                     FROM links WHERE visible ORDER BY name COLLATE NOCASE, id LIMIT ?2 OFFSET ?3",
        )).map_err(RepositoryError::database)?;
        let items = rows
            .query_map(
                params![id, HUB_PROFILE_PAGE_SIZE, page_offset(page)],
                |row| {
                    Ok(HubProfileReference {
                        hub_pair_id: row.get(0)?,
                        name: row.get(1)?,
                        private_project: row.get(2)?,
                        git_project: row.get(3)?,
                        bidirectional: row.get(4)?,
                        manifest_entries: row.get(5)?,
                    })
                },
            )
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        Ok(Some(HubProfileImpact {
            profile,
            page,
            references,
            items,
        }))
    }
}
