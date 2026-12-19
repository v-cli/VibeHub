use super::*;
use crate::atlas_protocol::{
    HubCreateDraft, HubCreateFailure as Failure, HubCreateIdentity, HubCreateOptions,
    HubCreateProfile, HubCreateProject, HubCreateReview, HubEditCurrent, HubUnlinkTarget,
    HUB_CREATE_OPTION_LIMIT,
};

type Checked<T> = RepositoryResult<Result<T, Failure>>;

#[derive(PartialEq, Eq)]
struct Endpoint {
    project: Project,
    workspace: WorkspaceRoot,
}

impl Endpoint {
    fn view(&self) -> HubCreateProject {
        HubCreateProject {
            id: self.project.id.clone(),
            name: self.project.name.clone(),
            path: self.project.path.clone(),
        }
    }

    fn private(&self) -> bool {
        self.workspace.root_type == "private"
    }
}

fn endpoint(db: &Connection, id: &str) -> RepositoryResult<Option<Endpoint>> {
    let Some(project) = db
        .query_row(
            &format!(
                "{} WHERE id = ?1 AND hidden = 0 AND missing = 0",
                project_select()
            ),
            [id],
            project_from_row,
        )
        .optional()
        .map_err(RepositoryError::database)?
    else {
        return Ok(None);
    };
    let workspace = db
        .query_row(
            &format!("{} WHERE id = ?1 AND enabled = 1", workspace_root_select()),
            [&project.workspace_root_id],
            workspace_root_from_row,
        )
        .optional()
        .map_err(RepositoryError::database)?;
    Ok(workspace
        .filter(|root| {
            root.root_type == "private"
                || (root.root_type == "git"
                    && matches!(project.kind.as_str(), "git" | "git_and_vv"))
        })
        .map(|workspace| Endpoint { project, workspace }))
}

fn identity_view(row: &Row<'_>) -> rusqlite::Result<HubCreateIdentity> {
    Ok(HubCreateIdentity {
        id: row.get(0)?,
        name: row.get(1)?,
        host: row.get(2)?,
    })
}

#[derive(PartialEq, Eq)]
pub(crate) struct HubCreateSnapshot {
    pub(crate) review: HubCreateReview,
    private: Endpoint,
    git: Endpoint,
    profile: SyncProfile,
    // Only the reference, display fields and revision are needed. No auth data is loaded.
    identity_revision: Option<String>,
}

fn snapshot(
    db: &Connection,
    draft: &HubCreateDraft,
    ignore_pair: Option<&str>,
) -> Checked<HubCreateSnapshot> {
    let Some(anchor) = endpoint(db, &draft.project_id)? else {
        return Ok(Err(Failure::Ineligible));
    };
    let Some(peer) = endpoint(db, &draft.peer_id)? else {
        return Ok(Err(Failure::Ineligible));
    };
    if anchor.private() == peer.private()
        || paths_collide_or_nest(&anchor.project.path_key, &peer.project.path_key)
    {
        return Ok(Err(Failure::Ineligible));
    }
    let (private, git) = if anchor.private() {
        (anchor, peer)
    } else {
        (peer, anchor)
    };
    let Some(profile) = db
        .query_row(
            &format!("{} WHERE id = ?1", sync_profile_select()),
            [&draft.profile_id],
            sync_profile_from_row,
        )
        .optional()
        .map_err(RepositoryError::database)?
    else {
        return Ok(Err(Failure::Ineligible));
    };
    let (identity, identity_revision) = if let Some(id) = &draft.identity_id {
        let Some((identity, revision)) = db
            .query_row(
                "SELECT id, name, host, updated_at FROM git_identities WHERE id = ?1",
                [id],
                |row| Ok((identity_view(row)?, row.get(3)?)),
            )
            .optional()
            .map_err(RepositoryError::database)?
        else {
            return Ok(Err(Failure::Ineligible));
        };
        (Some(identity), Some(revision))
    } else {
        (None, None)
    };
    let duplicate = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM project_pairs WHERE (?4 IS NULL OR id <> ?4)
                        AND (name = ?1 OR (private_project_id = ?2 AND git_project_id = ?3)))",
            params![draft.name, private.project.id, git.project.id, ignore_pair],
            |row| row.get::<_, bool>(0),
        )
        .map_err(RepositoryError::database)?;
    if duplicate {
        return Ok(Err(Failure::Duplicate));
    }
    let review = HubCreateReview {
        draft: draft.clone(),
        private: private.view(),
        git: git.view(),
        profile: HubCreateProfile {
            id: profile.id.clone(),
            name: profile.name.clone(),
            version: profile.version,
        },
        identity,
    };
    Ok(Ok(HubCreateSnapshot {
        review,
        private,
        git,
        profile,
        identity_revision,
    }))
}

