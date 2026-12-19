//! Candidate-only registration of an existing directory. This writes catalog
//! metadata, not the workspace, and never provisions or scans a root.
use super::{indexed_project_dto, workspace_path_key, AppState, ProjectConfigurationInput};
use crate::{
    atlas_protocol::{
        ProjectSummary, RegistrationDraft, RegistrationFailure as Failure,
        RegistrationOutcome as Outcome, RegistrationRequest, RegistrationResult,
        RegistrationTarget, RegistrationWorkspace,
    },
    error::ErrorCode,
    repositories::{
        ProjectRepository, RegistrationConflict, WorkspaceRoot, WorkspaceRootRepository,
    },
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);
const MAX_REVIEWS: usize = 16;

#[derive(Clone, Eq, PartialEq)]
struct Target {
    workspace: WorkspaceRoot,
    path: PathBuf,
    root_identity: (u64, u64),
    folder_identity: (u64, u64),
    view: RegistrationTarget,
}

#[derive(Default)]
pub(crate) struct RegistrationReviews(Mutex<HashMap<Uuid, (Instant, Target)>>);

impl RegistrationReviews {
    fn prepare(&self, target: Target) -> Result<Uuid, Failure> {
        let mut reviews = self.0.lock().map_err(|_| Failure::Unavailable)?;
        reviews.retain(|_, (at, _)| at.elapsed() < TTL);
        if reviews.len() >= MAX_REVIEWS {
            return Err(Failure::Unavailable);
        }
        let id = Uuid::new_v4();
        reviews.insert(id, (Instant::now(), target));
        Ok(id)
    }

    fn take(&self, id: &str) -> Result<Option<Target>, Failure> {
        let id = Uuid::parse_str(id).map_err(|_| Failure::InvalidInput)?;
        Ok(self
            .0
            .lock()
            .map_err(|_| Failure::Unavailable)?
            .remove(&id)
            .filter(|(at, _)| at.elapsed() < TTL)
            .map(|(_, target)| target))
    }
}

#[cfg(target_os = "linux")]
pub(super) fn directory_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    // Open the directory to check access; do not enumerate or read its entries.
    let _readable = fs::read_dir(path).ok()?;
    let metadata = fs::metadata(path).ok()?;
    metadata.is_dir().then(|| (metadata.dev(), metadata.ino()))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn directory_identity(_: &Path) -> Option<(u64, u64)> {
    None
}

pub(super) fn workspace_info(root: &WorkspaceRoot) -> Option<(RegistrationWorkspace, (u64, u64))> {
    if !root.enabled {
        return None;
    }
    let canonical = fs::canonicalize(&root.path).ok()?;
    if workspace_path_key(&canonical) != root.path_key {
        return None;
    }
    let view = RegistrationWorkspace {
        id: root.id.clone(),
        name: root.display_name.clone(),
        path: canonical.to_str()?.to_owned(),
    };
    Some((view, directory_identity(&canonical)?))
}

impl AppState {
    fn registration_target(&self, draft: RegistrationDraft) -> Result<Target, Failure> {
        draft.validate()?;
        let workspace = self
            .repository
            .get_workspace_root(&draft.workspace_id)
            .map_err(|_| Failure::Unavailable)?
            .ok_or(Failure::WorkspaceUnavailable)?;
        let (view, root_identity) =
            workspace_info(&workspace).ok_or(Failure::WorkspaceUnavailable)?;
        let candidate = Path::new(&view.path).join(&draft.relative_folder);
        let path = self
            .validate_project_child_path(
                &draft.workspace_id,
                candidate.to_str().ok_or(Failure::InvalidFolder)?,
            )
            .map_err(|error| match error.code {
                ErrorCode::SecurityBlocked => Failure::OutsideWorkspace,
                ErrorCode::PathInvalid => Failure::FolderUnavailable,
                ErrorCode::NotFound => Failure::WorkspaceUnavailable,
                _ => Failure::Unavailable,
            })?;
        if !path.starts_with(&view.path) || path == Path::new(&view.path) {
            return Err(Failure::OutsideWorkspace);
        }
        let folder_identity = directory_identity(&path).ok_or(Failure::FolderUnavailable)?;
        let canonical_folder = path.to_str().ok_or(Failure::InvalidFolder)?.to_owned();
        // Detect replacement of the registered root during legacy path validation.
        if workspace_info(&workspace).as_ref() != Some(&(view.clone(), root_identity)) {
            return Err(Failure::ScopeChanged);
        }
        let view = RegistrationTarget {
            draft,
            workspace: view,
            canonical_folder,
        };
        Ok(Target {
            workspace,
            path,
            root_identity,
            folder_identity,
            view,
        })
    }

