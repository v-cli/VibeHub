//! Create only a legacy Hub record in the isolated catalog; not a VR Pair or a sync plan.
use super::{now_rfc3339, AppState};
use crate::{
    atlas_protocol::{
        valid_hub_create_id, HubCreateFailure as Failure, HubCreateOutcome as Outcome,
        HubCreateRequest, HubCreateResult, HubPairSummary,
    },
    repositories::{HubCreateSnapshot, PairingRepository},
};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);
const MAX_OPEN: usize = 16;

#[derive(Default)]
pub(crate) struct HubCreateReviews(Mutex<HashMap<Uuid, (Instant, HubCreateSnapshot)>>);

impl HubCreateReviews {
    fn issue(&self, snapshot: HubCreateSnapshot) -> Result<String, Failure> {
        let mut open = self.0.lock().map_err(|_| Failure::Unavailable)?;
        open.retain(|_, (at, _)| at.elapsed() < TTL);
        if open.len() >= MAX_OPEN {
            return Err(Failure::Unavailable);
        }
        let id = Uuid::new_v4();
        open.insert(id, (Instant::now(), snapshot));
        Ok(id.to_string())
    }

    fn take(&self, project: &str, id: &str) -> Result<Option<HubCreateSnapshot>, Failure> {
        let id = Uuid::parse_str(id).map_err(|_| Failure::ReviewExpired)?;
        let mut open = self.0.lock().map_err(|_| Failure::Unavailable)?;
        if open
            .get(&id)
            .is_none_or(|(_, snapshot)| snapshot.review.draft.project_id != project)
        {
            return Ok(None);
        }
        Ok(open
            .remove(&id)
            .filter(|(at, _)| at.elapsed() < TTL)
            .map(|(_, snapshot)| snapshot))
    }
}

