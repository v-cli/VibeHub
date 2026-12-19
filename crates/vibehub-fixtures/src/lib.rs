//! Deterministic in-memory Atlas adapters; no IPC, system clock, files, or network.
mod handoff;
mod metadata;
mod registration;
pub use handoff::SimHandoff;
use vibehub_protocol::*;

const PROJECTS: [(&str, &str); 9] = [
    ("lumen", "Lumen"),
    ("orbit", "Orbit"),
    ("quartz", "Quartz"),
    ("ember", "Ember"),
    ("nova", "Nova · unknown copy"),
    ("pearl", "Pearl · zero copy"),
    ("lumen-exclude", "Lumen · exclusion exercise"),
    ("unpaired", "Unpaired project"),
    ("offline", "Offline project"),
];

fn summary(id: &str, name: &str) -> ProjectSummary {
    ProjectSummary {
        id: id.into(),
        name: name.into(),
        labels: vec![],
        favorite: id == "lumen",
        status: "ready".into(),
    }
}

fn project_page(
    page: u32,
    search: &str,
    registered: &[ProjectSummary],
    metadata: Option<&metadata::SimMetadata>,
    hidden: bool,
) -> Result<ProjectPage, ReadFailure> {
    if page == 0 || search.len() > 256 || search.chars().any(char::is_control) {
        return Err(ReadFailure::InvalidArgument);
    }
    let needle = search.trim().to_lowercase();
    let all: Vec<_> = PROJECTS
        .iter()
        .map(|(id, name)| summary(id, name))
        .chain(registered.iter().cloned())
        .filter(|project| metadata.is_some_and(|meta| meta.hidden(&project.id)) == hidden)
        .map(|project| apply_metadata(project, metadata))
        .filter(|project| project.name.to_lowercase().contains(&needle))
        .collect();
    Ok(ProjectPage {
        page,
        total: all.len() as u64,
        items: all
            .into_iter()
            .skip(((u64::from(page) - 1) * PROJECT_PAGE_SIZE).min(usize::MAX as u64) as usize)
            .take(PROJECT_PAGE_SIZE as usize)
            .collect(),
    })
}

fn project_pairs(project_id: &str) -> Vec<PairSummary> {
    if project_id == "unpaired" {
        return vec![];
    }
    let mut items = vec![PairSummary {
        id: format!("{project_id}-pair"),
        name: "Local Pair".into(),
        private_root: metadata::fixture_path(project_id),
        git_root: format!("/simulation/git/{project_id}"),
        profile_id: "fixture-vr-profile".into(),
    }];
    if project_id == "lumen" {
        items.push(PairSummary {
            id: "lumen-alt-pair".into(),
            name: "Alternate local Pair".into(),
            private_root: metadata::fixture_path(project_id),
            git_root: "/simulation/git/lumen-alternate".into(),
            profile_id: "fixture-vr-profile".into(),
        });
    }
    items
}

fn matched_pair(scope: &HandoffScope) -> bool {
    project_pairs(&scope.project_id)
        .iter()
        .any(|item| item.id == scope.pair_id)
}

fn apply_metadata(
    project: ProjectSummary,
    metadata: Option<&metadata::SimMetadata>,
) -> ProjectSummary {
    match metadata {
        Some(metadata) => metadata.summary(project),
        None => project,
    }
}