impl SqliteRepository {
    pub(crate) fn atlas_hub_create_options(
        &self,
        id: &str,
        search: &str,
    ) -> Checked<HubCreateOptions> {
        let mut db = self.lock()?;
        let tx = db.transaction().map_err(RepositoryError::database)?;
        Self::hub_options(&tx, id, search)
    }

    fn hub_options(tx: &Connection, id: &str, search: &str) -> Checked<HubCreateOptions> {
        let Some(anchor) = endpoint(tx, id)? else {
            return Ok(Err(Failure::Ineligible));
        };
        let anchor_is_private = anchor.private();
        let limit = HUB_CREATE_OPTION_LIMIT + 1;
        let mut peers = tx.prepare(
            "SELECT p.id, p.name, p.path FROM projects p JOIN workspace_roots w ON p.workspace_root_id = w.id
             WHERE p.hidden = 0 AND p.missing = 0 AND w.enabled = 1 AND w.root_type = ?1
               AND (w.root_type = 'private' OR p.kind IN ('git', 'git_and_vv'))
               AND (instr(lower(p.name), lower(?2)) > 0 OR instr(lower(p.path), lower(?2)) > 0 OR ?2 = '')
             ORDER BY p.name COLLATE NOCASE, p.id LIMIT ?3",
        ).map_err(RepositoryError::database)?;
        let mut peers = peers
            .query_map(
                params![
                    if anchor_is_private { "git" } else { "private" },
                    search,
                    limit
                ],
                |row| {
                    Ok(HubCreateProject {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        path: row.get(2)?,
                    })
                },
            )
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        let mut profiles = tx.prepare("SELECT id, name, version FROM sync_profiles ORDER BY name COLLATE NOCASE, id LIMIT ?1")
            .map_err(RepositoryError::database)?;
        let mut profiles = profiles
            .query_map([limit], |row| {
                Ok(HubCreateProfile {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    version: row.get(2)?,
                })
            })
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        let mut identities = tx.prepare("SELECT id, name, host FROM git_identities ORDER BY name COLLATE NOCASE, id LIMIT ?1")
            .map_err(RepositoryError::database)?;
        let mut identities = identities
            .query_map([limit], identity_view)
            .map_err(RepositoryError::database)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(RepositoryError::database)?;
        let truncated = [peers.len(), profiles.len(), identities.len()].contains(&limit);
        peers.truncate(HUB_CREATE_OPTION_LIMIT);
        profiles.truncate(HUB_CREATE_OPTION_LIMIT);
        identities.truncate(HUB_CREATE_OPTION_LIMIT);
        Ok(Ok(HubCreateOptions {
            anchor: anchor.view(),
            anchor_is_private,
            peers,
            profiles,
            identities,
            truncated,
        }))
    }

    pub(crate) fn atlas_hub_create_snapshot(
        &self,
        draft: &HubCreateDraft,
    ) -> Checked<HubCreateSnapshot> {
        let mut db = self.lock()?;
        let tx = db.transaction().map_err(RepositoryError::database)?;
        snapshot(&tx, draft, None)
    }

