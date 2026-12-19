//! Candidate-only project index reviews. Relocation checks directory identities
//! without changing the filesystem or VR configuration.
use super::{
    atlas_registration::{directory_identity, workspace_info},
    now_rfc3339, workspace_path_key, AppState,
};
use crate::{
    atlas_protocol::{
        MetadataFailure as Failure, MetadataOutcome as Outcome, MetadataRequest, MetadataResult,
        MetadataSnapshot, MetadataValues, ProjectLocation, ProjectRelocation,
        RegistrationWorkspace,
    },
    repositories::{
        Project, ProjectMetadataUpdate, ProjectRepository, RegistrationConflict, WorkspaceRoot,
        WorkspaceRootRepository,
    },
};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);
const MAX_OPEN: usize = 16;

enum Change {
    Metadata(MetadataValues),
    Visibility(bool),
    Relocation(Box<Relocation>),
}

#[derive(PartialEq, Eq)]
struct Relocation {
    previous: WorkspaceRoot,
    destination: WorkspaceRoot,
    root_identity: (u64, u64),
    folder_identity: (u64, u64),
    path_key: String,
    view: ProjectRelocation,
}

fn recorded_location(project: &Project, root: &WorkspaceRoot) -> ProjectLocation {
    ProjectLocation {
        workspace: RegistrationWorkspace {
            id: root.id.clone(),
            name: root.display_name.clone(),
            path: root.path.clone(),
        },
        folder: project.path.clone(),
    }
}

struct Review {
    at: Instant,
    expected: Project,
    proposed: Change,
}

#[derive(Default)]
pub(crate) struct MetadataReviews(Mutex<HashMap<Uuid, Review>>);

impl MetadataReviews {
    fn issue(&self, expected: Project, proposed: Change) -> Result<String, Failure> {
        let mut reviews = self.0.lock().map_err(|_| Failure::Unavailable)?;
        reviews.retain(|_, review| review.at.elapsed() < TTL);
        if reviews.len() >= MAX_OPEN {
            return Err(Failure::Unavailable);
        }
        let id = Uuid::new_v4();
        reviews.insert(
            id,
            Review {
                at: Instant::now(),
                expected,
                proposed,
            },
        );
        Ok(id.to_string())
    }

    fn take(&self, project_id: &str, review_id: &str) -> Result<Option<Review>, Failure> {
        let id = Uuid::parse_str(review_id).map_err(|_| Failure::ReviewExpired)?;
        let mut reviews = self.0.lock().map_err(|_| Failure::Unavailable)?;
        if reviews
            .get(&id)
            .is_none_or(|review| review.expected.id != project_id)
        {
            return Ok(None);
        }
        Ok(reviews
            .remove(&id)
            .filter(|review| review.at.elapsed() < TTL))
    }
}

fn snapshot(project: &Project) -> MetadataSnapshot {
    MetadataSnapshot {
        project_id: project.id.clone(),
        revision: project.updated_at.clone(),
        values: MetadataValues {
            name: project.name.clone(),
            labels: project.labels.clone(),
            favorite: project.favorite,
        },
    }
}

impl AppState {
    fn visible_atlas_metadata_project(&self, id: &str) -> Result<Project, Failure> {
        self.repository
            .get_project(id)
            .map_err(|_| Failure::Unavailable)?
            .filter(|project| !project.hidden)
            .ok_or(Failure::NotFound)
    }

    fn relocation_workspace(&self, id: &str) -> Result<WorkspaceRoot, Failure> {
        self.repository
            .get_workspace_root(id)
            .map_err(|_| Failure::Unavailable)?
            .ok_or(Failure::WorkspaceUnavailable)
    }