fn directory_fixture(kind: DirectoryKind) -> Directory {
    use DirectoryKind::*;
    let sample = match kind {
        Accounts => vec![
            (
                "work",
                "Service accounts",
                "Work",
                "Offline account record",
                "Login",
                "lumen-work",
            ),
            (
                "lumen-author",
                "Git authors",
                "Lumen author",
                "Registered identity",
                "Author",
                "Lumen Team",
            ),
        ],
        Tools => vec![
            (
                "vr",
                "v-cli",
                "VibeRemote",
                "Available in sample",
                "Capabilities",
                "Pair list, handoff preview",
            ),
            (
                "git",
                "Third-party CLI",
                "Git",
                "Available in sample",
                "Version",
                "2.x (sample)",
            ),
            (
                "vc",
                "v-cli",
                "VibeCommand",
                "Available in sample",
                "Capabilities",
                "Offline assessment (sample)",
            ),
            (
                "agent",
                "Agent CLI",
                "Example agent",
                "Not connected",
                "Capabilities",
                "None recorded",
            ),
        ],
        Workspaces => vec![(
            "workspace",
            "Workspace roots",
            "Sample workspace",
            "Enabled",
            "Type",
            "Private",
        )],
        Tasks => vec![(
            "task-1",
            "Local tasks",
            "Sample project scan",
            "Succeeded",
            "Source",
            "Simulation",
        )],
        Automation => vec![(
            "automation-1",
            "Automation definitions",
            "Sample workspace check",
            "Disabled",
            "Steps",
            "1",
        )],
    };
    Directory {
        kind,
        rows: sample
            .into_iter()
            .map(|(id, group, label, summary, name, value)| DirectoryRow {
                id: id.into(),
                group: group.into(),
                label: label.into(),
                summary: summary.into(),
                facts: vec![(name.into(), value.into())],
            })
            .collect(),
        notices: vec!["Simulation samples · no desktop data or actions".into()],
    }
}

pub fn read(request: ReadRequest) -> ReadResult {
    read_with_registered(request, &[], None)
}

