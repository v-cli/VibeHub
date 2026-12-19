//! Review and create a shared Hub Sync Profile, without running a Hook or VR.
use super::{now_rfc3339, AppState};
use crate::{
    atlas_protocol::{
        HubProfileCreateFailure as Failure, HubProfileCreateOutcome as Outcome,
        HubProfileCreateRequest as Request, HubProfileCreateResult, HubProfileDraft,
        HubProfileHook, HubProfileSummary,
    },
    repositories::{PairingRepository, SyncProfile},
    services::transform_workflow::{controlled_workflow_registry, validate_controlled_command_ids},
};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(crate) struct ProfileCreateReviews(Mutex<HashMap<Uuid, (Instant, HubProfileDraft)>>);

fn check(draft: HubProfileDraft) -> Result<HubProfileDraft, Failure> {
    let draft = draft.normalize()?;
    for rules in [
        &draft.include_rules,
        &draft.exclude_rules,
        &draft.sensitive_rules,
        &draft.required_rules,
        &draft.preserved_rules,
        &draft.forbidden_rules,
    ] {
        for rule in rules {
            globset::GlobBuilder::new(&rule.replace('\\', "/"))
                .literal_separator(true)
                .backslash_escape(false)
                .build()
                .map_err(|_| Failure::InvalidRules)?;
        }
    }
    for hooks in [&draft.pre_hooks, &draft.post_hooks] {
        validate_controlled_command_ids(hooks).map_err(|_| Failure::InvalidHooks)?;
    }
    Ok(draft)
}

