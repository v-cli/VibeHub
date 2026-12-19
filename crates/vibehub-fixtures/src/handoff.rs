use std::collections::{HashMap, HashSet};
use vibehub_protocol::*;

const TTL_MS: u64 = 300_000;

fn hub_profile_offset(page: u32) -> usize {
    (u64::from(page.saturating_sub(1)) * u64::from(HUB_PROFILE_PAGE_SIZE)).min(usize::MAX as u64)
        as usize
}

const HUB_LINKS: [(&str, &str, &str, &str); 2] = [
    ("lumen", "orbit", "hub-fixture-lumen", "Hub Lumen link"),
    ("quartz", "ember", "hub-fixture-quartz", "Hub Quartz link"),
];

struct Review {
    id: String,
    opened: u64,
}
impl Review {
    fn accepts(&self, id: &str, now: u64) -> bool {
        self.id == id && now.saturating_sub(self.opened) < TTL_MS
    }
}

#[derive(Default)]
struct Session {
    approval: Option<Review>,
    pending: Option<PendingHandoff>,
    final_review: Option<Review>,
    exclude_review: Option<(Review, ExcludeProfile)>,
    profile: Option<ExcludeProfile>,
    approved_copies: usize,
}

#[derive(Default)]
pub struct SimHandoff {
    serial: u64,
    sessions: HashMap<HandoffScope, Session>,
    registration: super::registration::SimRegistration,
    metadata: super::metadata::SimMetadata,
    hub_reviews: HashMap<String, (Review, HubUnlinkImpact)>,
    unlinked_hub_pairs: HashSet<String>,
    created_hub_pairs: HashMap<String, HubCreateReview>,
    hub_create_reviews: HashMap<String, (Review, HubCreateReview)>,
    hub_edit_reviews: HashMap<String, (Review, HubEditCurrent, HubCreateReview)>,
    hub_edit_revisions: HashMap<String, u64>,
    profile_reviews: HashMap<String, (Review, HubProfileDraft)>,
    created_profiles: Vec<HubProfileSummary>,
}

impl SimHandoff {
    pub fn register(&mut self, request: RegistrationRequest, now_ms: u64) -> RegistrationResult {
        self.registration.dispatch(request, now_ms)
    }

    pub fn metadata(&mut self, request: MetadataRequest, now_ms: u64) -> MetadataResult {
        let id = request.project_id();
        let project = self
            .registration
            .projects()
            .find(|project| project.id == id)
            .cloned()
            .or_else(|| {
                super::project_name(id)
                    .ok()
                    .map(|name| super::summary(id, name))
            })
            .ok_or(MetadataFailure::NotFound)?;
        let id = project.id.clone();
        let was_hidden = self.metadata.hidden(&id);
        let was_relocated = self.metadata.relocated(&id);
        let pending = self
            .sessions
            .iter()
            .any(|(scope, session)| scope.project_id == id && session.pending.is_some());
        let location = self.registration.location(&id);
        let result = self
            .metadata
            .dispatch(request, project, location, pending, now_ms);
        if (!was_hidden && self.metadata.hidden(&id))
            || was_relocated != self.metadata.relocated(&id)
        {
            for (scope, session) in &mut self.sessions {
                if scope.project_id == id {
                    session.approval = None;
                    session.final_review = None;
                    session.exclude_review = None;
                }
            }
        }
        result
    }

    pub fn read(&self, request: ReadRequest) -> ReadResult {
        match &request {
            ReadRequest::HubProfiles { page, search } => return self.hub_profiles(*page, search),
            ReadRequest::HubProfileImpact { profile_id, page } => {
                return self.hub_profile_impact(profile_id, *page);
            }
            _ => {}
        }
        let registered: Vec<_> = self.registration.projects().cloned().collect();
        if let ReadRequest::HubUnlinkPreview {
            project_id,
            hub_pair_id,
        } = &request
            && let Some(review) = self.created_hub_pairs.get(hub_pair_id)
        {
            if self.unlinked_hub_pairs.contains(hub_pair_id)
                || self.metadata.hidden(project_id)
                || (review.private.id != *project_id && review.git.id != *project_id)
            {
                return Err(ReadFailure::NotFound);
            }
            let pair = self.hub_created_summary(hub_pair_id, review);
            let manifest = Self::hub_manifest(hub_pair_id);
            return Ok(Readout::HubUnlinkPreview(HubUnlinkImpact {
                project_id: project_id.clone(),
                pair,
                manifest_present: manifest.is_some(),
                manifest_entries: manifest.unwrap_or_default(),
                other_profile_references: self.hub_profile_references(hub_pair_id),
            }));
        }
        let mut result = super::read_with_registered(request, &registered, Some(&self.metadata))?;
        if let Readout::ProjectDetail(detail) = &mut result
            && self.metadata.location(&detail.project.id).is_none()
            && let Some(location) = self.registration.location(&detail.project.id)
        {
            detail.registered_path = location.folder;
        }
        if let Readout::Pairs(pairs) = &mut result
            && self.metadata.relocated(&pairs.project_id)
        {
            pairs.items.clear();
        }
        if let Readout::HandoffPreview(preview) = &mut result {
            if self.metadata.relocated(&preview.project_id) {
                return Err(ReadFailure::NotFound);
            }
            let profile = self
                .sessions
                .get(&HandoffScope {
                    project_id: preview.project_id.clone(),
                    pair_id: preview.pair_id.clone(),
                })
                .and_then(|session| session.profile.as_ref());
            apply_fixture_rules(preview, profile);
        }
        match &mut result {
            Readout::HubPairs(page) => {
                page.items.retain(|pair| {
                    !self.unlinked_hub_pairs.contains(&pair.id)
                        && !self.created_hub_pairs.contains_key(&pair.id)
                });
                page.items.extend(
                    self.created_hub_pairs
                        .iter()
                        .filter(|(id, review)| {
                            !self.unlinked_hub_pairs.contains(*id)
                                && (review.private.id == page.project_id
                                    || review.git.id == page.project_id)
                        })
                        .map(|(id, review)| self.hub_created_summary(id, review)),
                );
                page.items
                    .sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
                page.truncated = page.items.len() > HUB_PAIR_LIMIT;
                page.items.truncate(HUB_PAIR_LIMIT);
            }
            Readout::HubUnlinkPreview(impact) => {
                if self.unlinked_hub_pairs.contains(&impact.pair.id) {
                    return Err(ReadFailure::NotFound);
                }
                impact.other_profile_references = self.hub_profile_references(&impact.pair.id);
            }
            _ => {}
        }
        Ok(result)
    }