    fn relocation(&self, project: &Project, workspace_id: &str) -> Result<Relocation, Failure> {
        if project.workspace_root_id == workspace_id {
            return Err(Failure::Unchanged);
        }
        let previous = self.relocation_workspace(&project.workspace_root_id)?;
        let destination = self.relocation_workspace(workspace_id)?;
        let (workspace, root_identity) =
            workspace_info(&destination).ok_or(Failure::WorkspaceUnavailable)?;
        // Keep the legacy same-basename rule, but only index an existing, readable
        // strict child of the chosen workspace. The caller cannot supply a path.
        let name = Path::new(&project.path)
            .file_name()
            .ok_or(Failure::FolderUnavailable)?;
        let root = Path::new(&workspace.path);
        let candidate = root.join(name);
        let path = fs::canonicalize(&candidate).map_err(|_| Failure::FolderUnavailable)?;
        if path == root || !path.starts_with(root) {
            return Err(Failure::OutsideWorkspace);
        }
        let folder_identity = directory_identity(&path).ok_or(Failure::FolderUnavailable)?;
        let path_key = workspace_path_key(&path);
        let folder = path.to_str().ok_or(Failure::FolderUnavailable)?.to_owned();
        if fs::canonicalize(&project.path).ok().as_ref() == Some(&path) {
            return Err(Failure::Duplicate);
        }
        if fs::canonicalize(&candidate).ok().as_ref() != Some(&path)
            || workspace_info(&destination).as_ref() != Some(&(workspace.clone(), root_identity))
        {
            return Err(Failure::Conflict);
        }
        let view = ProjectRelocation {
            project_id: project.id.clone(),
            previous: recorded_location(project, &previous),
            destination: ProjectLocation { workspace, folder },
        };
        Ok(Relocation {
            previous,
            destination,
            root_identity,
            folder_identity,
            path_key,
            view,
        })
    }

    fn confirm_relocation(&self, project: &Project, approved: Relocation) -> MetadataResult {
        let mut handoffs = self
            .handoff_sessions
            .try_lock()
            .map_err(|_| Failure::Conflict)?;
        if handoffs.has_pending_project(&project.id) {
            return Err(Failure::PendingHandoff);
        }
        let checked = self
            .relocation(project, &approved.destination.id)
            .map_err(|error| {
                if error == Failure::Unavailable {
                    error
                } else {
                    Failure::Conflict
                }
            })?;
        if checked != approved {
            return Err(Failure::Conflict);
        }
        let result = self.repository.relocate_atlas_project(
            project,
            &approved.previous,
            &approved.destination,
            &approved.view.destination.folder,
            &approved.path_key,
            &now_rfc3339(),
        );
        if let Ok(Err(conflict)) = result {
            return Err(match conflict {
                RegistrationConflict::Duplicate => Failure::Duplicate,
                RegistrationConflict::WorkspaceChanged => Failure::Conflict,
            });
        }
        // On commit or unknown result, invalidate unused approvals while still serialized.
        handoffs.revoke_project_reviews(&project.id);
        self.exclude_confirmations
            .revoke_project_reviews(&project.id);
        let Ok(Ok(expected)) = result else {
            return Ok(Outcome::Unknown);
        };
        match self.repository.get_project(&project.id) {
            Ok(Some(actual))
                if actual == expected
                    && self
                        .relocation(project, &approved.destination.id)
                        .ok()
                        .as_ref()
                        == Some(&approved) =>
            {
                Ok(Outcome::Relocated(approved.view))
            }
            _ => Ok(Outcome::Unknown),
        }
    }

