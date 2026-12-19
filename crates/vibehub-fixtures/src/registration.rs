use std::collections::{BTreeMap, HashMap};
use vibehub_protocol::*;

const WORKSPACE_ID: &str = "atlas-fixture-workspace";
const PATH: &str = "/simulation/workspace";
const TTL_MS: u64 = 300_000;

fn workspace() -> RegistrationWorkspace {
    RegistrationWorkspace {
        id: WORKSPACE_ID.into(),
        name: "Simulation workspace".into(),
        path: PATH.into(),
    }
}

#[derive(Default)]
pub(crate) struct SimRegistration {
    serial: u64,
    reviews: HashMap<String, (u64, RegistrationTarget)>,
    projects: BTreeMap<String, ProjectSummary>,
}

impl SimRegistration {
    pub fn projects(&self) -> impl Iterator<Item = &ProjectSummary> {
        self.projects.values()
    }

    pub fn location(&self, id: &str) -> Option<ProjectLocation> {
        let (folder, _) = self.projects.iter().find(|(_, project)| project.id == id)?;
        Some(ProjectLocation {
            workspace: workspace(),
            folder: format!("{PATH}/{folder}"),
        })
    }

    pub fn dispatch(&mut self, request: RegistrationRequest, now_ms: u64) -> RegistrationResult {
        use RegistrationFailure as Failure;
        use RegistrationOutcome as Outcome;
        match request {
            RegistrationRequest::Workspaces {} => Ok(Outcome::Workspaces(vec![workspace()])),
            RegistrationRequest::Prepare { draft } => {
                draft.validate()?;
                if draft.workspace_id != WORKSPACE_ID {
                    return Err(Failure::WorkspaceUnavailable);
                }
                let folder = draft.relative_folder.as_str();
                if self.projects.contains_key(folder) || folder == "private" {
                    return Err(Failure::Duplicate);
                }
                if !matches!(folder, "import-ready" | "another-ready" | "unknown-result") {
                    return Err(Failure::FolderUnavailable);
                }
                self.reviews
                    .retain(|_, (at, _)| now_ms.saturating_sub(*at) < TTL_MS);
                if self.reviews.len() >= 16 {
                    return Err(Failure::Unavailable);
                }
                self.serial += 1;
                let review_id = format!("register-{}", self.serial);
                let target = RegistrationTarget {
                    canonical_folder: format!("{PATH}/{folder}"),
                    draft,
                    workspace: workspace(),
                };
                self.reviews
                    .insert(review_id.clone(), (now_ms, target.clone()));
                Ok(Outcome::Prepared { review_id, target })
            }
            RegistrationRequest::Discard { review_id } => {
                self.reviews.remove(&review_id);
                Ok(Outcome::Discarded)
            }
            RegistrationRequest::Confirm { review_id } => {
                let (_, target) = self
                    .reviews
                    .remove(&review_id)
                    .filter(|(at, _)| now_ms.saturating_sub(*at) < TTL_MS)
                    .ok_or(Failure::ReviewExpired)?;
                let folder = target.draft.relative_folder.clone();
                if self.projects.contains_key(&folder) {
                    return Err(Failure::Duplicate);
                }
                let project = ProjectSummary {
                    id: format!("registration-{review_id}"),
                    name: target.draft.name.clone(),
                    labels: vec![],
                    favorite: false,
                    status: "ready".into(),
                };
                self.projects.insert(folder.clone(), project.clone());
                if folder == "unknown-result" {
                    Ok(Outcome::Unknown)
                } else {
                    Ok(Outcome::Registered { target, project })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_is_non_writing_single_use_and_expires() {
        let mut data = SimRegistration::default();
        let draft = RegistrationDraft {
            workspace_id: WORKSPACE_ID.into(),
            name: "Project".into(),
            relative_folder: "import-ready".into(),
        };
        let prepare = || RegistrationRequest::Prepare {
            draft: draft.clone(),
        };
        let id = |result: RegistrationResult| match result.unwrap() {
            RegistrationOutcome::Prepared { review_id, .. } => review_id,
            _ => panic!("expected review"),
        };
        let stale = id(data.dispatch(prepare(), 0));
        assert_eq!(data.projects().count(), 0);
        let confirm = |review_id| RegistrationRequest::Confirm { review_id };
        assert_eq!(
            data.dispatch(confirm(stale), TTL_MS),
            Err(RegistrationFailure::ReviewExpired)
        );
        let fresh = id(data.dispatch(prepare(), TTL_MS));
        assert!(matches!(
            data.dispatch(confirm(fresh.clone()), TTL_MS),
            Ok(RegistrationOutcome::Registered { .. })
        ));
        assert_eq!(
            data.dispatch(confirm(fresh), TTL_MS),
            Err(RegistrationFailure::ReviewExpired)
        );
        assert_eq!(
            data.dispatch(prepare(), TTL_MS),
            Err(RegistrationFailure::Duplicate)
        );
        assert_eq!(data.projects().count(), 1);
    }
}