    fn hub_fixture_profiles() -> [HubProfileSummary; 2] {
        [
            HubProfileSummary {
                id: "hub-shared-fixture".into(),
                name: "Hub shared fixture Profile".into(),
                version: 1,
                delete_policy: "never".into(),
            },
            HubProfileSummary {
                id: "hub-unused-fixture".into(),
                name: "Unused Hub fixture Profile".into(),
                version: 2,
                delete_policy: "never".into(),
            },
        ]
    }

    fn all_hub_profiles(&self) -> impl Iterator<Item = HubProfileSummary> + '_ {
        Self::hub_fixture_profiles()
            .into_iter()
            .chain(self.created_profiles.iter().cloned())
    }

    pub fn profile_create(
        &mut self,
        request: HubProfileCreateRequest,
        now: u64,
    ) -> HubProfileCreateResult {
        use HubProfileCreateFailure as Failure;
        use HubProfileCreateOutcome as Outcome;
        use HubProfileCreateRequest as Request;
        let hooks = || {
            [
                (
                    "validate.required-entries",
                    "Validate required entries",
                    "low",
                    None,
                ),
                (
                    "validate.public-boundary",
                    "Validate public boundary",
                    "high",
                    None,
                ),
                (
                    "transform.package-manifest",
                    "Generate package manifest",
                    "high",
                    Some("package.json"),
                ),
                (
                    "transform.vercel-config",
                    "Generate Vercel configuration",
                    "high",
                    Some("vercel.json"),
                ),
                (
                    "transform.lockfile",
                    "Refresh lockfile",
                    "high",
                    Some("pnpm-lock.yaml"),
                ),
            ]
            .into_iter()
            .map(|(id, label, risk, output)| HubProfileHook {
                id: format!("vibegui.{id}"),
                label: label.into(),
                risk_level: risk.into(),
                declared_outputs: output.into_iter().map(str::to_owned).collect(),
            })
        };
        match request {
            Request::Hooks => Ok(Outcome::Hooks {
                items: hooks().collect(),
            }),
            Request::Prepare { draft } => {
                let draft = draft.normalize()?;
                if draft
                    .pre_hooks
                    .iter()
                    .chain(&draft.post_hooks)
                    .any(|id| !hooks().any(|hook| &hook.id == id))
                {
                    return Err(Failure::InvalidHooks);
                }
                if self
                    .all_hub_profiles()
                    .any(|profile| profile.name == draft.name)
                {
                    return Err(Failure::Duplicate);
                }
                self.profile_reviews
                    .retain(|id, (review, _)| review.accepts(id, now));
                if self.profile_reviews.len() >= 16 {
                    return Err(Failure::Unavailable);
                }
                self.serial += 1;
                let review_id = format!("fixture-profile-review-{}", self.serial);
                self.profile_reviews.insert(
                    review_id.clone(),
                    (
                        Review {
                            id: review_id.clone(),
                            opened: now,
                        },
                        draft.clone(),
                    ),
                );
                Ok(Outcome::Prepared {
                    draft: Box::new(draft),
                    review_id,
                })
            }
            Request::Discard { review_id } => {
                self.profile_reviews.remove(&review_id);
                Ok(Outcome::Discarded)
            }
            Request::Confirm { review_id } => {
                let (review, draft) = self
                    .profile_reviews
                    .remove(&review_id)
                    .filter(|(review, _)| review.accepts(&review_id, now))
                    .ok_or(Failure::ReviewExpired)?;
                if self
                    .all_hub_profiles()
                    .any(|profile| profile.name == draft.name)
                {
                    return Err(Failure::Duplicate);
                }
                let profile = HubProfileSummary {
                    id: review.id.replace("-review-", "-"),
                    name: draft.name,
                    version: 1,
                    delete_policy: "never".into(),
                };
                self.created_profiles.push(profile.clone());
                if profile.name == "Unverified Profile fixture" {
                    return Ok(Outcome::Unknown);
                }
                Ok(Outcome::Verified { profile })
            }
        }
    }

    fn hub_profiles(&self, page: u32, search: &str) -> ReadResult {
        if page == 0 || search.len() > 256 || search.chars().any(char::is_control) {
            return Err(ReadFailure::InvalidArgument);
        }
        let needle = search.trim().to_lowercase();
        let mut rows = self
            .all_hub_profiles()
            .filter(|profile| {
                profile.name.to_lowercase().contains(&needle)
                    || profile.id.to_lowercase().contains(&needle)
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|profile| (profile.name.to_ascii_lowercase(), profile.id.clone()));
        Ok(Readout::HubProfiles(HubProfilePage {
            search: search.into(),
            page,
            total: rows.len() as u64,
            items: rows
                .into_iter()
                .skip(hub_profile_offset(page))
                .take(HUB_PROFILE_PAGE_SIZE as usize)
                .collect(),
        }))
    }

    fn hub_profile_impact(&self, id: &str, page: u32) -> ReadResult {
        if page == 0 || !valid_hub_create_id(id) {
            return Err(ReadFailure::InvalidArgument);
        }
        let profile = self
            .all_hub_profiles()
            .find(|profile| profile.id == id)
            .ok_or(ReadFailure::NotFound)?;
        let mut references = HubProfileReferenceCounts::default();
        let mut items = Vec::new();
        let baseline = HUB_LINKS.into_iter().filter(|(_, _, pair, _)| {
            id == "hub-shared-fixture" && !self.created_hub_pairs.contains_key(*pair)
        });
        let overlays = self
            .created_hub_pairs
            .iter()
            .filter(|(_, review)| review.profile.id == id)
            .map(|(pair, review)| {
                (
                    review.private.id.as_str(),
                    review.git.id.as_str(),
                    pair.as_str(),
                    review.draft.name.as_str(),
                )
            });
        let visible_name = |project: &str| self.hub_create_project(project).map(|p| p.name);
        for (private, git, pair, name) in baseline.chain(overlays) {
            if self.unlinked_hub_pairs.contains(pair) {
                continue;
            }
            let manifest_entries = Self::hub_manifest(pair);
            let (Some(private_project), Some(git_project)) =
                (visible_name(private), visible_name(git))
            else {
                if manifest_entries.is_some() {
                    references.restricted_with_manifest += 1;
                } else {
                    references.restricted_without_manifest += 1;
                }
                continue;
            };
            if manifest_entries.is_some() {
                references.visible_with_manifest += 1;
            } else {
                references.visible_without_manifest += 1;
            }
            items.push(HubProfileReference {
                hub_pair_id: pair.into(),
                name: name.into(),
                private_project,
                git_project,
                bidirectional: false,
                manifest_entries,
            });
        }
        items.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.hub_pair_id.cmp(&b.hub_pair_id))
        });
        Ok(Readout::HubProfileImpact(HubProfileImpact {
            profile,
            page,
            references,
            items: items
                .into_iter()
                .skip(hub_profile_offset(page))
                .take(HUB_PROFILE_PAGE_SIZE as usize)
                .collect(),
        }))
    }

    pub(super) fn hub_manifest(id: &str) -> Option<u64> {
        (id == "hub-fixture-lumen").then_some(2)
    }

    fn hub_profile_references(&self, id: &str) -> u64 {
        let profile = self
            .created_hub_pairs
            .get(id)
            .map_or("hub-shared-fixture", |review| &review.profile.id);
        HUB_LINKS
            .into_iter()
            .map(|(_, _, pair, _)| pair)
            .filter(|id| {
                profile == "hub-shared-fixture" && !self.created_hub_pairs.contains_key(*id)
            })
            .chain(
                self.created_hub_pairs
                    .iter()
                    .filter(|(_, review)| review.profile.id == profile)
                    .map(|(id, _)| id.as_str()),
            )
            .filter(|other| *other != id && !self.unlinked_hub_pairs.contains(*other))
            .count() as u64
    }

    fn hub_created_summary(&self, id: &str, review: &HubCreateReview) -> HubPairSummary {
        HubPairSummary {
            id: id.into(),
            name: review.draft.name.clone(),
            private_project: self.hub_create_project(&review.private.id).map(|p| p.name),
            git_project: self.hub_create_project(&review.git.id).map(|p| p.name),
            profile: review.profile.name.clone(),
        }
    }

    fn hub_create_project(&self, id: &str) -> Option<HubCreateProject> {
        let Ok(Readout::ProjectDetail(detail)) = self.read(ReadRequest::ProjectDetail {
            project_id: id.into(),
        }) else {
            return None;
        };
        (detail.root == ProjectRoot::Available).then_some(HubCreateProject {
            id: id.into(),
            name: detail.project.name,
            path: detail.registered_path,
        })
    }

    fn hub_create_options(
        &self,
        id: &str,
        search: &str,
    ) -> Result<HubCreateOptions, HubCreateFailure> {
        const PRIVATE: &[&str] = &["lumen", "quartz", "nova", "unpaired"];
        const GIT: &[&str] = &["ember", "orbit"];
        let anchor_is_private = PRIVATE.contains(&id);
        if !anchor_is_private && !GIT.contains(&id) {
            return Err(HubCreateFailure::Ineligible);
        }
        let anchor = self
            .hub_create_project(id)
            .ok_or(HubCreateFailure::Ineligible)?;
        let needle = search.trim().to_lowercase();
        let peers = (if anchor_is_private { GIT } else { PRIVATE })
            .iter()
            .filter_map(|peer| self.hub_create_project(peer))
            .filter(|peer| {
                peer.name.to_lowercase().contains(&needle)
                    || peer.path.to_lowercase().contains(&needle)
            })
            .collect();
        Ok(HubCreateOptions {
            anchor,
            anchor_is_private,
            peers,
            profiles: self
                .all_hub_profiles()
                .map(|profile| HubCreateProfile {
                    id: profile.id,
                    name: profile.name,
                    version: profile.version,
                })
                .collect(),
            identities: vec![HubCreateIdentity {
                id: "hub-fixture-identity".into(),
                name: "Fixture Git identity".into(),
                host: "example.invalid".into(),
            }],
            truncated: false,
        })
    }

    fn hub_create_target(
        &self,
        draft: HubCreateDraft,
        ignore_pair: Option<&str>,
    ) -> Result<HubCreateReview, HubCreateFailure> {
        use HubCreateFailure as Failure;
        let options = self.hub_create_options(&draft.project_id, "")?;
        let peer = options
            .peers
            .into_iter()
            .find(|peer| peer.id == draft.peer_id)
            .ok_or(Failure::Ineligible)?;
        let profile = options
            .profiles
            .into_iter()
            .find(|profile| profile.id == draft.profile_id)
            .ok_or(Failure::Ineligible)?;
        let identity = draft
            .identity_id
            .as_ref()
            .map(|id| {
                options
                    .identities
                    .into_iter()
                    .find(|identity| &identity.id == id)
                    .ok_or(Failure::Ineligible)
            })
            .transpose()?;
        let (private, git) = if options.anchor_is_private {
            (options.anchor, peer)
        } else {
            (peer, options.anchor)
        };
        let duplicate_existing = HUB_LINKS.into_iter().any(|(p, g, id, name)| {
            Some(id) != ignore_pair
                && !self.unlinked_hub_pairs.contains(id)
                && !self.created_hub_pairs.contains_key(id)
                && ((private.id == p && git.id == g) || draft.name == name)
        });
        let duplicate_created = self.created_hub_pairs.iter().any(|(id, review)| {
            Some(id.as_str()) != ignore_pair
                && !self.unlinked_hub_pairs.contains(id)
                && ((private.id == review.private.id && git.id == review.git.id)
                    || draft.name == review.draft.name)
        });
        if duplicate_existing || duplicate_created {
            return Err(Failure::Duplicate);
        }
        Ok(HubCreateReview {
            draft,
            private,
            git,
            profile,
            identity,
        })
    }

    pub fn hub_create(&mut self, request: HubCreateRequest, now: u64) -> HubCreateResult {
        use HubCreateFailure as Failure;
        use HubCreateOutcome as Outcome;
        match request {
            HubCreateRequest::Options { project_id, search } => Ok(Outcome::Options {
                options: self.hub_create_options(&project_id, &search)?,
            }),
            HubCreateRequest::Prepare { draft } => {
                let review = self.hub_create_target(draft.normalize()?, None)?;
                self.hub_create_reviews
                    .retain(|id, (review, _)| review.accepts(id, now));
                if self.hub_create_reviews.len() >= 16 {
                    return Err(Failure::Unavailable);
                }
                self.serial += 1;
                let review_id = format!("fixture-hub-create-review-{}", self.serial);
                self.hub_create_reviews.insert(
                    review_id.clone(),
                    (
                        Review {
                            id: review_id.clone(),
                            opened: now,
                        },
                        review.clone(),
                    ),
                );
                Ok(Outcome::Prepared {
                    review: Box::new(review),
                    review_id,
                })
            }
            HubCreateRequest::Discard {
                project_id,
                review_id,
            } => {
                if self
                    .hub_create_reviews
                    .get(&review_id)
                    .is_some_and(|(_, pending)| pending.draft.project_id == project_id)
                {
                    self.hub_create_reviews.remove(&review_id);
                }
                Ok(Outcome::Discarded)
            }
            HubCreateRequest::Confirm {
                project_id,
                review_id,
            } => {
                if self
                    .hub_create_reviews
                    .get(&review_id)
                    .is_none_or(|(_, pending)| pending.draft.project_id != project_id)
                {
                    return Err(Failure::ReviewExpired);
                }
                let (issued, review) = self
                    .hub_create_reviews
                    .remove(&review_id)
                    .ok_or(Failure::ReviewExpired)?;
                if !issued.accepts(&review_id, now) {
                    return Err(Failure::ReviewExpired);
                }
                let current = self
                    .hub_create_target(review.draft.clone(), None)
                    .map_err(|e| {
                        if e == Failure::Duplicate {
                            e
                        } else {
                            Failure::ScopeChanged
                        }
                    })?;
                if current != review {
                    return Err(Failure::ScopeChanged);
                }
                self.serial += 1;
                let id = format!("hub-created-fixture-{}", self.serial);
                let unknown = review.private.id == "nova";
                self.created_hub_pairs.insert(id.clone(), review);
                if unknown {
                    return Ok(Outcome::Unknown);
                }
                match self.hub_impact(HubUnlinkTarget {
                    project_id: project_id.clone(),
                    hub_pair_id: id,
                }) {
                    Some(impact) => Ok(Outcome::Verified {
                        project_id,
                        record: impact.pair,
                    }),
                    None => Ok(Outcome::Unknown),
                }
            }
        }
    }

    fn hub_edit_current(
        &self,
        target: &HubUnlinkTarget,
    ) -> Result<HubEditCurrent, HubPairWriteFailure> {
        let id = &target.hub_pair_id;
        if self.unlinked_hub_pairs.contains(id) {
            return Err(HubPairWriteFailure::Ineligible);
        }
        let (private, git, mut draft) = if let Some(review) = self.created_hub_pairs.get(id) {
            (
                review.private.id.as_str(),
                review.git.id.as_str(),
                review.draft.clone(),
            )
        } else {
            let (p, g, _, name) = HUB_LINKS
                .into_iter()
                .find(|(_, _, key, _)| *key == id)
                .ok_or(HubPairWriteFailure::Ineligible)?;
            (
                p,
                g,
                HubCreateDraft {
                    project_id: String::new(),
                    peer_id: String::new(),
                    name: name.into(),
                    source_subpath: String::new(),
                    profile_id: "hub-shared-fixture".into(),
                    identity_id: None,
                    auto_snapshot: true,
                },
            )
        };
        draft.peer_id = if target.project_id == private {
            git
        } else if target.project_id == git {
            private
        } else {
            return Err(HubPairWriteFailure::Ineligible);
        }
        .into();
        draft.project_id = target.project_id.clone();
        let before = self.hub_create_target(draft, Some(id))?;
        Ok(HubEditCurrent {
            target: target.clone(),
            before,
            revision: self
                .hub_edit_revisions
                .get(id)
                .copied()
                .unwrap_or_default()
                .to_string(),
            manifest_entries: Self::hub_manifest(id),
        })
    }

    pub fn hub_edit(&mut self, request: HubEditRequest, now: u64) -> HubEditResult {
        use HubEditOutcome as Outcome;
        use HubPairWriteFailure as Failure;
        match request {
            HubEditRequest::Load { target, search } => {
                let current = self.hub_edit_current(&target)?;
                let mut options = self.hub_create_options(&target.project_id, &search)?;
                let peer = if options.anchor_is_private {
                    &current.before.git
                } else {
                    &current.before.private
                };
                if !options.peers.iter().any(|row| row.id == peer.id) {
                    options.peers.insert(0, peer.clone());
                }
                Ok(Outcome::Loaded {
                    current: Box::new(current),
                    options,
                })
            }
            HubEditRequest::Prepare { current, draft } => {
                if self.hub_edit_current(&current.target).as_ref() != Ok(current.as_ref()) {
                    return Err(Failure::ScopeChanged);
                }
                let draft = draft.normalize()?;
                current.check_draft(&draft)?;
                let proposed = self.hub_create_target(draft, Some(&current.target.hub_pair_id))?;
                self.hub_edit_reviews
                    .retain(|id, (review, _, _)| review.accepts(id, now));
                if self.hub_edit_reviews.len() >= 16 {
                    return Err(Failure::Unavailable);
                }
                self.serial += 1;
                let review_id = format!("fixture-hub-edit-review-{}", self.serial);
                self.hub_edit_reviews.insert(
                    review_id.clone(),
                    (
                        Review {
                            id: review_id.clone(),
                            opened: now,
                        },
                        current.as_ref().clone(),
                        proposed.clone(),
                    ),
                );
                Ok(Outcome::Prepared {
                    current,
                    proposed: Box::new(proposed),
                    review_id,
                })
            }
            HubEditRequest::Discard { target, review_id } => {
                if self
                    .hub_edit_reviews
                    .get(&review_id)
                    .is_some_and(|(_, current, _)| current.target == target)
                {
                    self.hub_edit_reviews.remove(&review_id);
                }
                Ok(Outcome::Discarded)
            }
            HubEditRequest::Confirm { target, review_id } => {
                if self
                    .hub_edit_reviews
                    .get(&review_id)
                    .is_none_or(|(_, current, _)| current.target != target)
                {
                    return Err(Failure::ReviewExpired);
                }
                let (issued, current, proposed) = self
                    .hub_edit_reviews
                    .remove(&review_id)
                    .ok_or(Failure::ReviewExpired)?;
                if !issued.accepts(&review_id, now) {
                    return Err(Failure::ReviewExpired);
                }
                if self.hub_edit_current(&target).as_ref() != Ok(&current) {
                    return Err(Failure::ScopeChanged);
                }
                let checked =
                    self.hub_create_target(proposed.draft.clone(), Some(&target.hub_pair_id))?;
                if checked != proposed {
                    return Err(Failure::ScopeChanged);
                }
                self.serial += 1;
                self.hub_edit_revisions
                    .insert(target.hub_pair_id.clone(), self.serial);
                self.created_hub_pairs
                    .insert(target.hub_pair_id.clone(), proposed);
                if target.hub_pair_id == "hub-fixture-quartz" {
                    return Ok(Outcome::Unknown);
                }
                match self.hub_impact(target.clone()) {
                    Some(impact) => Ok(Outcome::Verified {
                        target,
                        record: impact.pair,
                    }),
                    None => Ok(Outcome::Unknown),
                }
            }
        }
    }

    fn hub_impact(&self, target: HubUnlinkTarget) -> Option<HubUnlinkImpact> {
        match self.read(ReadRequest::HubUnlinkPreview {
            project_id: target.project_id,
            hub_pair_id: target.hub_pair_id,
        }) {
            Ok(Readout::HubUnlinkPreview(impact)) => Some(impact),
            _ => None,
        }
    }

    pub fn hub_unlink(&mut self, request: HubUnlinkRequest, now: u64) -> HubUnlinkResult {
        use HubUnlinkFailure as Failure;
        use HubUnlinkOutcome as Outcome;
        match request {
            HubUnlinkRequest::Prepare { expected } => {
                let impact = self
                    .hub_impact(expected.target())
                    .filter(|impact| impact == &expected)
                    .ok_or(Failure::Conflict)?;
                self.hub_reviews
                    .retain(|id, (review, _)| review.accepts(id, now));
                if self.hub_reviews.len() >= 16 {
                    return Err(Failure::Unavailable);
                }
                self.serial += 1;
                let review_id = format!("fixture-hub-unlink-{}", self.serial);
                self.hub_reviews.insert(
                    review_id.clone(),
                    (
                        Review {
                            id: review_id.clone(),
                            opened: now,
                        },
                        impact.clone(),
                    ),
                );
                Ok(Outcome::Prepared { impact, review_id })
            }
            HubUnlinkRequest::Discard { target, review_id } => {
                if self
                    .hub_reviews
                    .get(&review_id)
                    .is_some_and(|(_, impact)| impact.target() == target)
                {
                    self.hub_reviews.remove(&review_id);
                }
                Ok(Outcome::Discarded)
            }
            HubUnlinkRequest::Confirm { target, review_id } => {
                if !self
                    .hub_reviews
                    .get(&review_id)
                    .is_some_and(|(_, impact)| impact.target() == target)
                {
                    return Err(Failure::ReviewExpired);
                }
                let (review, expected) = self
                    .hub_reviews
                    .remove(&review_id)
                    .ok_or(Failure::ReviewExpired)?;
                if !review.accepts(&review_id, now) {
                    return Err(Failure::ReviewExpired);
                }
                if self.hub_impact(target.clone()).as_ref() != Some(&expected) {
                    return Err(Failure::Conflict);
                }
                // Inject an unverifiable result on the Quartz/Ember record. Keep it
                // visible to test that re-reading the list cannot re-enable confirmation.
                if target.hub_pair_id == "hub-fixture-quartz" {
                    return Ok(Outcome::Unknown);
                }
                self.unlinked_hub_pairs.insert(target.hub_pair_id.clone());
                if self.hub_impact(target.clone()).is_none() {
                    Ok(Outcome::Verified { target })
                } else {
                    Ok(Outcome::Unknown)
                }
            }
        }
    }

    pub fn exclude(&mut self, request: AtlasExcludeRequest, now_ms: u64) -> AtlasExcludeResult {
        let AtlasExcludeRequest { scope, action } = request;
        super::project_name(&scope.project_id)?;
        if self.metadata.hidden(&scope.project_id)
            || self.metadata.relocated(&scope.project_id)
            || !super::matched_pair(&scope)
        {
            return Err(ReadFailure::NotFound);
        }
        if !matches!(
            scope.project_id.as_str(),
            "lumen" | "lumen-exclude" | "nova"
        ) {
            return Err(ReadFailure::CapabilityUnavailable);
        }
        let session = self.sessions.entry(scope.clone()).or_default();
        let outcome = match action {
            intent @ (ExcludeAction::Prepare {} | ExcludeAction::PrepareDirectory { .. }) => {
                let rule = match intent {
                    ExcludeAction::PrepareDirectory { directory } => {
                        atlas_directory_rule(&directory).ok_or(ReadFailure::InvalidArgument)?
                    }
                    _ => ATLAS_EXCLUDE_RULE.into(),
                };
                let current = session.profile.clone().unwrap_or_else(|| {
                    let excluded = scope.pair_id == "lumen-pair";
                    ExcludeProfile {
                        name: if excluded { "lumen-scratch" } else { "default" }.into(),
                        includes: vec![],
                        preserves: vec![],
                        excludes: if excluded {
                            vec![ATLAS_EXCLUDE_RULE.into()]
                        } else {
                            vec![]
                        },
                    }
                });
                if session.pending.is_some()
                    || session
                        .approval
                        .as_ref()
                        .is_some_and(|a| a.accepts(&a.id, now_ms))
                {
                    return Err(ReadFailure::ScopeChanged);
                }
                let mut proposed = current.clone();
                session.exclude_review = if current.excludes.contains(&rule) {
                    None
                } else {
                    self.serial += 1;
                    proposed.name = format!("fixture-pair-profile-{}", self.serial);
                    proposed.excludes.push(rule);
                    Some((
                        Review {
                            id: format!("exclude-{}", self.serial),
                            opened: now_ms,
                        },
                        proposed.clone(),
                    ))
                };
                ExcludeOutcome::Prepared(ExcludeReview {
                    current,
                    proposed,
                    confirmation_id: session
                        .exclude_review
                        .as_ref()
                        .map(|(review, _)| review.id.clone()),
                })
            }
            ExcludeAction::Discard { confirmation_id } => {
                if session
                    .exclude_review
                    .as_ref()
                    .is_some_and(|(review, _)| review.id == confirmation_id)
                {
                    session.exclude_review = None;
                }
                ExcludeOutcome::Discarded
            }
            ExcludeAction::Confirm { confirmation_id } => {
                if session
                    .exclude_review
                    .as_ref()
                    .is_none_or(|(review, _)| review.id != confirmation_id)
                {
                    ExcludeOutcome::Rejected
                } else {
                    let (review, profile) = session.exclude_review.take().expect("matching review");
                    if !review.accepts(&confirmation_id, now_ms)
                        || session.pending.is_some()
                        || session
                            .approval
                            .as_ref()
                            .is_some_and(|a| a.accepts(&a.id, now_ms))
                    {
                        ExcludeOutcome::Rejected
                    } else {
                        session.profile = Some(profile.clone());
                        if scope.project_id == "nova" {
                            ExcludeOutcome::Unknown
                        } else {
                            ExcludeOutcome::Applied(profile)
                        }
                    }
                }
            }
        };
        Ok(AtlasExcludeResponse { scope, outcome })
    }

    pub fn dispatch(&mut self, request: AtlasHandoffRequest, now_ms: u64) -> AtlasHandoffResult {
        let AtlasHandoffRequest { scope, action } = request;
        super::project_name(&scope.project_id)?;
        if self.metadata.hidden(&scope.project_id)
            || self.metadata.relocated(&scope.project_id)
            || !super::matched_pair(&scope)
        {
            return Err(ReadFailure::NotFound);
        }
        let session = self.sessions.entry(scope.clone()).or_default();
        let mut new_review = || {
            self.serial += 1;
            Review {
                id: format!("simulation-{}", self.serial),
                opened: now_ms,
            }
        };
        let outcome = match action {
            HandoffAction::State => HandoffOutcome::State(session.pending.clone()),
            HandoffAction::Prepare => {
                if session.pending.is_some() {
                    return Err(ReadFailure::ScopeChanged);
                }
                session.approval = None;
                let Readout::HandoffPreview(mut data) = super::read(ReadRequest::HandoffPreview {
                    project_id: scope.project_id.clone(),
                    pair_id: scope.pair_id.clone(),
                })?
                else {
                    return Err(ReadFailure::InvalidResponse);
                };
                apply_fixture_rules(&mut data, session.profile.as_ref());
                let preview = data.preview;
                if preview.conflicts.is_empty() {
                    if preview.operations.is_empty() {
                        session.pending = Some(PendingHandoff {
                            plan_id: preview.plan_id.clone(),
                            phase: HandoffPhase::NoCopy,
                            copied: 0,
                        });
                    } else {
                        session.approved_copies = preview.operations.len();
                        session.approval = Some(new_review());
                    }
                }
                HandoffOutcome::Prepared(PreparedHandoff {
                    preview,
                    confirmation_id: session.approval.as_ref().map(|r| r.id.clone()),
                    pending: session.pending.clone(),
                })
            }
            HandoffAction::Confirm { confirmation_id } => {
                if !session
                    .approval
                    .as_ref()
                    .is_some_and(|r| r.accepts(&confirmation_id, now_ms))
                {
                    HandoffOutcome::Rejected
                } else {
                    session.approval = None;
                    let (phase, copied) = if scope.project_id == "nova" {
                        (HandoffPhase::Unknown, 0)
                    } else {
                        (HandoffPhase::ReadBack, session.approved_copies)
                    };
                    let pending = PendingHandoff {
                        plan_id: format!("fixture-{}", scope.project_id),
                        phase,
                        copied,
                    };
                    session.pending = Some(pending.clone());
                    HandoffOutcome::Pending(pending)
                }
            }
            HandoffAction::Discard { review_id } => {
                if session.approval.as_ref().is_some_and(|r| r.id == review_id) {
                    session.approval = None;
                }
                if session
                    .final_review
                    .as_ref()
                    .is_some_and(|r| r.id == review_id)
                {
                    session.final_review = None;
                }
                HandoffOutcome::Discarded
            }
            HandoffAction::ReadFinal => {
                let pending = session.pending.as_ref().ok_or(ReadFailure::ScopeChanged)?;
                session.final_review = None;
                if pending.phase == HandoffPhase::Unknown {
                    return Err(ReadFailure::ScopeChanged);
                }
                let reviewed = new_review();
                let has_copy = pending.copied > 0;
                let diff = FinalHandoff {
                    review_id: Some(reviewed.id.clone()), plan_id: pending.plan_id.clone(), branch: Some("main".into()), copied: pending.copied,
                    unstaged: if has_copy { vec!["src/theme.css".into()] } else { vec![] },
                    untracked: match pending.copied { 0 => vec![], 3 => vec!["docs/usage.md".into(), "scratch/notes.txt".into()], _ => vec!["docs/usage.md".into()] },
                    staged_only: 0, hidden_changes: 0,
                    patch: has_copy.then(|| "--- a/src/theme.css\n+++ b/src/theme.css\n@@ -1 +1 @@\n-body { color: slate; }\n+body { color: indigo; }".into()), unavailable: None,
                };
                session.final_review = Some(reviewed);
                HandoffOutcome::Final(diff)
            }
            HandoffAction::RecordFinal {
                review_id,
                untracked_reviewed,
            } => {
                if !session
                    .final_review
                    .as_ref()
                    .is_some_and(|r| r.accepts(&review_id, now_ms))
                {
                    return Err(ReadFailure::ScopeChanged);
                }
                session.final_review = None;
                let pending = session.pending.as_ref().ok_or(ReadFailure::ScopeChanged)?;
                let count = usize::from(pending.copied > 0);
                if count > 0 && !untracked_reviewed {
                    return Err(ReadFailure::ScopeChanged);
                }
                let receipt = HandoffReceipt {
                    plan_id: pending.plan_id.clone(),
                    copied: pending.copied,
                    unstaged: count,
                    untracked: pending.copied.saturating_sub(count),
                };
                session.pending = None;
                HandoffOutcome::Recorded(receipt)
            }
        };
        Ok(AtlasHandoffResponse { scope, outcome })
    }
}