impl AppState {
    pub fn atlas_hub_create(&self, request: HubCreateRequest) -> HubCreateResult {
        if self.isolated_vr_home.is_none() {
            return Err(Failure::Unavailable);
        }
        let scope = match &request {
            HubCreateRequest::Options { project_id, .. }
            | HubCreateRequest::Confirm { project_id, .. }
            | HubCreateRequest::Discard { project_id, .. } => project_id,
            HubCreateRequest::Prepare { draft } => &draft.project_id,
        };
        if !valid_hub_create_id(scope) {
            return Err(Failure::InvalidInput);
        }
        match request {
            HubCreateRequest::Options { project_id, search } => {
                if search.len() > 256 || search.chars().any(char::is_control) {
                    return Err(Failure::InvalidInput);
                }
                let options = self
                    .repository
                    .atlas_hub_create_options(&project_id, search.trim())
                    .map_err(|_| Failure::Unavailable)??;
                Ok(Outcome::Options { options })
            }
            HubCreateRequest::Prepare { draft } => {
                let snapshot = self
                    .repository
                    .atlas_hub_create_snapshot(&draft.normalize()?)
                    .map_err(|_| Failure::Unavailable)??;
                let review = snapshot.review.clone();
                let review_id = self.hub_create_reviews.issue(snapshot)?;
                Ok(Outcome::Prepared {
                    review: Box::new(review),
                    review_id,
                })
            }
            HubCreateRequest::Discard {
                project_id,
                review_id,
            } => {
                self.hub_create_reviews.take(&project_id, &review_id)?;
                Ok(Outcome::Discarded)
            }
            HubCreateRequest::Confirm {
                project_id,
                review_id,
            } => {
                let snapshot = self
                    .hub_create_reviews
                    .take(&project_id, &review_id)?
                    .ok_or(Failure::ReviewExpired)?;
                match self.repository.atlas_create_hub_pair(
                    &snapshot,
                    Uuid::new_v4().to_string(),
                    &now_rfc3339(),
                ) {
                    Ok(Ok(expected)) if matches!(self.repository.get_project_pair(&expected.id), Ok(Some(actual)) if actual == expected) =>
                    {
                        let review = snapshot.review;
                        Ok(Outcome::Verified {
                            project_id,
                            record: HubPairSummary {
                                id: expected.id,
                                name: expected.name,
                                private_project: Some(review.private.name),
                                git_project: Some(review.git.name),
                                profile: review.profile.name,
                            },
                        })
                    }
                    Ok(Err(failure)) => Err(failure),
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
        atlas_protocol::HubCreateDraft,
        repositories::{RepositoryError, SyncDirection, SyncProfile},
    };

    #[test]
    fn review_is_scoped_one_use_and_rechecks_catalog_rows_before_insert() {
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
            ('p','p-root','Source','/private/source','/private/source','plain','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
            ('g','g-root','Git','/git/project','/git/project','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
            ('not-git','g-root','Ordinary','/git/plain','/git/plain','plain','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');");
        let profile = SyncProfile::mvp("shared", "Shared", NOW);
        repo.create_sync_profile(&profile).unwrap();
        let draft = HubCreateDraft {
            project_id: "g".into(),
            peer_id: "p".into(),
            name: "New link".into(),
            source_subpath: "docs/examples".into(),
            profile_id: profile.id.clone(),
            identity_id: None,
            auto_snapshot: false,
        };
        let dispatch = |request| state.atlas_hub_create(request);
        let prepare = || {
            let Outcome::Prepared { review, review_id } = dispatch(HubCreateRequest::Prepare {
                draft: draft.clone(),
            })
            .unwrap() else {
                panic!("no review")
            };
            assert_eq!(review.private.id, "p");
            assert_eq!(review.git.id, "g");
            assert!(repo.list_project_pairs().unwrap().is_empty());
            review_id
        };
        let confirm_as = |project: &str, review_id: String| {
            dispatch(HubCreateRequest::Confirm {
                project_id: project.into(),
                review_id,
            })
        };
        let confirm = |id| confirm_as("g", id);
        let options = dispatch(HubCreateRequest::Options {
            project_id: "p".into(),
            search: "project".into(),
        })
        .unwrap();
        assert!(
            matches!(options, Outcome::Options { options } if options.anchor_is_private && options.peers.iter().map(|p| p.id.as_str()).eq(["g"]))
        );
        assert_eq!(
            dispatch(HubCreateRequest::Options {
                project_id: "not-git".into(),
                search: String::new()
            }),
            Err(Failure::Ineligible)
        );
        let invalid = HubCreateDraft {
            source_subpath: "inside/../elsewhere".into(),
            ..draft.clone()
        };
        assert_eq!(
            dispatch(HubCreateRequest::Prepare { draft: invalid }),
            Err(Failure::InvalidInput)
        );
        let stable = AppState::open(tmp.path().join("stable"), tmp.path().join("home")).unwrap();
        assert_eq!(
            stable.atlas_hub_create(HubCreateRequest::Prepare {
                draft: draft.clone()
            }),
            Err(Failure::Unavailable)
        );

        let cancelled = prepare();
        assert_eq!(
            dispatch(HubCreateRequest::Discard {
                project_id: "g".into(),
                review_id: cancelled.clone()
            }),
            Ok(Outcome::Discarded)
        );
        assert_eq!(confirm(cancelled), Err(Failure::ReviewExpired));
        let expired = prepare();
        state
            .hub_create_reviews
            .0
            .lock()
            .unwrap()
            .get_mut(&Uuid::parse_str(&expired).unwrap())
            .unwrap()
            .0 -= TTL;
        assert_eq!(confirm(expired), Err(Failure::ReviewExpired));
        for (change, restore) in [
            (
                "UPDATE projects SET hidden = 1 WHERE id = 'p'",
                "UPDATE projects SET hidden = 0 WHERE id = 'p'",
            ),
            (
                "UPDATE workspace_roots SET enabled = 0 WHERE id = 'g-root'",
                "UPDATE workspace_roots SET enabled = 1 WHERE id = 'g-root'",
            ),
            (
                "UPDATE projects SET name = 'Renamed' WHERE id = 'g'",
                "UPDATE projects SET name = 'Git' WHERE id = 'g'",
            ),
            (
                "UPDATE sync_profiles SET name = 'Drifted' WHERE id = 'shared'",
                "UPDATE sync_profiles SET name = 'Shared' WHERE id = 'shared'",
            ),
        ] {
            let stale = prepare();
            sql(change);
            assert_eq!(confirm(stale), Err(Failure::ScopeChanged));
            sql(restore);
        }
        let repeated_target = prepare();
        let approved = prepare();
        assert_eq!(
            confirm_as("p", approved.clone()),
            Err(Failure::ReviewExpired)
        );
        let Outcome::Verified { project_id, record } = confirm(approved.clone()).unwrap() else {
            panic!("no readback")
        };
        assert_eq!(project_id, "g");
        assert_eq!(confirm(approved), Err(Failure::ReviewExpired));
        assert_eq!(confirm(repeated_target), Err(Failure::Duplicate));
        assert_eq!(
            dispatch(HubCreateRequest::Prepare {
                draft: HubCreateDraft {
                    name: "Another name".into(),
                    ..draft
                }
            }),
            Err(Failure::Duplicate)
        );
        let pairs = repo.list_project_pairs().unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].id, record.id);
        assert_eq!(pairs[0].sync_direction, SyncDirection::PrivateToGit);
        assert_eq!(pairs[0].source_subpath.as_deref(), Some("docs/examples"));
        assert!(!pairs[0].auto_snapshot_before_sync);
    }
}

#[cfg(feature = "atlas-candidate")]
#[tauri::command]
pub(crate) async fn atlas_hub_create(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    request: HubCreateRequest,
) -> Result<HubCreateResult, ()> {
    if window.label() != "atlas" {
        return Err(());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.atlas_hub_create(request))
        .await
        .map_err(|_| ())
}