    pub fn atlas_metadata(&self, request: MetadataRequest) -> MetadataResult {
        if self.isolated_vr_home.is_none() {
            return Err(Failure::Unavailable);
        }
        let id = request.project_id();
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return Err(Failure::NotFound);
        }
        match request {
            MetadataRequest::Load { project_id } => Ok(Outcome::Loaded(snapshot(
                &self.visible_atlas_metadata_project(&project_id)?,
            ))),
            MetadataRequest::Prepare { expected, proposed } => {
                proposed.validate()?;
                let current = self.visible_atlas_metadata_project(&expected.project_id)?;
                if snapshot(&current) != expected {
                    return Err(Failure::Conflict);
                }
                if expected.values == proposed {
                    return Err(Failure::Unchanged);
                }
                let review_id = self
                    .metadata_reviews
                    .issue(current, Change::Metadata(proposed.clone()))?;
                Ok(Outcome::Prepared {
                    review_id,
                    expected,
                    proposed,
                })
            }
            MetadataRequest::PrepareVisibility { project_id, hidden } => {
                let current = self
                    .repository
                    .get_project(&project_id)
                    .map_err(|_| Failure::Unavailable)?
                    .ok_or(Failure::NotFound)?;
                if current.hidden == hidden {
                    return Err(Failure::Conflict);
                }
                let name = current.name.clone();
                let review_id = self
                    .metadata_reviews
                    .issue(current, Change::Visibility(hidden))?;
                Ok(Outcome::VisibilityPrepared {
                    review_id,
                    project_id,
                    name,
                    hidden,
                })
            }
            MetadataRequest::RelocationOptions { project_id } => {
                if !cfg!(target_os = "linux") {
                    return Err(Failure::Unavailable);
                }
                let project = self.visible_atlas_metadata_project(&project_id)?;
                let previous = self.relocation_workspace(&project.workspace_root_id)?;
                let workspaces = self
                    .repository
                    .list_workspace_roots()
                    .map_err(|_| Failure::Unavailable)?
                    .iter()
                    .filter(|root| root.id != previous.id)
                    .filter_map(workspace_info)
                    .map(|(workspace, _)| workspace)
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
                if !cfg!(target_os = "linux") {
                    return Err(Failure::Unavailable);
                }
                let project = self.visible_atlas_metadata_project(&project_id)?;
                let target = self.relocation(&project, &workspace_id)?;
                if self
                    .repository
                    .atlas_relocation_duplicate(&workspace_id, &target.path_key)
                    .map_err(|_| Failure::Unavailable)?
                {
                    return Err(Failure::Duplicate);
                }
                let relocation = target.view.clone();
                let review_id = self
                    .metadata_reviews
                    .issue(project, Change::Relocation(Box::new(target)))?;
                Ok(Outcome::RelocationPrepared {
                    review_id,
                    relocation,
                })
            }
            MetadataRequest::Discard {
                project_id,
                review_id,
            } => {
                self.metadata_reviews.take(&project_id, &review_id)?;
                Ok(Outcome::Discarded)
            }
            MetadataRequest::Confirm {
                project_id,
                review_id,
            } => {
                let review = self
                    .metadata_reviews
                    .take(&project_id, &review_id)?
                    .ok_or(Failure::ReviewExpired)?;
                let visibility = match &review.proposed {
                    Change::Visibility(hidden) => Some(*hidden),
                    _ => None,
                };
                // Serialize hide with candidate handoff/exclusion work. Preserve any
                // pending outcome, but invalidate unused authorizations for this project.
                let mut handoffs = if visibility == Some(true) {
                    Some(
                        self.handoff_sessions
                            .try_lock()
                            .map_err(|_| Failure::Conflict)?,
                    )
                } else {
                    None
                };
                let result = match review.proposed {
                    Change::Metadata(values) => self.repository.update_atlas_project_metadata(
                        &review.expected,
                        &ProjectMetadataUpdate {
                            name: Some(values.name),
                            labels: Some(values.labels),
                            favorite: Some(values.favorite),
                        },
                        &now_rfc3339(),
                    ),
                    Change::Visibility(hidden) => self.repository.update_atlas_project_visibility(
                        &review.expected,
                        hidden,
                        &now_rfc3339(),
                    ),
                    Change::Relocation(target) => {
                        return self.confirm_relocation(&review.expected, *target)
                    }
                };
                if let Some(handoffs) = handoffs.as_mut().filter(|_| !matches!(result, Ok(None))) {
                    handoffs.revoke_project_reviews(&project_id);
                    self.exclude_confirmations
                        .revoke_project_reviews(&project_id);
                }
                let expected = match result {
                    Ok(Some(updated)) => updated,
                    Ok(None) => return Err(Failure::Conflict),
                    Err(_) => return Ok(Outcome::Unknown),
                };
                // Independent readback after commit; a mismatch does not authorize a repeat.
                match self.repository.get_project(&project_id) {
                    Ok(Some(actual)) if actual == expected => Ok(match visibility {
                        Some(hidden) => Outcome::VisibilityUpdated { project_id, hidden },
                        None => Outcome::Updated(snapshot(&actual)),
                    }),
                    _ => Ok(Outcome::Unknown),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{domain::ApiResult, integration::WorkspaceRootInput};
    use serde_json::json;
    use std::fs;

    #[cfg(target_os = "linux")]
    #[test]
    fn relocation_requires_the_same_reviewed_project_workspaces_and_directory() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::open_atlas(tmp.path().join("atlas")).unwrap();
        let root = |name: &str| {
            let path = tmp.path().join(name);
            fs::create_dir(&path).unwrap();
            let input = serde_json::from_value(json!({"name":name, "path":path, "type":"private", "platform":"linux", "scanDepth":2, "followSymlinks":false,"excludePatterns":[],"enabled":true})).unwrap();
            let ApiResult::Success { data, .. } = state.create_workspace_root(input) else {
                panic!("fixture root")
            };
            (data.id, path)
        };
        let (source, old_root) = root("source");
        let (dest, new_root) = root("destination");
        let (third, nested_root) = root("escaping");
        let old = old_root.join("child");
        let new = new_root.join("child");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("keep.txt"), "source").unwrap();
        fs::create_dir(&new).unwrap();
        fs::write(new.join("keep.txt"), "destination").unwrap();
        symlink(&old, nested_root.join("child")).unwrap();
        let add = |root: &str, path: &Path| {
            let ApiResult::Success { data, .. } =
                state.add_project(super::super::ProjectConfigurationInput {
                    workspace_root_id: root.into(),
                    name: "Reviewed project".into(),
                    path: path.to_str().unwrap().into(),
                })
            else {
                panic!("fixture project")
            };
            data.id
        };
        let id = add(&source, &old);
        let read = || state.repository.get_project(&id).unwrap().unwrap();
        let initial = read();
        let prepare = |workspace_id: &str| {
            state.atlas_metadata(MetadataRequest::PrepareRelocation {
                project_id: id.clone(),
                workspace_id: workspace_id.into(),
            })
        };
        let review = || match prepare(&dest).unwrap() {
            Outcome::RelocationPrepared {
                review_id,
                relocation,
            } => {
                assert_eq!(relocation.previous.folder, old.to_str().unwrap());
                assert_eq!(relocation.destination.folder, new.to_str().unwrap());
                review_id
            }
            _ => panic!("expected relocation review"),
        };
        let confirm = |review_id: String| {
            state.atlas_metadata(MetadataRequest::Confirm {
                project_id: id.clone(),
                review_id,
            })
        };
        assert_eq!(prepare(&third), Err(Failure::OutsideWorkspace));
        assert_eq!(prepare(&source), Err(Failure::Unchanged));
        let cancelled = review();
        assert_eq!(read(), initial);
        state
            .atlas_metadata(MetadataRequest::Discard {
                project_id: id.clone(),
                review_id: cancelled.clone(),
            })
            .unwrap();
        assert_eq!(confirm(cancelled), Err(Failure::ReviewExpired));
        let stale = review();
        let duplicate = add(&dest, &new);
        assert_eq!(prepare(&dest), Err(Failure::Duplicate));
        assert_eq!(confirm(stale), Err(Failure::Duplicate));
        let different = new_root.join("another");
        fs::create_dir(&different).unwrap();
        state
            .repository
            .update_project_configuration(
                &duplicate,
                "Moved by legacy configuration",
                different.to_str().unwrap(),
                &workspace_path_key(&different),
                &initial.updated_at,
            )
            .unwrap();
        // Even a row whose configured path changed still owns its destination scan key.
        assert_eq!(prepare(&dest), Err(Failure::Duplicate));
        state.repository.delete_project(&duplicate).unwrap();
        let stale = review();
        let mut root = state.relocation_workspace(&dest).unwrap();
        root.enabled = false;
        state.repository.update_workspace_root(&root).unwrap();
        assert_eq!(prepare(&dest), Err(Failure::WorkspaceUnavailable));
        assert_eq!(confirm(stale), Err(Failure::Conflict));
        root.enabled = true;
        state.repository.update_workspace_root(&root).unwrap();
        let stale = review();
        let mut original_root = state.relocation_workspace(&source).unwrap();
        original_root.display_name = "Concurrent source rename".into();
        state
            .repository
            .update_workspace_root(&original_root)
            .unwrap();
        assert_eq!(confirm(stale), Err(Failure::Conflict));
        let stale = review();
        fs::rename(&new, new_root.join("replaced")).unwrap();
        assert_eq!(prepare(&dest), Err(Failure::FolderUnavailable));
        fs::create_dir(&new).unwrap();
        assert_eq!(confirm(stale), Err(Failure::Conflict));
        assert_eq!(read(), initial);
        let stale = review();
        state
            .repository
            .update_project_metadata(
                &id,
                &ProjectMetadataUpdate {
                    favorite: Some(true),
                    ..Default::default()
                },
                &initial.updated_at,
            )
            .unwrap();
        assert_eq!(confirm(stale), Err(Failure::Conflict));
        let fresh = review();
        assert!(matches!(confirm(fresh.clone()), Ok(Outcome::Relocated(_))));
        assert_eq!(confirm(fresh), Err(Failure::ReviewExpired));
        let relocated = read();
        assert_eq!(relocated.workspace_root_id, dest);
        assert_eq!(relocated.path, new.to_str().unwrap());
        assert_eq!(relocated.scan_path_key, relocated.path_key);
        assert!(relocated.favorite && relocated.manually_configured && !relocated.missing);
        assert_eq!(fs::read_to_string(old.join("keep.txt")).unwrap(), "source");
        assert_eq!(
            fs::read_to_string(new_root.join("replaced/keep.txt")).unwrap(),
            "destination"
        );
        assert_eq!(fs::read_dir(&new).unwrap().count(), 0);
    }

    #[test]
    fn atlas_metadata_reviews_do_not_overwrite_changes_and_preserve_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("workspace");
        let folder = base.join("project");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("keep.txt"), "original").unwrap();
        let state = AppState::open_atlas(tmp.path().join("atlas")).unwrap();
        let spec: WorkspaceRootInput = serde_json::from_value(json!({"name":"Fixture", "path":base, "type":"private", "platform":"linux", "scanDepth":2, "followSymlinks":false, "excludePatterns":[], "enabled":true})).unwrap();
        let ApiResult::Success { data: root, .. } = state.create_workspace_root(spec) else {
            panic!("fixture root");
        };
        let ApiResult::Success { data: project, .. } =
            state.add_project(super::super::ProjectConfigurationInput {
                workspace_root_id: root.id,
                name: "Initial".into(),
                path: folder.to_str().unwrap().into(),
            })
        else {
            panic!("fixture project");
        };
        let request = |request| state.atlas_metadata(request);
        let retrieve = || match request(MetadataRequest::Load {
            project_id: project.id.clone(),
        })
        .unwrap()
        {
            Outcome::Loaded(data) => data,
            _ => panic!("expected metadata"),
        };
        let proposed = MetadataValues {
            name: "Renamed".into(),
            labels: vec!["blue".into(), "reviewed".into()],
            favorite: true,
        };
        let prepare = |expected| {
            request(MetadataRequest::Prepare {
                expected,
                proposed: proposed.clone(),
            })
        };
        let id = |result: MetadataResult| match result.unwrap() {
            Outcome::Prepared { review_id, .. } => review_id,
            _ => panic!("expected review"),
        };
        let confirm = |review_id| {
            request(MetadataRequest::Confirm {
                project_id: project.id.clone(),
                review_id,
            })
        };
        let original = retrieve();
        let stale = id(prepare(original.clone()));
        assert_eq!(retrieve(), original);
        let update = ProjectMetadataUpdate {
            labels: Some(vec!["concurrent".into()]),
            ..Default::default()
        };
        // Deliberately reuse the timestamp: the transaction compares the whole row.
        state
            .repository
            .update_project_metadata(&project.id, &update, &original.revision)
            .unwrap();
        assert_eq!(confirm(stale), Err(Failure::Conflict));
        assert_eq!(prepare(original), Err(Failure::Conflict));
        let current = retrieve();
        assert_eq!(current.values.labels, ["concurrent"]);
        let cancelled = id(prepare(current.clone()));
        request(MetadataRequest::Discard {
            project_id: project.id.clone(),
            review_id: cancelled.clone(),
        })
        .unwrap();
        assert_eq!(confirm(cancelled), Err(Failure::ReviewExpired));
        let expired = id(prepare(current.clone()));
        state
            .metadata_reviews
            .0
            .lock()
            .unwrap()
            .get_mut(&Uuid::parse_str(&expired).unwrap())
            .unwrap()
            .at = Instant::now() - TTL;
        assert_eq!(confirm(expired), Err(Failure::ReviewExpired));
        let fresh = id(prepare(current));
        request(MetadataRequest::Discard {
            project_id: "wrong".into(),
            review_id: fresh.clone(),
        })
        .unwrap();
        assert_eq!(
            request(MetadataRequest::Confirm {
                project_id: "wrong".into(),
                review_id: fresh.clone()
            }),
            Err(Failure::ReviewExpired)
        );
        let before = state.repository.get_project(&project.id).unwrap().unwrap();
        let Outcome::Updated(readback) = confirm(fresh.clone()).unwrap() else {
            panic!("expected independent readback");
        };
        assert_eq!(readback.values, proposed);
        assert_eq!(retrieve(), readback);
        assert_eq!(confirm(fresh), Err(Failure::ReviewExpired));
        let mut actual = state.repository.get_project(&project.id).unwrap().unwrap();
        actual.name = before.name.clone();
        actual.labels = before.labels.clone();
        actual.favorite = before.favorite;
        actual.updated_at = before.updated_at.clone();
        assert_eq!(actual, before);
        assert_eq!(
            fs::read_to_string(folder.join("keep.txt")).unwrap(),
            "original"
        );
        let visible = retrieve();
        let Outcome::Prepared { review_id, .. } = request(MetadataRequest::Prepare {
            expected: visible,
            proposed: MetadataValues {
                name: "Never apply".into(),
                ..proposed
            },
        })
        .unwrap() else {
            panic!("review");
        };
        assert!(matches!(
            state.hide_project(&project.id),
            ApiResult::Success { .. }
        ));
        assert_eq!(confirm(review_id), Err(Failure::Conflict));
        assert_eq!(
            request(MetadataRequest::Load {
                project_id: project.id.clone()
            }),
            Err(Failure::NotFound)
        );
        let visibility_review = |hidden| match request(MetadataRequest::PrepareVisibility {
            project_id: project.id.clone(),
            hidden,
        })
        .unwrap()
        {
            Outcome::VisibilityPrepared { review_id, .. } => review_id,
            _ => panic!("expected visibility review"),
        };
        let restore = visibility_review(false);
        let duplicate_review = visibility_review(false);
        assert!(matches!(
            confirm(restore.clone()),
            Ok(Outcome::VisibilityUpdated { hidden: false, .. })
        ));
        assert_eq!(confirm(restore), Err(Failure::ReviewExpired));
        assert_eq!(confirm(duplicate_review), Err(Failure::Conflict));
        let hide = visibility_review(true);
        request(MetadataRequest::Discard {
            project_id: project.id.clone(),
            review_id: hide.clone(),
        })
        .unwrap();
        assert_eq!(confirm(hide), Err(Failure::ReviewExpired));
        let hide = visibility_review(true);
        assert!(matches!(
            confirm(hide),
            Ok(Outcome::VisibilityUpdated { hidden: true, .. })
        ));
        assert!(
            state
                .repository
                .get_project(&project.id)
                .unwrap()
                .unwrap()
                .hidden
        );
        let restore = visibility_review(false);
        assert!(matches!(
            confirm(restore),
            Ok(Outcome::VisibilityUpdated { hidden: false, .. })
        ));
        assert_eq!(
            retrieve(),
            snapshot(&state.repository.get_project(&project.id).unwrap().unwrap())
        );
    }
}

#[cfg(feature = "atlas-candidate")]
#[tauri::command]
pub(crate) async fn atlas_metadata(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    request: MetadataRequest,
) -> Result<MetadataResult, ()> {
    if window.label() != "atlas" {
        return Err(());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.atlas_metadata(request))
        .await
        .map_err(|_| ())
}
