//! Candidate-only unlink of a Hub SQLite record. VR is not a dependency.
use super::AppState;
use crate::{
    atlas_protocol::{
        HubUnlinkFailure as Failure, HubUnlinkOutcome as Outcome, HubUnlinkRequest,
        HubUnlinkResult, HubUnlinkTarget,
    },
    repositories::HubUnlinkSnapshot,
};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);
const MAX_OPEN: usize = 16;

struct Review {
    issued: Instant,
    snapshot: HubUnlinkSnapshot,
}

#[derive(Default)]
pub(crate) struct HubUnlinkReviews(Mutex<HashMap<Uuid, Review>>);

impl HubUnlinkReviews {
    fn issue(&self, snapshot: HubUnlinkSnapshot) -> Result<String, Failure> {
        let mut reviews = self.0.lock().map_err(|_| Failure::Unavailable)?;
        reviews.retain(|_, review| review.issued.elapsed() < TTL);
        if reviews.len() >= MAX_OPEN {
            return Err(Failure::Unavailable);
        }
        let id = Uuid::new_v4();
        reviews.insert(
            id,
            Review {
                issued: Instant::now(),
                snapshot,
            },
        );
        Ok(id.to_string())
    }

    fn take(&self, target: &HubUnlinkTarget, review_id: &str) -> Result<Option<Review>, Failure> {
        let id = Uuid::parse_str(review_id).map_err(|_| Failure::ReviewExpired)?;
        let mut reviews = self.0.lock().map_err(|_| Failure::Unavailable)?;
        if !reviews
            .get(&id)
            .is_some_and(|review| review.snapshot.impact.target() == *target)
        {
            return Ok(None);
        }
        Ok(reviews
            .remove(&id)
            .filter(|review| review.issued.elapsed() < TTL))
    }
}