fn read_with_registered(
    request: ReadRequest,
    registered: &[ProjectSummary],
    metadata: Option<&metadata::SimMetadata>,
) -> ReadResult {
    let scope = match &request {
        ReadRequest::ProjectDetail { project_id }
        | ReadRequest::SnapshotStatus { project_id }
        | ReadRequest::Pairs { project_id }
        | ReadRequest::HubPairs { project_id }
        | ReadRequest::HubUnlinkPreview { project_id, .. }
        | ReadRequest::HandoffPreview { project_id, .. } => Some(project_id),
        _ => None,
    };
    if scope.is_some_and(|id| metadata.is_some_and(|meta| meta.hidden(id))) {
        return Err(ReadFailure::NotFound);
    }
    Ok(match request {
        ReadRequest::Directory { directory } => Readout::Directory(directory_fixture(directory)),
        ReadRequest::SnapshotStatus { project_id } => {
            if project_id == "offline" {
                return Err(ReadFailure::Unavailable);
            }
            if !registered.iter().any(|project| project.id == project_id)
                && !PROJECTS.iter().any(|(id, _)| *id == project_id)
            {
                return Err(ReadFailure::NotFound);
            }
            let state = match project_id.as_str() {
                "lumen" => SnapshotState::Ready {
                    present: 2,
                    missing: 1,
                    unavailable: 0,
                    invalid_reference: 0,
                },
                "ember" => SnapshotState::IndexMissing,
                _ => SnapshotState::NotInitialized,
            };
            Readout::SnapshotStatus(SnapshotCatalogStatus { project_id, state })
        }
        ReadRequest::Projects { page } => {
            Readout::Projects(project_page(page, "", registered, metadata, false)?)
        }
        ReadRequest::ProjectCatalog {
            page,
            search,
            hidden,
        } => Readout::ProjectCatalog(ProjectCatalog {
            projects: project_page(page, &search, registered, metadata, hidden)?,
            search,
            hidden,
        }),
        ReadRequest::ProjectDetail { project_id } => {
            let mut project = match registered.iter().find(|project| project.id == project_id) {
                Some(project) => project.clone(),
                None => summary(&project_id, project_name(&project_id)?),
            };
            let root = if project_id == "offline"
                && !metadata.is_some_and(|meta| meta.relocated(&project_id))
            {
                project.status = "missing".into();
                ProjectRoot::Unavailable
            } else {
                ProjectRoot::Available
            };
            Readout::ProjectDetail(ProjectDetail {
                project: apply_metadata(project, metadata),
                root,
                registered_path: metadata
                    .and_then(|meta| meta.location(&project_id))
                    .map_or_else(
                        || metadata::fixture_path(&project_id),
                        |location| location.folder.clone(),
                    ),
            })
        }
        ReadRequest::Pairs { project_id } => {
            if registered.iter().any(|project| project.id == project_id) {
                return Ok(Readout::Pairs(PairPage {
                    project_id,
                    items: vec![],
                    unavailable_roots: 0,
                }));
            }
            project_name(&project_id)?;
            if project_id == "offline" && !metadata.is_some_and(|meta| meta.relocated(&project_id))
            {
                return Err(ReadFailure::Unavailable);
            }
            Readout::Pairs(PairPage {
                items: project_pairs(&project_id),
                project_id,
                unavailable_roots: 0,
            })
        }
        ReadRequest::HubPairs { project_id } => {
            let items = hub_fixture_pairs(&project_id, registered, metadata)?;
            Readout::HubPairs(HubPairPage {
                project_id,
                items,
                truncated: false,
            })
        }
        ReadRequest::HubUnlinkPreview {
            project_id,
            hub_pair_id,
        } => {
            let pair = hub_fixture_pairs(&project_id, registered, metadata)?
                .into_iter()
                .find(|pair| pair.id == hub_pair_id)
                .ok_or(ReadFailure::NotFound)?;
            let manifest = SimHandoff::hub_manifest(&hub_pair_id);
            Readout::HubUnlinkPreview(HubUnlinkImpact {
                project_id,
                pair,
                manifest_present: manifest.is_some(),
                manifest_entries: manifest.unwrap_or_default(),
                other_profile_references: 1,
            })
        }
        request @ (ReadRequest::HubProfiles { .. } | ReadRequest::HubProfileImpact { .. }) => {
            return SimHandoff::default().read(request);
        }
        ReadRequest::HandoffPreview {
            project_id,
            pair_id,
        } => {
            let name = project_name(&project_id)?;
            if !project_pairs(&project_id)
                .iter()
                .any(|item| item.id == pair_id)
            {
                return Err(ReadFailure::NotFound);
            }
            let mut preview = PlanView {
                plan_id: format!("fixture-{project_id}"),
                private_root: format!("Private/{name}"),
                git_root: format!("Git/{name}"),
                branch: Some("main".into()),
                operations: vec![],
                conflicts: vec![],
                deferred: vec![],
            };
            match project_id.as_str() {
                "quartz" => return Err(ReadFailure::CapabilityUnavailable),
                "ember" => return Err(ReadFailure::Unavailable),
                "pearl" => {}
                "orbit" => preview.conflicts.push(Issue {
                    path: "src/theme.css".into(),
                    reason: "both copies changed".into(),
                }),
                _ => {
                    for path in ["src/theme.css", "docs/usage.md"] {
                        preview.operations.push(Operation {
                            path: path.into(),
                            before: None,
                            after: FileInfo {
                                size: 32,
                                mode: 0o644,
                            },
                        });
                    }
                }
            }
            Readout::HandoffPreview(HandoffPreview {
                project_id,
                pair_id,
                preview,
            })
        }
    })
}

fn hub_fixture_pairs(
    id: &str,
    registered: &[ProjectSummary],
    metadata: Option<&metadata::SimMetadata>,
) -> Result<Vec<HubPairSummary>, ReadFailure> {
    if !registered.iter().any(|entry| entry.id == id) {
        project_name(id)?;
    }
    let endpoint = |key: &str| {
        if metadata.is_some_and(|meta| meta.hidden(key)) {
            return None;
        }
        let name = project_name(key).ok()?;
        Some(apply_metadata(summary(key, name), metadata).name)
    };
    Ok([
        ("lumen", "orbit", "hub-fixture-lumen", "Hub Lumen link"),
        ("quartz", "ember", "hub-fixture-quartz", "Hub Quartz link"),
    ]
    .into_iter()
    .filter(|(source, target, _, _)| id == *source || id == *target)
    .map(|(source, target, id, name)| HubPairSummary {
        id: id.into(),
        name: name.into(),
        private_project: endpoint(source),
        git_project: endpoint(target),
        profile: "Hub shared fixture Profile".into(),
    })
    .collect())
}

