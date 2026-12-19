use std::collections::{HashMap, HashSet};
use vibehub_protocol::*;

const TTL_MS: u64 = 300_000;

struct Review {
    at: u64,
    expected: MetadataSnapshot,
    change: Change,
}

enum Change {
    Metadata(MetadataValues),
    Visibility(bool),
    Relocation(ProjectRelocation),
}

#[derive(Default)]
pub(crate) struct SimMetadata {
    serial: u64,
    reviews: HashMap<String, Review>,
    edited: HashMap<String, MetadataSnapshot>,
    hidden: HashSet<String>,
    locations: HashMap<String, ProjectLocation>,
}

fn fixture_workspace(id: &str, name: &str) -> RegistrationWorkspace {
    RegistrationWorkspace {
        id: id.into(),
        name: name.into(),
        path: format!("/simulation/{id}"),
    }
}

pub(crate) fn fixture_path(id: &str) -> String {
    format!(
        "/simulation/workspace/{}",
        if id == "lumen" { "private" } else { id }
    )
}

fn relocation_workspaces() -> [RegistrationWorkspace; 4] {
    [
        fixture_workspace("moved", "Relocation workspace"),
        fixture_workspace("duplicate", "Occupied workspace"),
        fixture_workspace("escape", "Out-of-scope fixture"),
        fixture_workspace("workspace", "Simulation workspace"),
    ]
}

impl SimMetadata {
    pub fn hidden(&self, id: &str) -> bool {
        self.hidden.contains(id)
    }

    pub fn location(&self, id: &str) -> Option<&ProjectLocation> {
        self.locations.get(id)
    }

    pub fn relocated(&self, id: &str) -> bool {
        self.location(id)
            .is_some_and(|location| location.workspace.id != "workspace")
    }

    fn issue(
        &mut self,
        expected: MetadataSnapshot,
        change: Change,
        now_ms: u64,
    ) -> Result<String, MetadataFailure> {
        self.reviews
            .retain(|_, review| now_ms.saturating_sub(review.at) < TTL_MS);
        if self.reviews.len() >= 16 {
            return Err(MetadataFailure::Unavailable);
        }
        self.serial += 1;
        let review_id = format!("fixture-review-{}", self.serial);
        self.reviews.insert(
            review_id.clone(),
            Review {
                at: now_ms,
                expected,
                change,
            },
        );
        Ok(review_id)
    }

    pub fn summary(&self, mut project: ProjectSummary) -> ProjectSummary {
        if self.relocated(&project.id) {
            project.status = "ready".into();
        }
        if let Some(metadata) = self.edited.get(&project.id) {
            project.name = metadata.values.name.clone();
            project.labels = metadata.values.labels.clone();
            project.favorite = metadata.values.favorite;
        }
        project
    }