    pub fn atlas_registration(&self, request: RegistrationRequest) -> RegistrationResult {
        if self.isolated_vr_home.is_none() || !cfg!(target_os = "linux") {
            return Err(Failure::Unavailable);
        }
        match request {
            RegistrationRequest::Workspaces {} => {
                let roots = self
                    .repository
                    .list_workspace_roots()
                    .map_err(|_| Failure::Unavailable)?;
                Ok(Outcome::Workspaces(
                    roots
                        .iter()
                        .filter_map(workspace_info)
                        .map(|(view, _)| view)
                        .collect(),
                ))
            }
            RegistrationRequest::Prepare { draft } => {
                let target = self.registration_target(draft)?;
                if self
                    .repository
                    .atlas_path_registered(&workspace_path_key(&target.path))
                    .map_err(|_| Failure::Unavailable)?
                {
                    return Err(Failure::Duplicate);
                }
                let view = target.view.clone();
                let review_id = self.registration_reviews.prepare(target)?.to_string();
                Ok(Outcome::Prepared {
                    review_id,
                    target: view,
                })
            }
            RegistrationRequest::Discard { review_id } => {
                self.registration_reviews.take(&review_id)?;
                Ok(Outcome::Discarded)
            }
            RegistrationRequest::Confirm { review_id } => {
                let approved = self
                    .registration_reviews
                    .take(&review_id)?
                    .ok_or(Failure::ReviewExpired)?;
                let draft = approved.view.draft.clone();
                let current = self.registration_target(draft.clone()).map_err(|error| {
                    if error == Failure::Unavailable {
                        error
                    } else {
                        Failure::ScopeChanged
                    }
                })?;
                if approved != current {
                    return Err(Failure::ScopeChanged);
                }
                let record = Self::registered_project(
                    ProjectConfigurationInput {
                        workspace_root_id: draft.workspace_id.clone(),
                        name: draft.name.clone(),
                        path: approved.view.canonical_folder.clone(),
                    },
                    &approved.path,
                )
                .map_err(|_| Failure::InvalidInput)?;
                match self
                    .repository
                    .register_atlas_project(&record, &approved.workspace)
                {
                    Ok(Some(RegistrationConflict::Duplicate)) => return Err(Failure::Duplicate),
                    Ok(Some(RegistrationConflict::WorkspaceChanged)) => {
                        return Err(Failure::ScopeChanged)
                    }
                    Err(_) => return Ok(Outcome::Unknown),
                    Ok(None) => {}
                }
                // Independent readback after commit; never infer success or retry on a mismatch.
                let Ok(Some(readback)) = self.repository.get_project(&record.id) else {
                    return Ok(Outcome::Unknown);
                };
                if readback != record
                    || self.registration_target(draft).ok().as_ref() != Some(&approved)
                {
                    return Ok(Outcome::Unknown);
                }
                let visible = indexed_project_dto(readback);
                Ok(Outcome::Registered {
                    target: approved.view,
                    project: ProjectSummary {
                        id: visible.id,
                        name: visible.name,
                        status: visible.status,
                        labels: visible.labels,
                        favorite: visible.favorite,
                    },
                })
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::{
        atlas_protocol::{ReadRequest, Readout},
        domain::ApiResult,
        integration::WorkspaceRootInput,
    };
    use serde_json::json;
    use tempfile::tempdir;

    fn root(state: &AppState, path: &Path, name: &str, enabled: bool) -> String {
        let input: WorkspaceRootInput = serde_json::from_value(json!({
            "name":name, "path":path, "type":"private", "platform":"linux",
            "scanDepth":2, "followSymlinks":false, "excludePatterns":[], "enabled":enabled
        }))
        .unwrap();
        let ApiResult::Success { data, .. } = state.create_workspace_root(input) else {
            panic!("workspace fixture failed");
        };
        data.id
    }

    #[tokio::test]
    async fn registration_is_scoped_expiring_single_use_and_read_back() {
        let temp = tempdir().unwrap();
        let base = temp.path().join("workspace");
        let outside = temp.path().join("outside");
        let disabled = temp.path().join("disabled");
        let offline = temp.path().join("offline");
        let folder = base.join("nested/project");
        fs::create_dir_all(&folder).unwrap();
        for path in [&outside, &disabled, &offline] {
            fs::create_dir(path).unwrap();
        }
        fs::write(folder.join("unchanged.txt"), "original").unwrap();
        std::os::unix::fs::symlink(&outside, base.join("escape")).unwrap();
        std::os::unix::fs::symlink(&folder, base.join("alias")).unwrap();
        let state = AppState::open_atlas(temp.path().join("atlas")).unwrap();
        let workspace = root(&state, &base, "Enabled", true);
        let nested = root(&state, &base.join("nested"), "Nested", true);
        let disabled_id = root(&state, &disabled, "Disabled", false);
        let offline_id = root(&state, &offline, "Offline", true);
        fs::remove_dir(&offline).unwrap();
        let register = |request| state.atlas_registration(request);
        let Outcome::Workspaces(list) = register(RegistrationRequest::Workspaces {}).unwrap()
        else {
            panic!("expected workspaces");
        };
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|root| root.id == workspace));
        assert!(list.iter().any(|root| root.id == nested));
        let draft = |workspace_id: &str, relative_folder: &str| RegistrationDraft {
            workspace_id: workspace_id.into(),
            name: "Existing project".into(),
            relative_folder: relative_folder.into(),
        };
        let prepare = |workspace_id: &str, path: &str| {
            register(RegistrationRequest::Prepare {
                draft: draft(workspace_id, path),
            })
        };
        let id = |result: RegistrationResult| match result.unwrap() {
            Outcome::Prepared { review_id, .. } => review_id,
            _ => panic!("expected registration review"),
        };
        let confirm = |review_id| register(RegistrationRequest::Confirm { review_id });
        assert_eq!(
            prepare(&disabled_id, "project"),
            Err(Failure::WorkspaceUnavailable)
        );
        assert_eq!(
            prepare(&offline_id, "project"),
            Err(Failure::WorkspaceUnavailable)
        );
        assert_eq!(
            prepare(&workspace, "missing"),
            Err(Failure::FolderUnavailable)
        );
        assert_eq!(
            prepare(&workspace, "../outside"),
            Err(Failure::InvalidFolder)
        );
        assert_eq!(
            prepare(&workspace, "escape"),
            Err(Failure::OutsideWorkspace)
        );
        let discarded = id(prepare(&workspace, "nested/project"));
        register(RegistrationRequest::Discard {
            review_id: discarded.clone(),
        })
        .unwrap();
        assert_eq!(confirm(discarded), Err(Failure::ReviewExpired));
        let expired = id(prepare(&workspace, "nested/project"));
        state
            .registration_reviews
            .0
            .lock()
            .unwrap()
            .get_mut(&Uuid::parse_str(&expired).unwrap())
            .unwrap()
            .0 = Instant::now() - TTL;
        assert_eq!(confirm(expired), Err(Failure::ReviewExpired));
        let stale = id(prepare(&workspace, "nested/project"));
        let hold = base.join("held");
        fs::rename(&folder, &hold).unwrap();
        fs::create_dir(&folder).unwrap();
        assert_eq!(confirm(stale), Err(Failure::ScopeChanged));
        fs::remove_dir(&folder).unwrap();
        fs::rename(hold, &folder).unwrap();
        assert!(
            matches!(state.atlas_read(ReadRequest::Projects { page: 1 }).await, Ok(Readout::Projects(page)) if page.total == 0)
        );

        // Separate approvals in overlapping registered workspaces may point to the
        // same canonical folder, but the guarded insert only commits once.
        let first = id(prepare(&workspace, "alias"));
        let second = id(prepare(&nested, "project"));
        let Outcome::Registered { project, target } = confirm(first.clone()).unwrap() else {
            panic!("expected persisted readback");
        };
        assert_eq!(target.canonical_folder, folder.to_str().unwrap());
        assert_eq!(confirm(first), Err(Failure::ReviewExpired));
        assert_eq!(confirm(second), Err(Failure::Duplicate));
        assert_eq!(prepare(&nested, "project"), Err(Failure::Duplicate));
        assert!(
            matches!(state.atlas_read(ReadRequest::ProjectDetail { project_id: project.id }).await,
            Ok(Readout::ProjectDetail(detail)) if detail.project.name == "Existing project")
        );
        assert_eq!(
            fs::read_to_string(folder.join("unchanged.txt")).unwrap(),
            "original"
        );
        assert!(!folder.join(".git").exists());
    }

    #[test]
    fn regular_host_cannot_register_through_candidate_command() {
        let temp = tempdir().unwrap();
        let normal = AppState::open(temp.path().join("stable"), temp.path().join("home")).unwrap();
        assert_eq!(
            normal.atlas_registration(RegistrationRequest::Workspaces {}),
            Err(Failure::Unavailable)
        );
    }
}

#[cfg(feature = "atlas-candidate")]
#[tauri::command]
pub(crate) async fn atlas_registration(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    request: RegistrationRequest,
) -> Result<RegistrationResult, ()> {
    if window.label() != "atlas" {
        return Err(());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.atlas_registration(request))
        .await
        .map_err(|_| ())
}