impl AppState {
    pub fn atlas_hub_unlink(&self, request: HubUnlinkRequest) -> HubUnlinkResult {
        if self.isolated_vr_home.is_none() {
            return Err(Failure::Unavailable);
        }
        let target = match &request {
            HubUnlinkRequest::Prepare { expected } => expected.target(),
            HubUnlinkRequest::Confirm { target, .. } | HubUnlinkRequest::Discard { target, .. } => {
                target.clone()
            }
        };
        if ![&target.project_id, &target.hub_pair_id]
            .into_iter()
            .all(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
        {
            return Err(Failure::InvalidArgument);
        }
        match request {
            HubUnlinkRequest::Prepare { expected } => {
                let snapshot = self
                    .repository
                    .atlas_hub_unlink_snapshot(&target)
                    .map_err(|_| Failure::Unavailable)?
                    .filter(|snapshot| snapshot.impact == expected)
                    .ok_or(Failure::Conflict)?;
                let impact = snapshot.impact.clone();
                let review_id = self.hub_unlink_reviews.issue(snapshot)?;
                Ok(Outcome::Prepared { impact, review_id })
            }
            HubUnlinkRequest::Discard { review_id, .. } => {
                self.hub_unlink_reviews.take(&target, &review_id)?;
                Ok(Outcome::Discarded)
            }
            HubUnlinkRequest::Confirm { review_id, .. } => {
                let review = self
                    .hub_unlink_reviews
                    .take(&target, &review_id)?
                    .ok_or(Failure::ReviewExpired)?;
                match self.repository.atlas_unlink_hub_pair(&review.snapshot) {
                    Ok(false) => Err(Failure::Conflict),
                    Ok(true)
                        if matches!(
                            self.repository
                                .atlas_hub_unlink_verified(&target.hub_pair_id),
                            Ok(true)
                        ) =>
                    {
                        Ok(Outcome::Verified { target })
                    }
                    _ => Ok(Outcome::Unknown),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repositories::{PairingRepository, ProjectPair, RepositoryError, SyncProfile};

    #[test]
    fn unlink_requires_one_current_review_of_the_exact_hub_record_and_dependencies() {
        const NOW: &str = "2026-12-19T00:00:00Z";
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open_atlas(dir.path().join("atlas")).unwrap();
        let repo = &state.repository;
        let sql = |statement: &str| {
            repo.with_connection(|db| {
                db.execute_batch(statement)
                    .map_err(RepositoryError::database)
            })
            .unwrap();
        };
        sql("INSERT INTO workspace_roots(id,path,path_key,display_name,root_type,created_at,updated_at)
                VALUES ('private-root','/private','/private','Private','private','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
                       ('git-root','/git','/git','Git','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');
             INSERT INTO projects(id,workspace_root_id,name,path,path_key,kind,created_at,updated_at)
                VALUES ('source','private-root','Source','/private/source','/private/source','plain','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
                       ('git','git-root','Git','/git/one','/git/one','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z'),
                       ('other-git','git-root','Other','/git/two','/git/two','git','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');");
        let profile = SyncProfile::mvp("shared", "Shared", NOW);
        repo.create_sync_profile(&profile).unwrap();
        let pair = ProjectPair::mvp("hub", "Link", "source", "git", &profile.id, NOW);
        let other = ProjectPair::mvp(
            "other",
            "Other link",
            "source",
            "other-git",
            &profile.id,
            NOW,
        );
        repo.create_project_pair(&pair).unwrap();
        repo.create_project_pair(&other).unwrap();
        sql("INSERT INTO pair_sync_manifests VALUES ('hub',1,'src','dst','profile','identity','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');
             INSERT INTO pair_sync_manifest_entries(pair_id,relative_path,size_bytes,last_synced_at)
                VALUES ('hub','file.txt',1,'2026-12-19T00:00:00Z');");
        let impact = repo
            .atlas_hub_unlink_impact("source", "hub")
            .unwrap()
            .unwrap();
        let target = impact.target();
        let stable = AppState::open(dir.path().join("stable"), dir.path().join("home")).unwrap();
        assert_eq!(
            stable.atlas_hub_unlink(HubUnlinkRequest::Prepare {
                expected: impact.clone()
            }),
            Err(Failure::Unavailable)
        );
        let dispatch = |request| state.atlas_hub_unlink(request);
        let prepare = || {
            let Outcome::Prepared { review_id, .. } = dispatch(HubUnlinkRequest::Prepare {
                expected: impact.clone(),
            })
            .unwrap() else {
                panic!("missing review")
            };
            review_id
        };
        let confirm = |review_id: String| {
            dispatch(HubUnlinkRequest::Confirm {
                target: target.clone(),
                review_id,
            })
        };
        let mut wrong_impact = impact.clone();
        wrong_impact.project_id = "other-git".into();
        assert_eq!(
            dispatch(HubUnlinkRequest::Prepare {
                expected: wrong_impact
            }),
            Err(Failure::Conflict)
        );

        let cancelled = prepare();
        assert_eq!(
            dispatch(HubUnlinkRequest::Discard {
                target: target.clone(),
                review_id: cancelled.clone()
            }),
            Ok(Outcome::Discarded)
        );
        assert_eq!(confirm(cancelled), Err(Failure::ReviewExpired));
        let expired = prepare();
        state
            .hub_unlink_reviews
            .0
            .lock()
            .unwrap()
            .get_mut(&Uuid::parse_str(&expired).unwrap())
            .unwrap()
            .issued -= TTL;
        assert_eq!(confirm(expired), Err(Failure::ReviewExpired));

        for edit in [
            "UPDATE project_pairs SET auto_snapshot_before_sync = 0 WHERE id = 'hub'",
            "UPDATE pair_sync_manifest_entries SET size_bytes = 2 WHERE pair_id = 'hub'",
            "UPDATE project_pairs SET id = 'replaced' WHERE id = 'other'",
        ] {
            let stale = prepare();
            sql(edit);
            assert_eq!(confirm(stale), Err(Failure::Conflict));
            assert!(!repo.atlas_hub_unlink_verified("hub").unwrap());
        }
        sql("UPDATE project_pairs SET id = 'other' WHERE id = 'replaced'");
        let stale = prepare();
        sql("UPDATE projects SET hidden = 1 WHERE id = 'source'");
        assert_eq!(confirm(stale), Err(Failure::Conflict));
        sql("UPDATE projects SET hidden = 0 WHERE id = 'source'");
        let mut stale_impact = impact.clone();
        stale_impact.manifest_entries = 0;
        assert_eq!(
            dispatch(HubUnlinkRequest::Prepare {
                expected: stale_impact
            }),
            Err(Failure::Conflict)
        );

        let approved = prepare();
        for wrong in [
            HubUnlinkTarget {
                project_id: "git".into(),
                ..target.clone()
            },
            HubUnlinkTarget {
                hub_pair_id: "other".into(),
                ..target.clone()
            },
        ] {
            assert_eq!(
                dispatch(HubUnlinkRequest::Confirm {
                    target: wrong,
                    review_id: approved.clone()
                }),
                Err(Failure::ReviewExpired)
            );
        }
        assert_eq!(
            confirm(approved.clone()),
            Ok(Outcome::Verified {
                target: target.clone()
            })
        );
        assert_eq!(confirm(approved), Err(Failure::ReviewExpired));
        assert!(repo.atlas_hub_unlink_verified("hub").unwrap());
        assert_eq!(repo.list_project_pairs().unwrap(), [other]);
        assert_eq!(repo.get_sync_profile(&profile.id).unwrap(), Some(profile));
    }
}

#[cfg(feature = "atlas-candidate")]
#[tauri::command]
pub(crate) async fn atlas_hub_unlink(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    request: HubUnlinkRequest,
) -> Result<HubUnlinkResult, ()> {
    if window.label() != "atlas" {
        return Err(());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.atlas_hub_unlink(request))
        .await
        .map_err(|_| ())
}