fn apply_fixture_rules(data: &mut HandoffPreview, profile: Option<&ExcludeProfile>) {
    if data.project_id == "lumen-exclude" {
        data.preview.operations.push(Operation {
            path: "scratch/notes.txt".into(),
            before: None,
            after: FileInfo {
                size: 32,
                mode: 0o644,
            },
        });
    }
    if let Some(profile) = profile {
        data.preview.operations.retain(|op| {
            if profile.excludes.iter().any(|rule| {
                if let Some(prefix) = rule.strip_suffix("**") {
                    op.path.starts_with(prefix)
                } else {
                    op.path
                        .split('/')
                        .any(|part| part == rule.trim_end_matches('/'))
                }
            }) {
                data.preview.deferred.push(Issue {
                    path: op.path.clone(),
                    reason: "excluded".into(),
                });
                false
            } else {
                true
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_scoped_single_use_expiring_and_cancelable() {
        let mut adapter = SimHandoff::default();
        let mut send = |project: &str, action, now| {
            adapter
                .dispatch(
                    AtlasHandoffRequest {
                        scope: HandoffScope {
                            project_id: project.into(),
                            pair_id: format!("{project}-pair"),
                        },
                        action,
                    },
                    now,
                )
                .unwrap()
                .outcome
        };
        let approval = |result| match result {
            HandoffOutcome::Prepared(data) => data.confirmation_id.unwrap(),
            _ => panic!("expected approval"),
        };
        let confirm = |id| HandoffAction::Confirm {
            confirmation_id: id,
        };
        let id = approval(send("lumen", HandoffAction::Prepare, 1));
        assert_eq!(
            send("lumen", confirm(id), TTL_MS + 1),
            HandoffOutcome::Rejected
        );
        let id = approval(send("lumen", HandoffAction::Prepare, TTL_MS + 2));
        assert_eq!(
            send("pearl", confirm(id.clone()), TTL_MS + 3),
            HandoffOutcome::Rejected
        );
        send(
            "lumen",
            HandoffAction::Discard {
                review_id: id.clone(),
            },
            TTL_MS + 3,
        );
        assert_eq!(
            send("lumen", confirm(id), TTL_MS + 4),
            HandoffOutcome::Rejected
        );
        let id = approval(send("lumen", HandoffAction::Prepare, TTL_MS + 5));
        assert!(matches!(
            send("lumen", confirm(id.clone()), TTL_MS + 6),
            HandoffOutcome::Pending(_)
        ));
        assert_eq!(
            send("lumen", confirm(id), TTL_MS + 7),
            HandoffOutcome::Rejected
        );
        assert!(matches!(
            send("lumen", HandoffAction::ReadFinal, TTL_MS + 8),
            HandoffOutcome::Final(_)
        ));
    }
}