    pub(crate) fn atlas_create_hub_pair(
        &self,
        approved: &HubCreateSnapshot,
        id: String,
        now: &str,
    ) -> Checked<ProjectPair> {
        let mut db = self.lock()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        let draft = &approved.review.draft;
        match snapshot(&tx, draft, None)? {
            Ok(current) if &current == approved => {}
            Err(Failure::Duplicate) => return Ok(Err(Failure::Duplicate)),
            _ => return Ok(Err(Failure::ScopeChanged)),
        }
        let mut pair = ProjectPair::mvp(
            id,
            &draft.name,
            &approved.private.project.id,
            &approved.git.project.id,
            &draft.profile_id,
            now,
        );
        pair.source_subpath =
            (!draft.source_subpath.is_empty()).then(|| draft.source_subpath.clone());
        pair.default_git_identity_id = draft.identity_id.clone();
        pair.auto_snapshot_before_sync = draft.auto_snapshot;
        validate_project_pair(&pair)?;
        validate_pair_references(&tx, &pair)?;
        insert_project_pair(&tx, &pair)?;
        tx.commit().map_err(RepositoryError::database)?;
        Ok(Ok(pair))
    }

    pub(crate) fn atlas_hub_edit_load(
        &self,
        target: &HubUnlinkTarget,
        search: &str,
    ) -> Checked<(HubEditCurrent, HubCreateOptions)> {
        let mut db = self.lock()?;
        let tx = db.transaction().map_err(RepositoryError::database)?;
        let (current, mut options) = match (
            current_edit(&tx, target)?,
            Self::hub_options(&tx, &target.project_id, search)?,
        ) {
            (Ok(current), Ok(options)) => (current.view, options),
            (Err(error), _) | (_, Err(error)) => return Ok(Err(error)),
        };
        let peer = if options.anchor_is_private {
            &current.before.git
        } else {
            &current.before.private
        };
        // Keep the registered choices visible even if the search or the cap would omit them.
        options.truncated |= pin(&mut options.peers, peer, |entry| &entry.id);
        options.truncated |= pin(&mut options.profiles, &current.before.profile, |entry| {
            &entry.id
        });
        if let Some(identity) = &current.before.identity {
            options.truncated |= pin(&mut options.identities, identity, |entry| &entry.id);
        }
        Ok(Ok((current, options)))
    }

    pub(crate) fn atlas_hub_edit_snapshot(
        &self,
        expected: &HubEditCurrent,
        draft: &HubCreateDraft,
    ) -> Checked<HubEditSnapshot> {
        let mut db = self.lock()?;
        let tx = db.transaction().map_err(RepositoryError::database)?;
        edit_snapshot(&tx, expected, draft)
    }

    pub(crate) fn atlas_edit_hub_pair(
        &self,
        approved: &HubEditSnapshot,
        now: &str,
    ) -> Checked<ProjectPair> {
        let mut db = self.lock()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(RepositoryError::database)?;
        match edit_snapshot(&tx, approved.current(), &approved.proposed().draft)? {
            Ok(current) if &current == approved => {}
            Err(Failure::Duplicate) => return Ok(Err(Failure::Duplicate)),
            _ => return Ok(Err(Failure::ScopeChanged)),
        }
        let draft = &approved.proposed().draft;
        let mut pair = approved.original.pair.clone();
        pair.name = draft.name.clone();
        pair.private_project_id = approved.proposed().private.id.clone();
        pair.git_project_id = approved.proposed().git.id.clone();
        pair.source_subpath =
            (!draft.source_subpath.is_empty()).then(|| draft.source_subpath.clone());
        pair.sync_profile_id = draft.profile_id.clone();
        pair.default_git_identity_id = draft.identity_id.clone();
        pair.auto_snapshot_before_sync = draft.auto_snapshot;
        pair.updated_at = now.into();
        validate_project_pair(&pair)?;
        validate_pair_references(&tx, &pair)?;
        write_project_pair_update(&tx, &pair)?;
        tx.commit().map_err(RepositoryError::database)?;
        Ok(Ok(pair))
    }

