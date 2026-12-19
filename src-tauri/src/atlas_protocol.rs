//! Atlas IPC contracts. The native host owns authorization and execution;
//! the UI only sends scoped intents and displays bounded public readouts.
use serde::{Deserialize, Serialize};

pub const PROJECT_PAGE_SIZE: u64 = 25;
pub const ATLAS_EXCLUDE_RULE: &str = "scratch/";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RegistrationRequest {
    Workspaces {},
    Prepare { draft: RegistrationDraft },
    Discard { review_id: String },
    Confirm { review_id: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistrationDraft {
    pub workspace_id: String,
    pub name: String,
    pub relative_folder: String,
}

impl RegistrationDraft {
    pub fn validate(&self) -> Result<(), RegistrationFailure> {
        let bounded = |text: &str, max| {
            !text.is_empty()
                && text.len() <= max
                && text.trim() == text
                && !text.chars().any(char::is_control)
        };
        if !bounded(&self.name, 160) || !bounded(&self.workspace_id, 128) {
            return Err(RegistrationFailure::InvalidInput);
        }
        if !bounded(&self.relative_folder, 1024)
            || self.relative_folder.contains('\\')
            || self
                .relative_folder
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(RegistrationFailure::InvalidFolder);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegistrationFailure {
    InvalidInput,
    InvalidFolder,
    WorkspaceUnavailable,
    FolderUnavailable,
    OutsideWorkspace,
    Duplicate,
    ReviewExpired,
    ScopeChanged,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationWorkspace {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationTarget {
    pub draft: RegistrationDraft,
    pub workspace: RegistrationWorkspace,
    pub canonical_folder: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    content = "data",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum RegistrationOutcome {
    Workspaces(Vec<RegistrationWorkspace>),
    Prepared {
        review_id: String,
        target: RegistrationTarget,
    },
    Discarded,
    Registered {
        target: RegistrationTarget,
        project: ProjectSummary,
    },
    Unknown,
}

pub type RegistrationResult = Result<RegistrationOutcome, RegistrationFailure>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum MetadataRequest {
    Load {
        project_id: String,
    },
    PrepareVisibility {
        project_id: String,
        hidden: bool,
    },
    RelocationOptions {
        project_id: String,
    },
    PrepareRelocation {
        project_id: String,
        workspace_id: String,
    },
    Prepare {
        expected: MetadataSnapshot,
        proposed: MetadataValues,
    },
    Confirm {
        project_id: String,
        review_id: String,
    },
    Discard {
        project_id: String,
        review_id: String,
    },
}

impl MetadataRequest {
    pub fn project_id(&self) -> &str {
        match self {
            Self::Load { project_id }
            | Self::PrepareVisibility { project_id, .. }
            | Self::RelocationOptions { project_id }
            | Self::PrepareRelocation { project_id, .. }
            | Self::Confirm { project_id, .. }
            | Self::Discard { project_id, .. } => project_id,
            Self::Prepare { expected, .. } => &expected.project_id,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MetadataSnapshot {
    pub project_id: String,
    pub revision: String,
    pub values: MetadataValues,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MetadataValues {
    pub name: String,
    pub labels: Vec<String>,
    pub favorite: bool,
}

impl MetadataValues {
    pub fn validate(&self) -> Result<(), MetadataFailure> {
        let valid = |text: &str, limit| {
            !text.is_empty()
                && text.len() <= limit
                && text.trim() == text
                && !text.chars().any(char::is_control)
        };
        if !valid(&self.name, 160) {
            return Err(MetadataFailure::InvalidName);
        }
        if self.labels.len() > 16
            || self
                .labels
                .iter()
                .enumerate()
                .any(|(index, label)| !valid(label, 64) || self.labels[..index].contains(label))
        {
            return Err(MetadataFailure::InvalidLabels);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MetadataFailure {
    NotFound,
    InvalidName,
    InvalidLabels,
    Unchanged,
    WorkspaceUnavailable,
    FolderUnavailable,
    OutsideWorkspace,
    Duplicate,
    PendingHandoff,
    Conflict,
    ReviewExpired,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    content = "data",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum MetadataOutcome {
    Loaded(MetadataSnapshot),
    Prepared {
        review_id: String,
        expected: MetadataSnapshot,
        proposed: MetadataValues,
    },
    Updated(MetadataSnapshot),
    VisibilityPrepared {
        review_id: String,
        project_id: String,
        name: String,
        hidden: bool,
    },
    VisibilityUpdated {
        project_id: String,
        hidden: bool,
    },
    RelocationOptions {
        project_id: String,
        workspaces: Vec<RegistrationWorkspace>,
    },
    RelocationPrepared {
        review_id: String,
        relocation: ProjectRelocation,
    },
    Relocated(ProjectRelocation),
    Discarded,
    Unknown,
}

pub type MetadataResult = Result<MetadataOutcome, MetadataFailure>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLocation {
    pub workspace: RegistrationWorkspace,
    pub folder: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRelocation {
    pub project_id: String,
    pub previous: ProjectLocation,
    pub destination: ProjectLocation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtlasExcludeRequest {
    pub scope: HandoffScope,
    pub action: ExcludeAction,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ExcludeAction {
    Prepare {},
    PrepareDirectory { directory: String },
    Confirm { confirmation_id: String },
    Discard { confirmation_id: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AtlasExcludeResponse {
    pub scope: HandoffScope,
    pub outcome: ExcludeOutcome,
}

pub type AtlasExcludeResult = Result<AtlasExcludeResponse, ReadFailure>;

/// Only accept a literal project-relative directory as input. Append a fixed
/// descendant matcher so a single-segment name cannot match at every depth.
pub fn atlas_directory_rule(directory: &str) -> Option<String> {
    (!directory.is_empty()
        && directory.len() <= 256
        && directory.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part.trim() == part
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._- ".contains(&byte))
        }))
    .then(|| format!("{directory}/**"))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum ExcludeOutcome {
    Prepared(ExcludeReview),
    Applied(ExcludeProfile),
    Rejected,
    Unknown,
    Discarded,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcludeReview {
    pub current: ExcludeProfile,
    pub proposed: ExcludeProfile,
    pub confirmation_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExcludeProfile {
    pub name: String,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub preserves: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ReadRequest {
    Directory {
        directory: DirectoryKind,
    },
    SnapshotStatus {
        project_id: String,
    },
    Projects {
        page: u32,
    },
    ProjectCatalog {
        page: u32,
        search: String,
        #[serde(default)]
        hidden: bool,
    },
    ProjectDetail {
        project_id: String,
    },
    Pairs {
        project_id: String,
    },
    HubPairs {
        project_id: String,
    },
    HubUnlinkPreview {
        project_id: String,
        hub_pair_id: String,
    },
    HubProfiles {
        page: u32,
        search: String,
    },
    HubProfileImpact {
        profile_id: String,
        page: u32,
    },
    HandoffPreview {
        project_id: String,
        pair_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum Readout {
    Directory(Directory),
    SnapshotStatus(SnapshotCatalogStatus),
    Projects(ProjectPage),
    ProjectCatalog(ProjectCatalog),
    ProjectDetail(ProjectDetail),
    Pairs(PairPage),
    HubPairs(HubPairPage),
    HubUnlinkPreview(HubUnlinkImpact),
    HubProfiles(HubProfilePage),
    HubProfileImpact(HubProfileImpact),
    HandoffPreview(HandoffPreview),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DirectoryKind {
    Accounts,
    Tools,
    Workspaces,
    Tasks,
    Automation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Directory {
    pub kind: DirectoryKind,
    pub rows: Vec<DirectoryRow>,
    pub notices: Vec<String>,
}

/// A curated display projection, not a database record or an action target.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DirectoryRow {
    pub id: String,
    pub group: String,
    pub label: String,
    pub summary: String,
    pub facts: Vec<(String, String)>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotCatalogStatus {
    pub project_id: String,
    pub state: SnapshotState,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "status",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum SnapshotState {
    NotInitialized,
    ConfigurationError,
    StoreMissing,
    StoreUnavailable,
    IndexMissing,
    IndexUnavailable,
    IndexInvalid,
    Ready {
        present: usize,
        missing: usize,
        unavailable: usize,
        invalid_reference: usize,
    },
}

pub type ReadResult = Result<Readout, ReadFailure>;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReadFailure {
    InvalidArgument,
    NotFound,
    CapabilityUnavailable,
    ScopeChanged,
    BaselineReviewRequired,
    Unavailable,
    InvalidResponse,
}

impl ReadRequest {
    /// A misrouted response is not valid data even when its wire shape is correct.
    pub fn accepts(&self, data: &Readout) -> bool {
        match (self, data) {
            (Self::Directory { directory }, Readout::Directory(result)) => {
                *directory == result.kind
            }
            (Self::SnapshotStatus { project_id }, Readout::SnapshotStatus(result)) => {
                *project_id == result.project_id
            }
            (Self::Projects { page }, Readout::Projects(result)) => *page == result.page,
            (
                Self::ProjectCatalog {
                    page,
                    search,
                    hidden,
                },
                Readout::ProjectCatalog(result),
            ) => {
                *page == result.projects.page
                    && search == &result.search
                    && *hidden == result.hidden
            }
            (Self::ProjectDetail { project_id }, Readout::ProjectDetail(result)) => {
                *project_id == result.project.id
            }
            (Self::Pairs { project_id }, Readout::Pairs(result)) => {
                *project_id == result.project_id
            }
            (
                Self::HubUnlinkPreview {
                    project_id,
                    hub_pair_id,
                },
                Readout::HubUnlinkPreview(result),
            ) => *project_id == result.project_id && *hub_pair_id == result.pair.id,
            (Self::HubPairs { project_id }, Readout::HubPairs(result)) => {
                *project_id == result.project_id
            }
            (Self::HubProfiles { page, search }, Readout::HubProfiles(result)) => {
                *page == result.page && search == &result.search
            }
            (Self::HubProfileImpact { profile_id, page }, Readout::HubProfileImpact(result)) => {
                *profile_id == result.profile.id && *page == result.page
            }
            (
                Self::HandoffPreview {
                    project_id,
                    pair_id,
                },
                Readout::HandoffPreview(result),
            ) => *project_id == result.project_id && *pair_id == result.pair_id,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPage {
    pub items: Vec<ProjectSummary>,
    pub page: u32,
    pub total: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub labels: Vec<String>,
    pub favorite: bool,
    pub status: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectCatalog {
    pub search: String,
    pub hidden: bool,
    pub projects: ProjectPage,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectDetail {
    pub project: ProjectSummary,
    pub root: ProjectRoot,
    pub registered_path: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectRoot {
    Available,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPage {
    pub project_id: String,
    pub items: Vec<PairSummary>,
    pub unavailable_roots: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairSummary {
    pub id: String,
    pub name: String,
    pub private_root: String,
    pub git_root: String,
    pub profile_id: String,
}

pub const HUB_PAIR_LIMIT: usize = 100;
pub const HUB_PROFILE_PAGE_SIZE: u32 = 20;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HubProfileDraft {
    pub name: String,
    pub include_rules: Vec<String>,
    pub exclude_rules: Vec<String>,
    pub sensitive_rules: Vec<String>,
    pub required_rules: Vec<String>,
    pub preserved_rules: Vec<String>,
    pub forbidden_rules: Vec<String>,
    pub symlink_policy: String,
    pub line_ending_policy: String,
    pub pre_hooks: Vec<String>,
    pub post_hooks: Vec<String>,
}

impl Default for HubProfileDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            include_rules: vec![],
            exclude_rules: vec![],
            sensitive_rules: [".env", ".env.*", "*.pem", "*.key", "id_rsa", "id_ed25519"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            required_rules: vec![],
            preserved_rules: vec![],
            forbidden_rules: vec![],
            symlink_policy: "skip".into(),
            line_ending_policy: "preserve".into(),
            pre_hooks: vec![],
            post_hooks: vec![],
        }
    }
}

impl HubProfileDraft {
    pub fn normalize(mut self) -> Result<Self, HubProfileCreateFailure> {
        use HubProfileCreateFailure as Failure;
        self.name = self.name.trim().into();
        if self.name.is_empty() || self.name.len() > 160 || self.name.chars().any(char::is_control)
        {
            return Err(Failure::InvalidName);
        }
        if !matches!(self.symlink_policy.as_str(), "skip" | "preserve")
            || !matches!(self.line_ending_policy.as_str(), "preserve" | "lf" | "crlf")
        {
            return Err(Failure::InvalidPolicy);
        }
        for rules in [
            &self.include_rules,
            &self.exclude_rules,
            &self.sensitive_rules,
            &self.required_rules,
            &self.preserved_rules,
            &self.forbidden_rules,
        ] {
            if rules.len() > 100
                || rules.iter().any(|rule| {
                    rule.is_empty()
                        || rule.trim() != rule
                        || rule.len() > 512
                        || rule.chars().any(char::is_control)
                        || rule.starts_with(['/', '\\'])
                        || rule.contains(':')
                        || rule.split(['/', '\\']).any(|part| part == "..")
                })
            {
                return Err(Failure::InvalidRules);
            }
        }
        for hooks in [&self.pre_hooks, &self.post_hooks] {
            let unique = hooks.iter().collect::<std::collections::BTreeSet<_>>();
            if hooks.len() > 16
                || unique.len() != hooks.len()
                || hooks.iter().any(|id| id.is_empty() || id.len() > 128)
            {
                return Err(Failure::InvalidHooks);
            }
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubProfileHook {
    pub id: String,
    pub label: String,
    pub risk_level: String,
    pub declared_outputs: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum HubProfileCreateRequest {
    Hooks,
    Prepare { draft: Box<HubProfileDraft> },
    Confirm { review_id: String },
    Discard { review_id: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum HubProfileCreateOutcome {
    Hooks {
        items: Vec<HubProfileHook>,
    },
    Prepared {
        draft: Box<HubProfileDraft>,
        review_id: String,
    },
    Verified {
        profile: HubProfileSummary,
    },
    Unknown,
    Discarded,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HubProfileCreateFailure {
    InvalidName,
    InvalidRules,
    InvalidHooks,
    InvalidPolicy,
    Duplicate,
    ReviewExpired,
    Unavailable,
}

pub type HubProfileCreateResult = Result<HubProfileCreateOutcome, HubProfileCreateFailure>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubProfileSummary {
    pub id: String,
    pub name: String,
    pub version: u64,
    pub delete_policy: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubProfilePage {
    pub search: String,
    pub page: u32,
    pub total: u64,
    pub items: Vec<HubProfileSummary>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubProfileReferenceCounts {
    pub visible_with_manifest: u64,
    pub visible_without_manifest: u64,
    pub restricted_with_manifest: u64,
    pub restricted_without_manifest: u64,
}

impl HubProfileReferenceCounts {
    pub fn visible(&self) -> u64 {
        self.visible_with_manifest + self.visible_without_manifest
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubProfileReference {
    pub hub_pair_id: String,
    pub name: String,
    pub private_project: String,
    pub git_project: String,
    pub bidirectional: bool,
    /// Some(0) is an existing empty manifest, not an absent one.
    pub manifest_entries: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubProfileImpact {
    pub profile: HubProfileSummary,
    pub page: u32,
    pub references: HubProfileReferenceCounts,
    pub items: Vec<HubProfileReference>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubPairPage {
    pub project_id: String,
    pub items: Vec<HubPairSummary>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubPairSummary {
    pub id: String,
    pub name: String,
    pub private_project: Option<String>,
    pub git_project: Option<String>,
    pub profile: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubUnlinkImpact {
    pub project_id: String,
    pub pair: HubPairSummary,
    pub manifest_present: bool,
    pub manifest_entries: u64,
    pub other_profile_references: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HubUnlinkTarget {
    pub project_id: String,
    pub hub_pair_id: String,
}

impl HubUnlinkImpact {
    pub fn target(&self) -> HubUnlinkTarget {
        HubUnlinkTarget {
            project_id: self.project_id.clone(),
            hub_pair_id: self.pair.id.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum HubUnlinkRequest {
    Prepare {
        expected: HubUnlinkImpact,
    },
    Confirm {
        target: HubUnlinkTarget,
        review_id: String,
    },
    Discard {
        target: HubUnlinkTarget,
        review_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum HubUnlinkOutcome {
    Prepared {
        impact: HubUnlinkImpact,
        review_id: String,
    },
    Verified {
        target: HubUnlinkTarget,
    },
    Discarded,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HubUnlinkFailure {
    InvalidArgument,
    Conflict,
    ReviewExpired,
    Unavailable,
}

pub type HubUnlinkResult = Result<HubUnlinkOutcome, HubUnlinkFailure>;

pub const HUB_CREATE_OPTION_LIMIT: usize = 100;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCreateProject {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCreateProfile {
    pub id: String,
    pub name: String,
    pub version: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCreateIdentity {
    pub id: String,
    pub name: String,
    pub host: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCreateOptions {
    pub anchor: HubCreateProject,
    pub anchor_is_private: bool,
    pub peers: Vec<HubCreateProject>,
    pub profiles: Vec<HubCreateProfile>,
    pub identities: Vec<HubCreateIdentity>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HubCreateDraft {
    pub project_id: String,
    pub peer_id: String,
    pub name: String,
    pub source_subpath: String,
    pub profile_id: String,
    pub identity_id: Option<String>,
    pub auto_snapshot: bool,
}

pub fn valid_hub_create_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
}

impl HubCreateDraft {
    pub fn normalize(mut self) -> Result<Self, HubCreateFailure> {
        self.name = self.name.trim().into();
        self.source_subpath = self.source_subpath.trim().into();
        if ![&self.project_id, &self.peer_id, &self.profile_id]
            .into_iter()
            .all(|id| valid_hub_create_id(id))
            || self
                .identity_id
                .as_deref()
                .is_some_and(|id| !valid_hub_create_id(id))
            || self.name.is_empty()
            || self.name.len() > 160
            || self.name.chars().any(char::is_control)
            || self.source_subpath.len() > 512
            || self.source_subpath.chars().any(char::is_control)
            || self.source_subpath.contains(['\\', ':'])
            || (!self.source_subpath.is_empty()
                && self
                    .source_subpath
                    .split('/')
                    .any(|s| matches!(s, "" | "." | "..")))
        {
            return Err(HubCreateFailure::InvalidInput);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCreateReview {
    pub draft: HubCreateDraft,
    pub private: HubCreateProject,
    pub git: HubCreateProject,
    pub profile: HubCreateProfile,
    pub identity: Option<HubCreateIdentity>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum HubCreateRequest {
    Options {
        project_id: String,
        search: String,
    },
    Prepare {
        draft: HubCreateDraft,
    },
    Confirm {
        project_id: String,
        review_id: String,
    },
    Discard {
        project_id: String,
        review_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum HubCreateOutcome {
    Options {
        options: HubCreateOptions,
    },
    Prepared {
        review: Box<HubCreateReview>,
        review_id: String,
    },
    Verified {
        project_id: String,
        record: HubPairSummary,
    },
    Unknown,
    Discarded,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HubPairWriteFailure {
    InvalidInput,
    Ineligible,
    Duplicate,
    ScopeChanged,
    ReviewExpired,
    UnsupportedDirection,
    ManifestProtected,
    Unchanged,
    Unavailable,
}

pub type HubCreateFailure = HubPairWriteFailure;
pub type HubCreateResult = Result<HubCreateOutcome, HubCreateFailure>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubEditCurrent {
    pub target: HubUnlinkTarget,
    pub before: HubCreateReview,
    pub revision: String,
    /// None means no manifest. Some(0) is an existing, empty manifest.
    pub manifest_entries: Option<u64>,
}

impl HubEditCurrent {
    pub fn check_draft(&self, draft: &HubCreateDraft) -> Result<(), HubPairWriteFailure> {
        let before = &self.before.draft;
        if draft.project_id != self.target.project_id {
            return Err(HubPairWriteFailure::ScopeChanged);
        }
        if self.manifest_entries.is_some()
            && (draft.peer_id != before.peer_id
                || draft.source_subpath != before.source_subpath
                || draft.profile_id != before.profile_id
                || draft.identity_id != before.identity_id)
        {
            return Err(HubPairWriteFailure::ManifestProtected);
        }
        if draft == before {
            return Err(HubPairWriteFailure::Unchanged);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum HubEditRequest {
    Load {
        target: HubUnlinkTarget,
        search: String,
    },
    Prepare {
        current: Box<HubEditCurrent>,
        draft: HubCreateDraft,
    },
    Confirm {
        target: HubUnlinkTarget,
        review_id: String,
    },
    Discard {
        target: HubUnlinkTarget,
        review_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum HubEditOutcome {
    Loaded {
        current: Box<HubEditCurrent>,
        options: HubCreateOptions,
    },
    Prepared {
        current: Box<HubEditCurrent>,
        proposed: Box<HubCreateReview>,
        review_id: String,
    },
    Verified {
        target: HubUnlinkTarget,
        record: HubPairSummary,
    },
    Unknown,
    Discarded,
}

pub type HubEditResult = Result<HubEditOutcome, HubPairWriteFailure>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffPreview {
    pub project_id: String,
    pub pair_id: String,
    pub preview: PlanView,
}

// Field names/nullability are also part of the existing `relay_handoff` IPC.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanView {
    pub plan_id: String,
    pub private_root: String,
    pub git_root: String,
    pub branch: Option<String>,
    pub operations: Vec<Operation>,
    pub conflicts: Vec<Issue>,
    pub deferred: Vec<Issue>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub path: String,
    pub before: Option<FileInfo>,
    pub after: FileInfo,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub size: u64,
    pub mode: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Issue {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandoffScope {
    pub project_id: String,
    pub pair_id: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtlasHandoffRequest {
    pub scope: HandoffScope,
    pub action: HandoffAction,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum HandoffAction {
    Prepare,
    State,
    Confirm {
        confirmation_id: String,
    },
    Discard {
        review_id: String,
    },
    ReadFinal,
    RecordFinal {
        review_id: String,
        untracked_reviewed: bool,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AtlasHandoffResponse {
    pub scope: HandoffScope,
    pub outcome: HandoffOutcome,
}

pub type AtlasHandoffResult = Result<AtlasHandoffResponse, ReadFailure>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum HandoffOutcome {
    State(Option<PendingHandoff>),
    Prepared(PreparedHandoff),
    Pending(PendingHandoff),
    Rejected,
    Discarded,
    Final(FinalHandoff),
    Recorded(HandoffReceipt),
}

impl HandoffAction {
    pub fn accepts(&self, result: &HandoffOutcome) -> bool {
        matches!(
            (self, result),
            (Self::State, HandoffOutcome::State(_))
                | (Self::Prepare, HandoffOutcome::Prepared(_))
                | (
                    Self::Confirm { .. },
                    HandoffOutcome::Pending(_) | HandoffOutcome::Rejected
                )
                | (Self::Discard { .. }, HandoffOutcome::Discarded)
                | (Self::ReadFinal, HandoffOutcome::Final(_))
                | (Self::RecordFinal { .. }, HandoffOutcome::Recorded(_))
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedHandoff {
    pub preview: PlanView,
    pub confirmation_id: Option<String>,
    pub pending: Option<PendingHandoff>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingHandoff {
    pub plan_id: String,
    pub phase: HandoffPhase,
    pub copied: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HandoffPhase {
    NoCopy,
    ReadBack,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalHandoff {
    pub review_id: Option<String>,
    pub plan_id: String,
    pub branch: Option<String>,
    pub copied: usize,
    pub unstaged: Vec<String>,
    pub untracked: Vec<String>,
    pub staged_only: usize,
    pub hidden_changes: usize,
    pub patch: Option<String>,
    pub unavailable: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffReceipt {
    pub plan_id: String,
    pub copied: usize,
    pub unstaged: usize,
    pub untracked: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn reads_have_an_exact_request_shape_and_no_confirm_variant() {
        let wire = json!({"kind":"handoff-preview", "projectId":"p", "pairId":"v"});
        let input: ReadRequest = from_value(wire.clone()).unwrap();
        assert_eq!(to_value(input).unwrap(), wire);
        assert!(from_value::<ReadRequest>(
            json!({"kind":"confirm", "projectId":"p", "pairId":"v"})
        )
        .is_err());
        assert!(from_value::<ReadRequest>(
            json!({"kind":"handoff-preview", "projectId":"p", "pairId":"v", "confirm":true})
        )
        .is_err());
    }

    #[test]
    fn hub_unlink_preview_is_read_only_with_a_distinct_identifier() {
        let wire = json!({"kind":"hub-unlink-preview","projectId":"p","hubPairId":"hub"});
        assert_eq!(
            to_value(from_value::<ReadRequest>(wire.clone()).unwrap()).unwrap(),
            wire
        );
        for invalid in [
            json!({"kind":"hub-unlink-preview","projectId":"p","pairId":"vr"}),
            json!({"kind":"hub-unlink-preview","projectId":"p","hubPairId":"hub","confirm":true}),
            json!({"kind":"hub-unlink","projectId":"p","hubPairId":"hub"}),
        ] {
            assert!(from_value::<ReadRequest>(invalid).is_err());
        }
    }

    #[test]
    fn hub_creation_is_one_way_with_an_opaque_confirm_and_literal_source_scope() {
        let draft = json!({"projectId":"p", "peerId":"g", "name":" Pair ", "sourceSubpath":"docs/drafts", "profileId":"profile", "identityId":null, "autoSnapshot":true});
        let normalized = from_value::<HubCreateDraft>(draft.clone())
            .unwrap()
            .normalize()
            .unwrap();
        assert_eq!(normalized.name, "Pair");
        for invalid in ["../x", "a/./b", "a//b", "/a", "C:/a", "a\\b"] {
            let mut wire = draft.clone();
            wire["sourceSubpath"] = json!(invalid);
            assert_eq!(
                from_value::<HubCreateDraft>(wire).unwrap().normalize(),
                Err(HubCreateFailure::InvalidInput)
            );
        }
        let mut extra = draft;
        extra["syncDirection"] = json!("bidirectional");
        assert!(from_value::<HubCreateRequest>(json!({"kind":"prepare", "draft":extra})).is_err());
        let mut confirm = json!({"kind":"confirm", "projectId":"p", "reviewId":"r"});
        assert_eq!(
            to_value(from_value::<HubCreateRequest>(confirm.clone()).unwrap()).unwrap(),
            confirm
        );
        confirm["peerId"] = json!("different");
        assert!(from_value::<HubCreateRequest>(confirm).is_err());
    }

    #[test]
    fn hub_profile_reads_have_distinct_scope_and_cannot_request_mutation() {
        let catalog = json!({"kind":"hub-profiles", "page":2, "search":"%"});
        assert_eq!(
            to_value(from_value::<ReadRequest>(catalog.clone()).unwrap()).unwrap(),
            catalog
        );
        let impact = json!({"kind":"hub-profile-impact", "page":1, "profileId":"hub-profile"});
        assert_eq!(
            to_value(from_value::<ReadRequest>(impact.clone()).unwrap()).unwrap(),
            impact
        );
        let mut bad = impact;
        bad["confirm"] = json!(true);
        assert!(from_value::<ReadRequest>(bad).is_err());
        assert!(from_value::<ReadRequest>(
            json!({"kind":"hub-profile-impact", "page":1, "pairId":"hub-pair"})
        )
        .is_err());
        assert!(from_value::<ReadRequest>(
            json!({"kind":"hub-profile-update", "profileId":"hub-profile"})
        )
        .is_err());
    }

    #[test]
    fn hub_edit_confirm_is_bound_to_a_hub_record_and_cannot_override_the_manifest_guard() {
        let wire =
            json!({"kind":"confirm", "target":{"projectId":"p","hubPairId":"hub"}, "reviewId":"r"});
        assert_eq!(
            to_value(from_value::<HubEditRequest>(wire.clone()).unwrap()).unwrap(),
            wire
        );
        let mut extra = wire.clone();
        extra["resetManifest"] = json!(true);
        assert!(from_value::<HubEditRequest>(extra).is_err());
        let mut extra = wire;
        extra["target"]["pairId"] = json!("vr");
        assert!(from_value::<HubEditRequest>(extra).is_err());
    }

    #[test]
    fn hub_unlink_confirm_accepts_only_review_id_and_bound_hub_target() {
        let wire =
            json!({"kind":"confirm", "target":{"projectId":"p","hubPairId":"hub"}, "reviewId":"r"});
        assert_eq!(
            to_value(from_value::<HubUnlinkRequest>(wire.clone()).unwrap()).unwrap(),
            wire
        );
        let mut extra = wire.clone();
        extra["manifestEntries"] = json!(0);
        assert!(from_value::<HubUnlinkRequest>(extra).is_err());
        let mut extra = wire;
        extra["target"]["pairId"] = json!("vr");
        assert!(from_value::<HubUnlinkRequest>(extra).is_err());
    }

    #[test]
    fn metadata_contract_rejects_path_mutation_and_duplicate_labels() {
        let wire = json!({"kind":"confirm","projectId":"p","reviewId":"r"});
        let request = from_value::<MetadataRequest>(wire.clone()).unwrap();
        assert_eq!(to_value(request).unwrap(), wire);
        let mut extra = wire;
        extra["path"] = json!("/other");
        assert!(from_value::<MetadataRequest>(extra).is_err());
        let mut proposed = MetadataValues {
            name: "Project".into(),
            labels: vec!["one".into(), "one".into()],
            favorite: false,
        };
        assert_eq!(proposed.validate(), Err(MetadataFailure::InvalidLabels));
        proposed.labels.pop();
        assert_eq!(proposed.validate(), Ok(()));
    }

    #[test]
    fn relocation_prepare_accepts_only_project_and_workspace_identifiers() {
        let wire = json!({"kind":"prepare-relocation","projectId":"p","workspaceId":"w"});
        let request = from_value::<MetadataRequest>(wire.clone()).unwrap();
        assert_eq!(to_value(request).unwrap(), wire);
        for field in ["path", "canonicalFolder", "pairId", "confirm"] {
            let mut extra = wire.clone();
            extra[field] = json!("not part of relocation intent");
            assert!(from_value::<MetadataRequest>(extra).is_err(), "{field}");
        }
    }

    #[test]
    fn registration_confirmation_carries_only_an_opaque_review_id() {
        let wire = json!({"kind":"confirm","reviewId":"local-review"});
        let request = from_value::<RegistrationRequest>(wire.clone()).unwrap();
        assert_eq!(to_value(request).unwrap(), wire);
        assert!(from_value::<RegistrationRequest>(
            json!({"kind":"confirm","reviewId":"local-review","relativeFolder":"elsewhere"})
        )
        .is_err());
        assert!(from_value::<RegistrationRequest>(
            json!({"kind":"workspaces","includeDisabled":true})
        )
        .is_err());
        let draft = |folder: &str| RegistrationDraft {
            workspace_id: "workspace".into(),
            name: "Project".into(),
            relative_folder: folder.into(),
        };
        assert_eq!(draft("group/project").validate(), Ok(()));
        for invalid in [
            "/absolute",
            "../sibling",
            "nested/./project",
            "nested//project",
            "trailing/",
            "some\\windows",
        ] {
            assert_eq!(
                draft(invalid).validate(),
                Err(RegistrationFailure::InvalidFolder)
            );
        }
    }

    #[test]
    fn atlas_directory_intent_only_accepts_literal_relative_paths() {
        assert_eq!(
            atlas_directory_rule("docs/draft notes"),
            Some("docs/draft notes/**".into())
        );
        assert_eq!(atlas_directory_rule("scratch"), Some("scratch/**".into()));
        for invalid in [
            "",
            "/docs",
            "docs/",
            "docs/*",
            "docs/../x",
            "./docs",
            "docs//x",
            "docs\\x",
            "C:/docs",
            "docs\nx",
            " docs",
            "docs/ x",
        ] {
            assert_eq!(atlas_directory_rule(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn exclusion_accepts_only_a_fixed_scoped_intent() {
        let wire = json!({"scope":{"projectId":"p","pairId":"v"},"action":{"kind":"prepare"}});
        let parsed = from_value::<AtlasExcludeRequest>(wire.clone()).unwrap();
        assert_eq!(to_value(parsed).unwrap(), wire);
        for (name, value) in [
            ("exclude", json!("other/")),
            ("scope", json!("shared-profile")),
        ] {
            let mut unsafe_request = wire.clone();
            unsafe_request["action"][name] = value;
            assert!(from_value::<AtlasExcludeRequest>(unsafe_request).is_err());
        }
    }

    #[test]
    fn handoff_confirm_accepts_only_the_scoped_intent_and_opaque_id() {
        let wire = json!({
            "scope": { "projectId": "p", "pairId": "pair" },
            "action": { "kind": "confirm", "confirmationId": "approval" }
        });
        let request: AtlasHandoffRequest = from_value(wire.clone()).unwrap();
        assert_eq!(to_value(&request).unwrap(), wire);
        assert!(!request.action.accepts(&HandoffOutcome::Discarded));
        let mut extra = wire;
        extra["action"]["arguments"] = json!(["apply", "force"]);
        assert!(from_value::<AtlasHandoffRequest>(extra).is_err());
    }

    #[test]
    fn legacy_preview_json_preserves_camel_case_and_nulls() {
        let wire = json!({
            "planId":"fixture", "privateRoot":"Private/Lumen", "gitRoot":"Git/Lumen",
            "branch":null,
            "operations":[{"path":"docs/design.md", "before":null, "after":{"size":12,"mode":420}}],
            "conflicts":[], "deferred":[{"path":"scratch/tmp.md", "reason":"excluded"}]
        });
        let plan: PlanView = from_value(wire.clone()).unwrap();
        assert_eq!(to_value(plan).unwrap(), wire);
    }
}