fn project_name(id: &str) -> Result<&'static str, ReadFailure> {
    PROJECTS
        .iter()
        .find_map(|&(key, name)| (key == id).then_some(name))
        .ok_or(ReadFailure::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_preview_tracks_fixture_catalog_writes_and_redacts_hidden_pairs() {
        let mut sim = SimHandoff::default();
        let read_impact = |sim: &SimHandoff, id: &str| match sim
            .read(ReadRequest::HubProfileImpact {
                profile_id: id.into(),
                page: 1,
            })
            .unwrap()
        {
            Readout::HubProfileImpact(impact) => impact,
            _ => panic!("expected Hub Profile impact"),
        };
        let shared = read_impact(&sim, "hub-shared-fixture");
        assert_eq!(shared.references.visible_with_manifest, 1);
        assert_eq!(shared.references.visible_without_manifest, 1);
        assert_eq!(
            read_impact(&sim, "hub-unused-fixture").references.visible(),
            0
        );

        let draft = HubCreateDraft {
            project_id: "lumen".into(),
            peer_id: "ember".into(),
            name: "New link".into(),
            source_subpath: String::new(),
            profile_id: "hub-unused-fixture".into(),
            identity_id: None,
            auto_snapshot: false,
        };
        let HubCreateOutcome::Prepared { review_id, .. } = sim
            .hub_create(HubCreateRequest::Prepare { draft }, 0)
            .unwrap()
        else {
            panic!("missing review")
        };
        assert!(matches!(
            sim.hub_create(
                HubCreateRequest::Confirm {
                    project_id: "lumen".into(),
                    review_id
                },
                1
            ),
            Ok(HubCreateOutcome::Verified { .. })
        ));
        assert_eq!(
            read_impact(&sim, "hub-unused-fixture")
                .references
                .visible_without_manifest,
            1
        );
        assert_eq!(read_impact(&sim, "hub-shared-fixture"), shared);

        let MetadataOutcome::VisibilityPrepared { review_id, .. } = sim
            .metadata(
                MetadataRequest::PrepareVisibility {
                    project_id: "lumen".into(),
                    hidden: true,
                },
                2,
            )
            .unwrap()
        else {
            panic!("missing visibility review")
        };
        sim.metadata(
            MetadataRequest::Confirm {
                project_id: "lumen".into(),
                review_id,
            },
            3,
        )
        .unwrap();
        let shared = read_impact(&sim, "hub-shared-fixture");
        assert_eq!(shared.references.restricted_with_manifest, 1);
        assert!(
            shared
                .items
                .iter()
                .all(|row| row.hub_pair_id != "hub-fixture-lumen")
        );
        let unused = read_impact(&sim, "hub-unused-fixture");
        assert_eq!(unused.references.restricted_without_manifest, 1);
        assert!(unused.items.is_empty());
    }

    #[test]
    fn deterministic_outcomes_and_wrong_target_rejected() {
        let request = |project: &str, pair: &str| ReadRequest::HandoffPreview {
            project_id: project.into(),
            pair_id: pair.into(),
        };
        let lumen = request("lumen", "lumen-pair");
        assert_eq!(read(lumen.clone()), read(lumen.clone()));
        assert!(lumen.accepts(&read(lumen.clone()).unwrap()));
        assert_eq!(
            read(request("lumen", "orbit-pair")),
            Err(ReadFailure::NotFound)
        );
        assert_eq!(
            read(request("quartz", "quartz-pair")),
            Err(ReadFailure::CapabilityUnavailable)
        );
        assert_eq!(
            read(request("ember", "ember-pair")),
            Err(ReadFailure::Unavailable)
        );
    }
}