    pub(crate) fn atlas_hub_edit_verified(
        &self,
        pair: &ProjectPair,
        approved: &HubEditSnapshot,
    ) -> RepositoryResult<bool> {
        let mut db = self.lock()?;
        let tx = db.transaction().map_err(RepositoryError::database)?;
        let record = tx
            .query_row(
                &format!("{} WHERE id = ?1", project_pair_select()),
                [&pair.id],
                project_pair_from_row,
            )
            .optional()
            .map_err(RepositoryError::database)?;
        Ok(record.as_ref() == Some(pair)
            && read_manifest(&tx, &pair.id)? == approved.original.manifest)
    }
}

fn pin<T: Clone>(list: &mut Vec<T>, current: &T, id: impl Fn(&T) -> &str) -> bool {
    if list.iter().any(|row| id(row) == id(current)) {
        return false;
    }
    list.insert(0, current.clone());
    let omitted = list.len() > HUB_CREATE_OPTION_LIMIT;
    list.truncate(HUB_CREATE_OPTION_LIMIT);
    omitted
}

#[derive(PartialEq, Eq)]
struct Original {
    view: HubEditCurrent,
    pair: ProjectPair,
    dependencies: HubCreateSnapshot,
    manifest: Option<StoredSyncManifest>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct HubEditSnapshot {
    original: Original,
    proposed: HubCreateSnapshot,
}

impl HubEditSnapshot {
    pub(crate) fn current(&self) -> &HubEditCurrent {
        &self.original.view
    }
    pub(crate) fn proposed(&self) -> &HubCreateReview {
        &self.proposed.review
    }
}

fn current_edit(db: &Connection, target: &HubUnlinkTarget) -> Checked<Original> {
    let pair = db
        .query_row(
            &format!(
                "{} WHERE id = ?1 AND (private_project_id = ?2 OR git_project_id = ?2)",
                project_pair_select()
            ),
            params![target.hub_pair_id, target.project_id],
            project_pair_from_row,
        )
        .optional()
        .map_err(RepositoryError::database)?;
    let Some(pair) = pair else {
        return Ok(Err(Failure::Ineligible));
    };
    if endpoint(db, &target.project_id)?.is_none() {
        return Ok(Err(Failure::Ineligible));
    }
    if pair.sync_direction != SyncDirection::PrivateToGit {
        return Ok(Err(Failure::UnsupportedDirection));
    }
    let peer_id = if pair.private_project_id == target.project_id {
        &pair.git_project_id
    } else {
        &pair.private_project_id
    };
    let before = HubCreateDraft {
        project_id: target.project_id.clone(),
        peer_id: peer_id.clone(),
        name: pair.name.clone(),
        source_subpath: pair.source_subpath.clone().unwrap_or_default(),
        profile_id: pair.sync_profile_id.clone(),
        identity_id: pair.default_git_identity_id.clone(),
        auto_snapshot: pair.auto_snapshot_before_sync,
    };
    let dependencies = match snapshot(db, &before, Some(&pair.id))? {
        Ok(result) => result,
        Err(error) => return Ok(Err(error)),
    };
    if dependencies.private.project.id != pair.private_project_id {
        return Ok(Err(Failure::Ineligible));
    }
    let manifest = read_manifest(db, &pair.id)?;
    let view = HubEditCurrent {
        target: target.clone(),
        revision: pair.updated_at.clone(),
        before: dependencies.review.clone(),
        manifest_entries: manifest
            .as_ref()
            .map(|manifest| manifest.entries.len() as u64),
    };
    Ok(Ok(Original {
        view,
        pair,
        dependencies,
        manifest,
    }))
}

fn edit_snapshot(
    db: &Connection,
    expected: &HubEditCurrent,
    draft: &HubCreateDraft,
) -> Checked<HubEditSnapshot> {
    let original = match current_edit(db, &expected.target)? {
        Ok(original) if &original.view == expected => original,
        _ => return Ok(Err(Failure::ScopeChanged)),
    };
    if let Err(error) = original.view.check_draft(draft) {
        return Ok(Err(error));
    }
    let proposed = match snapshot(db, draft, Some(&original.pair.id))? {
        Ok(result) => result,
        Err(error) => return Ok(Err(error)),
    };
    Ok(Ok(HubEditSnapshot { original, proposed }))
}