    pub fn dispatch(
        &mut self,
        request: MetadataRequest,
        project: ProjectSummary,
        registered_location: Option<ProjectLocation>,
        pending_handoff: bool,
        now_ms: u64,
    ) -> MetadataResult {
        use MetadataFailure as Failure;
        use MetadataOutcome as Outcome;
        let current = self
            .edited
            .get(&project.id)
            .cloned()
            .unwrap_or_else(|| MetadataSnapshot {
                project_id: project.id,
                revision: "fixture-original".into(),
                values: MetadataValues {
                    name: project.name,
                    labels: project.labels,
                    favorite: project.favorite,
                },
            });
        if self.hidden(&current.project_id)
            && matches!(
                request,
                MetadataRequest::Load { .. }
                    | MetadataRequest::Prepare { .. }
                    | MetadataRequest::RelocationOptions { .. }
                    | MetadataRequest::PrepareRelocation { .. }
            )
        {
            return Err(Failure::NotFound);
        }
        let location = || {
            self.locations
                .get(&current.project_id)
                .cloned()
                .or_else(|| registered_location.clone())
                .unwrap_or_else(|| ProjectLocation {
                    workspace: fixture_workspace("workspace", "Simulation workspace"),
                    folder: fixture_path(&current.project_id),
                })
        };
        match request {
            MetadataRequest::RelocationOptions { project_id } => {
                let current = location();
                let workspaces = relocation_workspaces()
                    .into_iter()
                    .filter(|root| {
                        root.id != current.workspace.id && root.path != current.workspace.path
                    })
                    .collect();
                Ok(Outcome::RelocationOptions {
                    project_id,
                    workspaces,
                })
            }
            MetadataRequest::PrepareRelocation {
                project_id,
                workspace_id,
            } => {
                let previous = location();
                let workspace = relocation_workspaces()
                    .into_iter()
                    .find(|root| root.id == workspace_id)
                    .ok_or(Failure::WorkspaceUnavailable)?;
                if workspace.path == previous.workspace.path {
                    return Err(Failure::Unchanged);
                }
                if workspace_id == "escape" {
                    return Err(Failure::OutsideWorkspace);
                }
                if workspace_id == "duplicate" {
                    return Err(Failure::Duplicate);
                }
                let basename = previous
                    .folder
                    .rsplit('/')
                    .next()
                    .ok_or(Failure::FolderUnavailable)?;
                let destination = ProjectLocation {
                    folder: format!("{}/{basename}", workspace.path),
                    workspace,
                };
                if self.locations.iter().any(|(id, location)| {
                    id != &project_id && location.folder == destination.folder
                }) {
                    return Err(Failure::Duplicate);
                }
                let relocation = ProjectRelocation {
                    project_id,
                    previous,
                    destination,
                };
                let review_id =
                    self.issue(current, Change::Relocation(relocation.clone()), now_ms)?;
                Ok(Outcome::RelocationPrepared {
                    review_id,
                    relocation,
                })
            }
            MetadataRequest::PrepareVisibility { project_id, hidden } => {
                if self.hidden(&project_id) == hidden {
                    return Err(Failure::Conflict);
                }
                let name = current.values.name.clone();
                let review_id = self.issue(current, Change::Visibility(hidden), now_ms)?;
                Ok(Outcome::VisibilityPrepared {
                    review_id,
                    project_id,
                    name,
                    hidden,
                })
            }
            MetadataRequest::Load { .. } => Ok(Outcome::Loaded(current)),
            MetadataRequest::Prepare { expected, proposed } => {
                proposed.validate()?;
                if current != expected {
                    return Err(Failure::Conflict);
                }
                if expected.values == proposed {
                    return Err(Failure::Unchanged);
                }
                let review_id =
                    self.issue(expected.clone(), Change::Metadata(proposed.clone()), now_ms)?;
                Ok(Outcome::Prepared {
                    review_id,
                    expected,
                    proposed,
                })
            }
            MetadataRequest::Discard {
                project_id,
                review_id,
            } => {
                self.take(&project_id, &review_id, now_ms);
                Ok(Outcome::Discarded)
            }
            MetadataRequest::Confirm {
                project_id,
                review_id,
            } => {
                let review = self
                    .take(&project_id, &review_id, now_ms)
                    .ok_or(Failure::ReviewExpired)?;
                if review.expected != current {
                    return Err(Failure::Conflict);
                }
                self.serial += 1;
                let mut next = MetadataSnapshot {
                    revision: format!("fixture-edit-{}", self.serial),
                    ..current
                };
                let outcome = match review.change {
                    Change::Visibility(hidden) => {
                        if hidden {
                            self.hidden.insert(project_id.clone());
                        } else {
                            self.hidden.remove(&project_id);
                        }
                        Outcome::VisibilityUpdated {
                            project_id: project_id.clone(),
                            hidden,
                        }
                    }
                    Change::Metadata(values) => {
                        next.values = values;
                        Outcome::Updated(next.clone())
                    }
                    Change::Relocation(relocation) => {
                        if pending_handoff {
                            return Err(Failure::PendingHandoff);
                        }
                        if self.locations.iter().any(|(id, location)| {
                            id != &project_id && location.folder == relocation.destination.folder
                        }) {
                            return Err(Failure::Duplicate);
                        }
                        self.locations
                            .insert(project_id.clone(), relocation.destination.clone());
                        Outcome::Relocated(relocation)
                    }
                };
                self.edited.insert(project_id.clone(), next);
                Ok(if project_id == "nova" {
                    Outcome::Unknown
                } else {
                    outcome
                })
            }
        }
    }

    fn take(&mut self, project_id: &str, review_id: &str, now_ms: u64) -> Option<Review> {
        if self.reviews.get(review_id)?.expected.project_id != project_id {
            return None;
        }
        self.reviews
            .remove(review_id)
            .filter(|review| now_ms.saturating_sub(review.at) < TTL_MS)
    }
}
