use super::{AppState, IndexedProject, ProjectListQuery};
use crate::{
    atlas_protocol::{
        HandoffPreview, PairPage, PairSummary, ProjectCatalog, ProjectDetail, ProjectPage,
        ProjectRoot, ProjectSummary, ReadFailure, ReadRequest, ReadResult, Readout,
        SnapshotCatalogStatus, SnapshotState, PROJECT_PAGE_SIZE,
    },
    domain::ApiResult,
    error::{ApiError, ErrorCode},
    repositories::ProjectRepository,
};

pub(super) fn public_failure(error: ApiError) -> ReadFailure {
    // Do not forward backend diagnostics, paths, or raw CLI output to the UI.
    if error
        .details
        .as_ref()
        .and_then(|details| details.get("vrBaselineReviewRequired"))
        == Some(&serde_json::Value::Bool(true))
    {
        return ReadFailure::BaselineReviewRequired;
    }
    match error.code {
        ErrorCode::InvalidArgument => ReadFailure::InvalidArgument,
        ErrorCode::NotFound => ReadFailure::NotFound,
        ErrorCode::DependencyMissing | ErrorCode::ProtocolMismatch | ErrorCode::SecurityBlocked => {
            ReadFailure::CapabilityUnavailable
        }
        ErrorCode::Conflict => ReadFailure::ScopeChanged,
        ErrorCode::MalformedOutput | ErrorCode::OutputLimitExceeded => ReadFailure::InvalidResponse,
        _ => ReadFailure::Unavailable,
    }
}

