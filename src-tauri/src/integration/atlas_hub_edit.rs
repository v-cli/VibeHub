//! Single-use reviews for editing one legacy, one-way Hub record. No VR calls.
use super::{now_rfc3339, AppState};
use crate::{
    atlas_protocol::{
        valid_hub_create_id, HubEditOutcome as Outcome, HubEditRequest, HubEditResult,
        HubPairSummary, HubPairWriteFailure as Failure, HubUnlinkTarget,
    },
    repositories::HubEditSnapshot,
};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(crate) struct HubEditReviews(Mutex<HashMap<Uuid, (Instant, HubEditSnapshot)>>);

impl HubEditReviews {
    fn issue(&self, snapshot: HubEditSnapshot) -> Result<String, Failure> {
        let mut open = self.0.lock().map_err(|_| Failure::Unavailable)?;
        open.retain(|_, (at, _)| at.elapsed() < TTL);
        if open.len() >= 16 {
            return Err(Failure::Unavailable);
        }
        let id = Uuid::new_v4();
        open.insert(id, (Instant::now(), snapshot));
        Ok(id.to_string())
    }

    fn take(
        &self,
        target: &HubUnlinkTarget,
        review_id: &str,
    ) -> Result<Option<HubEditSnapshot>, Failure> {
        let id = Uuid::parse_str(review_id).map_err(|_| Failure::ReviewExpired)?;
        let mut open = self.0.lock().map_err(|_| Failure::Unavailable)?;
        if open
            .get(&id)
            .is_none_or(|(_, edit)| &edit.current().target != target)
        {
            return Ok(None);
        }
        Ok(open
            .remove(&id)
            .filter(|(at, _)| at.elapsed() < TTL)
            .map(|(_, edit)| edit))
    }
}