impl AppState {
    pub fn atlas_profile_create(&self, request: Request) -> HubProfileCreateResult {
        if self.isolated_vr_home.is_none() {
            return Err(Failure::Unavailable);
        }
        match request {
            Request::Hooks => Ok(Outcome::Hooks {
                items: controlled_workflow_registry()
                    .into_iter()
                    .map(|command| HubProfileHook {
                        id: command.id,
                        label: command.label,
                        risk_level: command.risk_level,
                        declared_outputs: command.declared_outputs,
                    })
                    .collect(),
            }),
            Request::Prepare { draft } => {
                let draft = check(*draft)?;
                if self
                    .repository
                    .atlas_profile_name_exists(&draft.name)
                    .map_err(|_| Failure::Unavailable)?
                {
                    return Err(Failure::Duplicate);
                }
                let mut reviews = self
                    .profile_create_reviews
                    .0
                    .lock()
                    .map_err(|_| Failure::Unavailable)?;
                reviews.retain(|_, (at, _)| at.elapsed() < TTL);
                if reviews.len() >= 16 {
                    return Err(Failure::Unavailable);
                }
                let id = Uuid::new_v4();
                reviews.insert(id, (Instant::now(), draft.clone()));
                Ok(Outcome::Prepared {
                    draft: Box::new(draft),
                    review_id: id.to_string(),
                })
            }
            Request::Confirm { ref review_id } | Request::Discard { ref review_id } => {
                let id = Uuid::parse_str(review_id).map_err(|_| Failure::ReviewExpired)?;
                let review = self
                    .profile_create_reviews
                    .0
                    .lock()
                    .map_err(|_| Failure::Unavailable)?
                    .remove(&id);
                if matches!(request, Request::Discard { .. }) {
                    return Ok(Outcome::Discarded);
                }
                let (_, draft) = review
                    .filter(|(at, _)| at.elapsed() < TTL)
                    .ok_or(Failure::ReviewExpired)?;
                let draft = check(draft)?;
                let mut profile =
                    SyncProfile::mvp(Uuid::new_v4().to_string(), draft.name, now_rfc3339());
                profile.include_rules = draft.include_rules;
                profile.exclude_rules = draft.exclude_rules;
                profile.sensitive_rules = draft.sensitive_rules;
                profile.required_rules = draft.required_rules;
                profile.preserved_rules = draft.preserved_rules;
                profile.forbidden_rules = draft.forbidden_rules;
                profile.symlink_policy = draft.symlink_policy;
                profile.line_ending_policy = draft.line_ending_policy;
                profile.pre_hooks = draft.pre_hooks;
                profile.post_hooks = draft.post_hooks;
                match self.repository.atlas_create_profile(&profile) {
                    Ok(false) => Err(Failure::Duplicate),
                    Ok(true) if matches!(self.repository.get_sync_profile(&profile.id), Ok(Some(actual)) if actual == profile) => {
                        Ok(Outcome::Verified {
                            profile: HubProfileSummary {
                                id: profile.id,
                                name: profile.name,
                                version: profile.version,
                                delete_policy: profile.delete_policy,
                            },
                        })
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
    #[test]
    fn profile_confirmation_is_one_use_and_compares_full_v1_readback() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open_atlas(dir.path().join("atlas")).unwrap();
        let draft = HubProfileDraft {
            name: " Reviewed Profile ".into(),
            include_rules: vec!["docs/**".into()],
            pre_hooks: vec!["vibegui.validate.required-entries".into()],
            post_hooks: vec!["vibegui.transform.package-manifest".into()],
            symlink_policy: "preserve".into(),
            line_ending_policy: "lf".into(),
            ..Default::default()
        };
        let prepare = |draft: HubProfileDraft| {
            state.atlas_profile_create(Request::Prepare {
                draft: Box::new(draft),
            })
        };
        let review = || match prepare(draft.clone()).unwrap() {
            Outcome::Prepared { review_id, draft } => {
                assert_eq!(draft.name, "Reviewed Profile");
                review_id
            }
            _ => panic!("expected review"),
        };
        let confirm = |review_id| state.atlas_profile_create(Request::Confirm { review_id });
        for invalid in ["../outside", "[malformed"] {
            assert_eq!(
                prepare(HubProfileDraft {
                    forbidden_rules: vec![invalid.into()],
                    ..draft.clone()
                }),
                Err(Failure::InvalidRules)
            );
        }
        for id in ["git status", "not-in-registry"] {
            assert_eq!(
                prepare(HubProfileDraft {
                    pre_hooks: vec![id.into()],
                    ..draft.clone()
                }),
                Err(Failure::InvalidHooks)
            );
        }
        assert_eq!(
            prepare(HubProfileDraft {
                line_ending_policy: "unsupported".into(),
                ..draft.clone()
            }),
            Err(Failure::InvalidPolicy)
        );
        let cancel = review();
        state
            .atlas_profile_create(Request::Discard {
                review_id: cancel.clone(),
            })
            .unwrap();
        assert_eq!(confirm(cancel), Err(Failure::ReviewExpired));
        let expired = review();
        state
            .profile_create_reviews
            .0
            .lock()
            .unwrap()
            .get_mut(&Uuid::parse_str(&expired).unwrap())
            .unwrap()
            .0 -= TTL;
        assert_eq!(confirm(expired), Err(Failure::ReviewExpired));
        let first = review();
        let second = review();
        assert!(!state
            .repository
            .atlas_profile_name_exists("Reviewed Profile")
            .unwrap());
        let Outcome::Verified { profile } = confirm(first.clone()).unwrap() else {
            panic!("expected v1 readback")
        };
        assert_eq!(confirm(first), Err(Failure::ReviewExpired));
        assert_eq!(confirm(second), Err(Failure::Duplicate));
        assert_eq!(prepare(draft.clone()), Err(Failure::Duplicate));
        let saved = state
            .repository
            .get_sync_profile(&profile.id)
            .unwrap()
            .unwrap();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.include_rules, draft.include_rules);
        assert_eq!(saved.pre_hooks, draft.pre_hooks);
        assert_eq!(saved.post_hooks, draft.post_hooks);
        assert_eq!(saved.symlink_policy, "preserve");
        assert_eq!(saved.line_ending_policy, "lf");
        assert_eq!(saved.permission_policy, "preserve");
        assert_eq!(saved.delete_policy, "never");
        assert!(state.repository.list_project_pairs().unwrap().is_empty());
        let stable = AppState::open(dir.path().join("stable"), dir.path().join("home")).unwrap();
        assert_eq!(
            stable.atlas_profile_create(Request::Hooks),
            Err(Failure::Unavailable)
        );
    }
}

#[cfg(feature = "atlas-candidate")]
#[tauri::command]
pub(crate) async fn atlas_profile_create(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    request: Request,
) -> Result<HubProfileCreateResult, ()> {
    if window.label() != "atlas" {
        return Err(());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.atlas_profile_create(request))
        .await
        .map_err(|_| ())
}