fn summary(project: IndexedProject) -> ProjectSummary {
    ProjectSummary {
        id: project.id,
        name: project.name,
        labels: project.labels,
        favorite: project.favorite,
        status: project.status,
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
}

impl AppState {
    fn atlas_project_page(
        &self,
        page: u32,
        search: Option<String>,
        hidden: bool,
    ) -> Result<ProjectPage, ReadFailure> {
        if page == 0
            || search
                .as_ref()
                .is_some_and(|s| s.len() > 256 || s.chars().any(char::is_control))
        {
            return Err(ReadFailure::InvalidArgument);
        }
        match self.list_projects(ProjectListQuery {
            search,
            workspace_root_id: None,
            kind: None,
            label: None,
            favorite: None,
            hidden: Some(hidden),
            status: None,
            sort: None,
            descending: None,
            page: u64::from(page),
            page_size: PROJECT_PAGE_SIZE,
        }) {
            ApiResult::Success { data, .. } => Ok(ProjectPage {
                items: data.items.into_iter().map(summary).collect(),
                page,
                total: data.total,
            }),
            ApiResult::Failure { error, .. } => Err(public_failure(error)),
        }
    }

    pub async fn atlas_read(&self, request: ReadRequest) -> ReadResult {
        Ok(match request {
            ReadRequest::Directory { directory } => {
                Readout::Directory(self.atlas_directory(directory).await?)
            }
            ReadRequest::SnapshotStatus { project_id } => {
                use crate::services::snapshot_catalog::CatalogDiagnosis::*;
                if !valid_id(&project_id) {
                    return Err(ReadFailure::InvalidArgument);
                }
                let root = self
                    .relay_project_root(&project_id)
                    .map_err(public_failure)?;
                let read_project = || {
                    self.repository
                        .get_project(&project_id)
                        .map_err(|_| ReadFailure::Unavailable)
                };
                let project = read_project()?
                    .filter(|project| !project.hidden && !project.missing)
                    .ok_or(ReadFailure::NotFound)?;
                if std::fs::canonicalize(&project.path).ok().as_deref() != Some(root.as_path()) {
                    return Err(ReadFailure::ScopeChanged);
                }
                let diagnosis = crate::services::snapshot_catalog::diagnose(&project);
                if read_project()?.as_ref() != Some(&project)
                    || self
                        .relay_project_root(&project_id)
                        .map_err(public_failure)?
                        != root
                {
                    return Err(ReadFailure::ScopeChanged);
                }
                let state = match diagnosis {
                    NotInitialized => SnapshotState::NotInitialized,
                    ConfigurationError { .. } => SnapshotState::ConfigurationError,
                    StoreMissing => SnapshotState::StoreMissing,
                    StoreUnavailable => SnapshotState::StoreUnavailable,
                    IndexMissing => SnapshotState::IndexMissing,
                    IndexUnavailable => SnapshotState::IndexUnavailable,
                    IndexInvalid { .. } => SnapshotState::IndexInvalid,
                    Ready {
                        present,
                        missing,
                        unavailable,
                        invalid_reference,
                    } => SnapshotState::Ready {
                        present,
                        missing,
                        unavailable,
                        invalid_reference,
                    },
                };
                Readout::SnapshotStatus(SnapshotCatalogStatus { project_id, state })
            }
            ReadRequest::Projects { page } => {
                Readout::Projects(self.atlas_project_page(page, None, false)?)
            }
            ReadRequest::ProjectCatalog {
                page,
                search,
                hidden,
            } => {
                let projects = self.atlas_project_page(page, Some(search.clone()), hidden)?;
                Readout::ProjectCatalog(ProjectCatalog {
                    search,
                    projects,
                    hidden,
                })
            }
            ReadRequest::ProjectDetail { project_id } => {
                if !valid_id(&project_id) {
                    return Err(ReadFailure::InvalidArgument);
                }
                let project = match self.get_project(&project_id) {
                    ApiResult::Success { data, .. } if !data.hidden => data,
                    ApiResult::Success { .. } => return Err(ReadFailure::NotFound),
                    ApiResult::Failure { error, .. } => return Err(public_failure(error)),
                };
                let root = match self.relay_project_root(&project_id) {
                    Ok(_) => ProjectRoot::Available,
                    Err(error)
                        if matches!(error.code, ErrorCode::IoError | ErrorCode::NotFound) =>
                    {
                        ProjectRoot::Unavailable
                    }
                    Err(error) => return Err(public_failure(error)),
                };
                Readout::ProjectDetail(ProjectDetail {
                    registered_path: project.path.clone(),
                    project: summary(project),
                    root,
                })
            }
            ReadRequest::Pairs { project_id } => {
                let matches = self
                    .relay_matches(&project_id)
                    .await
                    .map_err(public_failure)?;
                Readout::Pairs(PairPage {
                    project_id,
                    items: matches
                        .pairs
                        .into_iter()
                        .map(|p| PairSummary {
                            id: p.id,
                            name: p.name,
                            private_root: p.private_root,
                            git_root: p.git_root,
                            profile_id: p.profile_id,
                        })
                        .collect(),
                    unavailable_roots: matches.unavailable_roots,
                })
            }
            ReadRequest::HubPairs { project_id } => {
                if !valid_id(&project_id) {
                    return Err(ReadFailure::InvalidArgument);
                }
                Readout::HubPairs(
                    self.repository
                        .atlas_hub_pairs(&project_id)
                        .map_err(|_| ReadFailure::Unavailable)?
                        .ok_or(ReadFailure::NotFound)?,
                )
            }
            ReadRequest::HubUnlinkPreview {
                project_id,
                hub_pair_id,
            } => {
                if !valid_id(&project_id) || !valid_id(&hub_pair_id) {
                    return Err(ReadFailure::InvalidArgument);
                }
                Readout::HubUnlinkPreview(
                    self.repository
                        .atlas_hub_unlink_impact(&project_id, &hub_pair_id)
                        .map_err(|_| ReadFailure::Unavailable)?
                        .ok_or(ReadFailure::NotFound)?,
                )
            }
            ReadRequest::HubProfiles { page, search } => {
                if page == 0 || search.len() > 256 || search.chars().any(char::is_control) {
                    return Err(ReadFailure::InvalidArgument);
                }
                Readout::HubProfiles(
                    self.repository
                        .atlas_hub_profiles(page, &search)
                        .map_err(|_| ReadFailure::Unavailable)?,
                )
            }
            ReadRequest::HubProfileImpact { profile_id, page } => {
                if !valid_id(&profile_id) || page == 0 {
                    return Err(ReadFailure::InvalidArgument);
                }
                Readout::HubProfileImpact(
                    self.repository
                        .atlas_hub_profile_impact(&profile_id, page)
                        .map_err(|_| ReadFailure::Unavailable)?
                        .ok_or(ReadFailure::NotFound)?,
                )
            }
            ReadRequest::HandoffPreview {
                project_id,
                pair_id,
            } => {
                let preview = self
                    .preview_atlas_handoff(&project_id, &pair_id)
                    .await
                    .map_err(public_failure)?;
                Readout::HandoffPreview(HandoffPreview {
                    project_id,
                    pair_id,
                    preview,
                })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repositories::{PairingRepository, SyncProfile};

    #[tokio::test]
    async fn shared_profile_reads_require_valid_pages_and_only_resolve_hub_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::open_atlas(tmp.path().join("atlas")).unwrap();
        state
            .repository
            .create_sync_profile(&SyncProfile::mvp("hub", "Profile", "2026-12-19T00:00:00Z"))
            .unwrap();
        for request in [
            ReadRequest::HubProfiles {
                page: 0,
                search: String::new(),
            },
            ReadRequest::HubProfiles {
                page: 1,
                search: "\n".into(),
            },
            ReadRequest::HubProfileImpact {
                page: 0,
                profile_id: "hub".into(),
            },
            ReadRequest::HubProfileImpact {
                page: 1,
                profile_id: String::new(),
            },
        ] {
            assert_eq!(
                state.atlas_read(request).await,
                Err(ReadFailure::InvalidArgument)
            );
        }
        assert_eq!(
            state
                .atlas_read(ReadRequest::HubProfileImpact {
                    page: 1,
                    profile_id: "vr-profile".into()
                })
                .await,
            Err(ReadFailure::NotFound)
        );
        assert!(
            matches!(state.atlas_read(ReadRequest::HubProfileImpact { page: 1, profile_id: "hub".into() }).await,
            Ok(Readout::HubProfileImpact(view)) if view.profile.id == "hub" && view.items.is_empty())
        );
    }
}

#[cfg(feature = "atlas-candidate")]
#[tauri::command]
pub(crate) async fn atlas_read(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    request: ReadRequest,
) -> Result<ReadResult, ()> {
    if window.label() != "atlas" {
        return Err(());
    }
    // Application failures are serialized as data; rejection is a transport failure.
    Ok(state.atlas_read(request).await)
}