impl AppState {
    pub fn atlas_hub_edit(&self, request: HubEditRequest) -> HubEditResult {
        if self.isolated_vr_home.is_none() {
            return Err(Failure::Unavailable);
        }
        let target = match &request {
            HubEditRequest::Load { target, .. }
            | HubEditRequest::Confirm { target, .. }
            | HubEditRequest::Discard { target, .. } => target,
            HubEditRequest::Prepare { current, .. } => &current.target,
        };
        if !valid_hub_create_id(&target.project_id) || !valid_hub_create_id(&target.hub_pair_id) {
            return Err(Failure::InvalidInput);
        }
        match request {
            HubEditRequest::Load { target, search } => {
                if search.len() > 256 || search.chars().any(char::is_control) {
                    return Err(Failure::InvalidInput);
                }
                let (current, options) = self
                    .repository
                    .atlas_hub_edit_load(&target, search.trim())
                    .map_err(|_| Failure::Unavailable)??;
                Ok(Outcome::Loaded {
                    current: Box::new(current),
                    options,
                })
            }
            HubEditRequest::Prepare { current, draft } => {
                let snapshot = self
                    .repository
                    .atlas_hub_edit_snapshot(&current, &draft.normalize()?)
                    .map_err(|_| Failure::Unavailable)??;
                let proposed = Box::new(snapshot.proposed().clone());
                let review_id = self.hub_edit_reviews.issue(snapshot)?;
                Ok(Outcome::Prepared {
                    current,
                    proposed,
                    review_id,
                })
            }
            HubEditRequest::Discard { target, review_id } => {
                self.hub_edit_reviews.take(&target, &review_id)?;
                Ok(Outcome::Discarded)
            }
            HubEditRequest::Confirm { target, review_id } => {
                let snapshot = self
                    .hub_edit_reviews
                    .take(&target, &review_id)?
                    .ok_or(Failure::ReviewExpired)?;
                match self
                    .repository
                    .atlas_edit_hub_pair(&snapshot, &now_rfc3339())
                {
                    Ok(Ok(pair))
                        if matches!(
                            self.repository.atlas_hub_edit_verified(&pair, &snapshot),
                            Ok(true)
                        ) =>
                    {
                        let review = snapshot.proposed();
                        Ok(Outcome::Verified {
                            target,
                            record: HubPairSummary {
                                id: pair.id,
                                name: pair.name,
                                private_project: Some(review.private.name.clone()),
                                git_project: Some(review.git.name.clone()),
                                profile: review.profile.name.clone(),
                            },
                        })
                    }
                    Ok(Err(error)) => Err(error),
                    _ => Ok(Outcome::Unknown),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        atlas_protocol::{HubCreateRequest, HubEditCurrent},
        repositories::{
            PairingRepository, ProjectPair, RepositoryError, SyncDirection, SyncManifestRepository,
            SyncProfile,
        },
    };

    #[test]
    fn edit_reviews_freeze_binding_and_manifest_without_reusing_create_authorization() {
        const NOW: &str = "2026-12-19T00:00:00Z";
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::open_atlas(tmp.path().join("atlas")).unwrap();
        let repo = &state.repository;
        let sql = |text: &str| {
            repo.with_connection(|db| db.execute_batch(text).map_err(RepositoryError::database))
                .unwrap()
        };
        sql("INSERT INTO workspace_roots(id,path,path_key,display_name,root_type,created_at,updated_at) VALUES
            ('p-root','/private','/private','Private','private','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
            ('g-root','/git','/git','Git','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');
            INSERT INTO projects(id,workspace_root_id,name,path,path_key,kind,created_at,updated_at) VALUES
            ('p','p-root','Private','/private/project','/private/project','plain','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
            ('g1','g-root','Git One','/git/one','/git/one','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
            ('g2','g-root','Git Two','/git/two','/git/two','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
            ('g3','g-root','Git Three','/git/three','/git/three','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
            ('g4','g-root','Git Four','/git/four','/git/four','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');");
        let shared = SyncProfile::mvp("shared", "Shared", NOW);
        let second = SyncProfile::mvp("other-profile", "Other Profile", NOW);
        repo.create_sync_profile(&shared).unwrap();
        repo.create_sync_profile(&second).unwrap();
        let protected = ProjectPair::mvp("locked", "Locked", "p", "g1", &shared.id, NOW);
        let free = ProjectPair::mvp("free", "Free", "p", "g2", &shared.id, NOW);
        let mut advanced = ProjectPair::mvp("both", "Both", "p", "g4", &shared.id, NOW);
        advanced.sync_direction = SyncDirection::Bidirectional;
        for pair in [&protected, &free, &advanced] {
            repo.create_project_pair(pair).unwrap();
        }
        sql("INSERT INTO pair_sync_manifests VALUES ('locked',1,'src','dst','profile','identity','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');
             INSERT INTO pair_sync_manifest_entries(pair_id,relative_path,size_bytes,last_synced_at) VALUES ('locked','file.txt',1,'2026-12-19T00:00:00Z');");

        let target = |scope: &str, pair: &str| HubUnlinkTarget {
            project_id: scope.into(),
            hub_pair_id: pair.into(),
        };
        let load = |target| {
            state.atlas_hub_edit(HubEditRequest::Load {
                target,
                search: "nonmatching".into(),
            })
        };
        let read = |target| {
            let Outcome::Loaded { current, options } = load(target).unwrap() else {
                panic!("no record")
            };
            assert_eq!(
                options.peers.len(),
                1,
                "current choice pinned even under a narrow search"
            );
            assert_eq!(options.peers[0].id, current.before.draft.peer_id);
            current
        };
        let prepare = |current: &HubEditCurrent, draft| {
            state.atlas_hub_edit(HubEditRequest::Prepare {
                current: Box::new(current.clone()),
                draft,
            })
        };
        let review = |current: &HubEditCurrent| {
            let mut draft = current.before.draft.clone();
            draft.name = "Renamed".into();
            draft.auto_snapshot = false;
            let Outcome::Prepared { review_id, .. } = prepare(current, draft).unwrap() else {
                panic!("no review")
            };
            review_id
        };
        let confirm =
            |target, review_id| state.atlas_hub_edit(HubEditRequest::Confirm { target, review_id });
        assert_eq!(load(target("g3", "locked")), Err(Failure::Ineligible));
        assert_eq!(
            load(target("p", "both")),
            Err(Failure::UnsupportedDirection)
        );
        assert_eq!(load(target("p", "vr-not-hub")), Err(Failure::Ineligible));
        let locked = read(target("p", "locked"));
        assert_eq!(locked.manifest_entries, Some(1));
        assert_eq!(
            prepare(&locked, locked.before.draft.clone()),
            Err(Failure::Unchanged)
        );
        for draft in [
            crate::atlas_protocol::HubCreateDraft {
                peer_id: "g3".into(),
                ..locked.before.draft.clone()
            },
            crate::atlas_protocol::HubCreateDraft {
                source_subpath: "docs".into(),
                ..locked.before.draft.clone()
            },
            crate::atlas_protocol::HubCreateDraft {
                profile_id: second.id.clone(),
                ..locked.before.draft.clone()
            },
            crate::atlas_protocol::HubCreateDraft {
                identity_id: Some("different".into()),
                ..locked.before.draft.clone()
            },
        ] {
            assert_eq!(prepare(&locked, draft), Err(Failure::ManifestProtected));
        }
        let cancelled = review(&locked);
        state
            .atlas_hub_edit(HubEditRequest::Discard {
                target: locked.target.clone(),
                review_id: cancelled.clone(),
            })
            .unwrap();
        assert_eq!(
            confirm(locked.target.clone(), cancelled),
            Err(Failure::ReviewExpired)
        );
        let expired = review(&locked);
        state
            .hub_edit_reviews
            .0
            .lock()
            .unwrap()
            .get_mut(&Uuid::parse_str(&expired).unwrap())
            .unwrap()
            .0 -= TTL;
        assert_eq!(
            confirm(locked.target.clone(), expired),
            Err(Failure::ReviewExpired)
        );
        let stale = review(&locked);
        sql("UPDATE pair_sync_manifest_entries SET size_bytes = 2 WHERE pair_id = 'locked'");
        assert_eq!(
            confirm(locked.target.clone(), stale),
            Err(Failure::ScopeChanged)
        );
        assert_eq!(
            repo.get_project_pair("locked").unwrap(),
            Some(protected.clone())
        );
        let before_manifest = repo.get_sync_manifest("locked").unwrap();
        let approved = review(&locked);
        assert_eq!(
            confirm(target("g1", "locked"), approved.clone()),
            Err(Failure::ReviewExpired)
        );
        assert_eq!(
            confirm(target("p", "free"), approved.clone()),
            Err(Failure::ReviewExpired)
        );
        assert_eq!(
            state.atlas_hub_create(HubCreateRequest::Confirm {
                project_id: "p".into(),
                review_id: approved.clone()
            }),
            Err(Failure::ReviewExpired)
        );
        assert!(
            matches!(confirm(locked.target.clone(), approved.clone()), Ok(Outcome::Verified { record, .. }) if record.id == "locked" && record.name == "Renamed")
        );
        assert_eq!(
            confirm(locked.target.clone(), approved),
            Err(Failure::ReviewExpired)
        );
        assert_eq!(repo.get_sync_manifest("locked").unwrap(), before_manifest);

        let unprotected = read(target("p", "free"));
        let duplicate = crate::atlas_protocol::HubCreateDraft {
            peer_id: "g1".into(),
            ..unprotected.before.draft.clone()
        };
        assert_eq!(prepare(&unprotected, duplicate), Err(Failure::Duplicate));
        let mut draft = unprotected.before.draft.clone();
        draft.peer_id = "g3".into();
        draft.profile_id = second.id.clone();
        draft.source_subpath = "docs/examples".into();
        let prepare_binding = || match prepare(&unprotected, draft.clone()).unwrap() {
            Outcome::Prepared { review_id, .. } => review_id,
            _ => panic!("no review"),
        };
        let stale = prepare_binding();
        sql("INSERT INTO pair_sync_manifests VALUES ('free',1,'src','dst','profile','identity','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z')");
        assert_eq!(
            confirm(unprotected.target.clone(), stale),
            Err(Failure::ScopeChanged)
        );
        let empty_manifest = read(target("p", "free"));
        assert_eq!(empty_manifest.manifest_entries, Some(0));
        assert_eq!(
            prepare(&empty_manifest, draft.clone()),
            Err(Failure::ManifestProtected)
        );
        sql("DELETE FROM pair_sync_manifests WHERE pair_id = 'free'");
        let stale = prepare_binding();
        sql("UPDATE workspace_roots SET enabled = 0 WHERE id = 'g-root'");
        assert_eq!(
            confirm(unprotected.target.clone(), stale),
            Err(Failure::ScopeChanged)
        );
        sql("UPDATE workspace_roots SET enabled = 1 WHERE id = 'g-root'");
        assert!(matches!(
            confirm(unprotected.target.clone(), prepare_binding()),
            Ok(Outcome::Verified { .. })
        ));
        let actual = repo.get_project_pair("free").unwrap().unwrap();
        assert_eq!(actual.created_at, free.created_at);
        assert_eq!(actual.git_project_id, "g3");
        assert_eq!(actual.source_subpath.as_deref(), Some("docs/examples"));
        assert_eq!(actual.sync_profile_id, second.id);
        assert!(repo.get_sync_manifest("free").unwrap().is_none());
        assert_eq!(load(target("g2", "free")), Err(Failure::Ineligible));
        assert!(matches!(
            load(target("g3", "free")),
            Ok(Outcome::Loaded { .. })
        ));
        assert_eq!(repo.get_project_pair("both").unwrap(), Some(advanced));
    }
}

#[cfg(feature = "atlas-candidate")]
#[tauri::command]
pub(crate) async fn atlas_hub_edit(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    request: HubEditRequest,
) -> Result<HubEditResult, ()> {
    if window.label() != "atlas" {
        return Err(());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.atlas_hub_edit(request))
        .await
        .map_err(|_| ())
}
