//! Wave 2 application composition and typed IPC DTO mapping.

use crate::adapters::protocol::{MAX_JSONL_LINE_BYTES, MAX_JSON_BYTES};
use crate::adapters::tool::{
    ProcessOutput as ProbeOutput, ProcessRequest as ProbeRequest, ProcessRunner as ProbeRunner,
    ToolHealth,
};
use crate::adapters::vr::{VrDoctor, VrStatus};
use crate::domain::sync::{DiffOptions, SyncPlan};
use crate::domain::workspace::{
    ProjectKind, WorkspacePlatform, WorkspaceRoot, WorkspaceRootType, WorkspaceScanResult,
};
use crate::domain::{ApiResult, BootstrapInfo};
use crate::error::{ApiError, ErrorCode};
use crate::events::{EventBus, TaskEvent, TaskEventType};
use crate::repositories::{
    AppSetting, AuditEntry, AuditPage, AuditQuery, GitAuthMethod, GitIdentity,
    GitIdentityRepository, PairingRepository, Project as StoredProject, ProjectIndexEntry,
    ProjectMetadataUpdate, ProjectPair, ProjectQuery as StoredProjectQuery, ProjectRepository,
    ProjectSort, RemoteBinding, RemoteBindingRepository, RemoveProjectPairPreview,
    SettingsRepository, SqliteRepository, StoredManifestEntry, StoredSyncManifest, SyncDirection,
    SyncManifestRepository, SyncProfile, Task, TaskRepository, TaskStatus, TaskTransition,
    ToolHealthStatus, ToolInstallation as StoredTool, ToolInstallationRepository,
    WorkspaceRoot as StoredWorkspaceRoot, WorkspaceRootRepository,
};
use crate::security::workspace_path::is_link_like;
use crate::services::advanced_sync::{
    advanced_confirmation_bytes, apply_bidirectional, plan_bidirectional_with_policy,
    plan_one_to_many, resolve_conflicts, stored_to_domain, AdvancedApplyRequest,
    AdvancedApplyResult, AdvancedSyncSettings, BidirectionalPlan, ConflictDecision, OneToManyPlan,
    ResolutionSet,
};
use crate::services::automation::{
    AutomationCapability, AutomationDefinition, AutomationError, AutomationRepository,
    AutomationRun, AutomationRunStatus, AutomationScheduler, FileAutomationRepository,
};
use crate::services::confirmation::{ConfirmationChallenge, ConfirmationStore};
use crate::services::diff::plan_directory_diff;
use crate::services::git_advanced::{
    CommitPlan, CommitResult, GitAdvancedService, GitWorkingTreeStatus, MultiRemotePublishPlan,
    MultiRemotePublishResult, RemotePublishMode, RemotePublishTarget,
};
use crate::services::git_network::{
    GitNetworkOperation, GitNetworkPreview, GitNetworkResult, GitNetworkService,
};
use crate::services::git_remote::{
    GitRemote, GitRemoteService, RemoteIdentitySummary, RemoteProviderKind,
};
use crate::services::process_runner::{
    ProcessRequest, ProcessRunner, StreamMode, TokioProcessRunner,
};
use crate::services::safe_write::create_private_dir;
use crate::services::snapshot_catalog::{
    self, SnapshotDetail as CatalogSnapshotDetail, SnapshotQuery, SnapshotRecord,
};
use crate::services::sync_plan::{create_bound_sync_plan, SyncPlanContext};
use crate::services::tool_registry::{DiscoveryConfig, ToolInstallation, ToolRegistry, TOOL_NAMES};
use crate::services::transform_workflow::{
    controlled_workflow_registry, execute_transform_workflow, plan_transform_workflow,
    workflow_confirmation_bytes, TransformWorkflowExecution, TransformWorkflowPlan,
    WorkflowCommandSpec, WorkflowExecutionRequest,
};
use crate::services::workspace::{ScanCancellationToken, WorkspaceScanner};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

mod acf_context;
mod atlas_directory;
pub(crate) mod atlas_hub_create;
pub(crate) mod atlas_hub_edit;
pub(crate) mod atlas_hub_unlink;
pub(crate) mod atlas_metadata;
pub(crate) mod atlas_profile_create;
pub(crate) mod atlas_read;
pub(crate) mod atlas_registration;
pub(crate) mod exclude;
mod local_git_identity;
mod local_tools;
mod relay_author;
pub(crate) mod relay_handoff;
pub use relay_author::{AuthorReadout, AuthorRequest};
mod relay_read;
mod relay_route;
pub use relay_handoff::{HandoffReadout, HandoffRequest};
pub use relay_route::{RouteReadout, RouteRequest};
mod relay_account;
pub use relay_account::{AccountRemovalReadout, AccountRemovalRequest};
mod relay_account_save;
pub use relay_account_save::{AccountSaveReadout, AccountSaveRequest};
mod vc_analysis;
mod vv_preview;
pub use local_git_identity::LocalGitIdentity;
pub use local_tools::LocalOutput;
pub use relay_read::{RelayRead, RelayReadout};
pub use vc_analysis::VcAssessment;
pub use vv_preview::{SaveOutcome, SaveReview, VvSavePreview};

#[derive(Clone)]
pub struct AppState {
    repository: Arc<SqliteRepository>,
    process_runner: Arc<TokioProcessRunner>,
    events: EventBus,
    active_requests: Arc<Mutex<HashMap<String, Uuid>>>,
    vibe_home: PathBuf,
    isolated_vr_home: Option<PathBuf>,
    registration_reviews: Arc<atlas_registration::RegistrationReviews>,
    metadata_reviews: Arc<atlas_metadata::MetadataReviews>,
    hub_unlink_reviews: Arc<atlas_hub_unlink::HubUnlinkReviews>,
    hub_create_reviews: Arc<atlas_hub_create::HubCreateReviews>,
    hub_edit_reviews: Arc<atlas_hub_edit::HubEditReviews>,
    profile_create_reviews: Arc<atlas_profile_create::ProfileCreateReviews>,
    safety_snapshot_root: PathBuf,
    confirmations: Arc<ConfirmationStore>,
    exclude_confirmations: Arc<crate::services::workbench::ExcludeConfirmations>,
    handoff_sessions: Arc<relay_handoff::HandoffSessions>,
    author_sessions: Arc<relay_author::AuthorSessions>,
    route_sessions: Arc<relay_route::RouteSessions>,
    account_removal_session: Arc<relay_account::AccountRemovalSession>,
    account_save_session: Arc<relay_account_save::AccountSaveSession>,
    vv_save_confirmations: Arc<vv_preview::SaveConfirmations>,
    local_tools: Arc<crate::services::local_tools::LocalTools>,
    automation: Arc<FileAutomationRepository>,
    automation_scheduler: Arc<AutomationScheduler<FileAutomationRepository>>,
    advanced_plans: Arc<Mutex<HashMap<String, BidirectionalPlan>>>,
    startup_sync_recovery: Vec<SyncRecoveryNotice>,
    recovery_worker: Arc<crate::services::recovery_worker::RecoveryWorker>,
    git_commit_plans: Arc<Mutex<HashMap<String, CommitPlan>>>,
    git_publish_plans: Arc<Mutex<HashMap<String, MultiRemotePublishPlan>>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryReviewResult {
    pub entries: Vec<crate::services::sync_reconcile::EntryReview>,
    pub manifest_state: crate::services::manifest_recovery::ManifestState,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRecoveryNotice {
    pub pair_id: String,
    pub project_id: String,
    pub state: String,
    pub pending_records: usize,
    pub record_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub version: Option<String>,
    pub protocol_version: Option<String>,
    pub health: String,
    pub capabilities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolDisplayError>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolDisplayError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VrOverview {
    pub status: VrStatus,
    pub doctor: VrDoctor,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VrSyncPreviewRequest {
    pub pair_id: String,
    pub direction: String,
    #[serde(default)]
    pub delete: bool,
    #[serde(default)]
    pub allow_sensitive: bool,
    #[serde(default)]
    pub excludes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo {
    pub id: String,
    pub title: String,
    pub tool_id: String,
    pub status: TaskStatus,
    pub progress: u8,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolDisplayError>,
    pub logs: Vec<TaskLogEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskLogEntry {
    pub id: String,
    pub timestamp: String,
    pub level: String,
    pub message: String,
    pub redacted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub vibe_home: String,
    pub allowed_tool_paths: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiSettingsUpdate {
    pub theme: String,
    pub locale: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiSettings {
    pub theme: String,
    pub locale: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRootInput {
    pub name: String,
    #[serde(rename = "type")]
    pub root_type: WorkspaceRootType,
    pub path: String,
    pub platform: WorkspacePlatform,
    pub scan_depth: u8,
    pub follow_symlinks: bool,
    pub exclude_patterns: Vec<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceImpact {
    pub summary: String,
    pub affected_projects: u64,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScan {
    pub task_id: String,
    pub workspace_root_id: String,
    pub status: String,
    pub progress: u8,
    pub discovered: u64,
    pub indexed: u64,
    pub skipped: u64,
    pub warnings: Vec<crate::domain::ApiWarning>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectListQuery {
    pub search: Option<String>,
    pub workspace_root_id: Option<String>,
    pub kind: Option<String>,
    pub label: Option<String>,
    pub favorite: Option<bool>,
    pub hidden: Option<bool>,
    pub status: Option<String>,
    pub sort: Option<String>,
    pub descending: Option<bool>,
    pub page: u64,
    pub page_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedProject {
    pub id: String,
    pub workspace_root_id: String,
    pub name: String,
    pub path: String,
    pub kind: String,
    pub labels: Vec<String>,
    pub favorite: bool,
    pub hidden: bool,
    pub status: String,
    pub manually_configured: bool,
    pub last_modified_at: Option<String>,
    pub last_indexed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedProjectPage {
    pub items: Vec<IndexedProject>,
    pub page: u64,
    pub page_size: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfigurationInput {
    pub workspace_root_id: String,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPairInput {
    pub name: String,
    pub private_project_id: String,
    pub source_subpath: Option<String>,
    pub git_project_id: String,
    pub sync_direction: SyncDirection,
    pub sync_profile_id: String,
    pub default_git_identity_id: Option<String>,
    pub auto_snapshot_before_sync: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitIdentityInput {
    pub name: String,
    pub provider: String,
    pub host: String,
    pub username: Option<String>,
    pub email: Option<String>,
    pub auth_method: GitAuthMethod,
    pub credential_reference: Option<String>,
    pub ssh_host_alias: Option<String>,
    pub commit_author_name: Option<String>,
    pub commit_author_email: Option<String>,
    pub signing_method: crate::repositories::SigningMethod,
    pub signing_key_reference: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubAuthorizationResult {
    pub login: String,
    pub host: String,
    pub auth_method: GitAuthMethod,
    pub helper: String,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProfileInput {
    pub name: String,
    pub include_rules: Vec<String>,
    pub exclude_rules: Vec<String>,
    pub sensitive_rules: Vec<String>,
    pub required_rules: Vec<String>,
    pub preserved_rules: Vec<String>,
    pub forbidden_rules: Vec<String>,
    pub delete_policy: String,
    pub symlink_policy: String,
    pub line_ending_policy: String,
    pub permission_policy: String,
    pub pre_hooks: Vec<String>,
    pub post_hooks: Vec<String>,
    pub version: Option<u64>,
}

impl AppState {
    pub fn open(data_dir: PathBuf, vibe_home: PathBuf) -> Result<Self, ApiError> {
        Self::open_state(data_dir, vibe_home, None)
    }

    pub fn open_atlas(data_dir: PathBuf) -> Result<Self, ApiError> {
        let vr_home = data_dir.join("vr");
        Self::open_state(data_dir.clone(), data_dir, Some(vr_home))
    }

    fn open_state(
        data_dir: PathBuf,
        vibe_home: PathBuf,
        isolated_vr_home: Option<PathBuf>,
    ) -> Result<Self, ApiError> {
        let recover_on_startup = isolated_vr_home.is_none();
        std::fs::create_dir_all(&data_dir).map_err(|_| {
            api_error(
                ErrorCode::IoError,
                "Application data directory could not be initialized.",
                true,
            )
        })?;
        let repository = SqliteRepository::open(data_dir.join("vibegui.sqlite3"))
            .map_err(|_| database_error())?;
        let automation =
            FileAutomationRepository::open(data_dir.join("automation.json")).map_err(|_| {
                api_error(
                    ErrorCode::IoError,
                    "Automation storage could not be opened.",
                    false,
                )
            })?;
        let automation = Arc::new(automation);
        let automation_scheduler = Arc::new(AutomationScheduler::new(automation.clone()));
        if recover_on_startup {
            let _ = automation_scheduler.recover_after_restart(now_ms());
        }
        let safety_snapshot_root = data_dir.join("safety-snapshots");
        if !safety_snapshot_root.exists() {
            create_private_dir(&safety_snapshot_root).map_err(|_| {
                api_error(
                    ErrorCode::IoError,
                    "Cannot provision safety snapshot storage.",
                    false,
                )
            })?;
        }
        let metadata = std::fs::symlink_metadata(&safety_snapshot_root).map_err(|_| {
            api_error(
                ErrorCode::IoError,
                "Safety snapshot storage unavailable.",
                false,
            )
        })?;
        if crate::security::workspace_path::is_link_like(&metadata) || !metadata.is_dir() {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Unsafe safety snapshot storage.",
                false,
            ));
        }
        let safety_snapshot_root = safety_snapshot_root.canonicalize().map_err(|_| {
            api_error(
                ErrorCode::IoError,
                "Safety snapshot storage unavailable.",
                false,
            )
        })?;
        let mut state = Self {
            repository: Arc::new(repository),
            process_runner: Arc::new(TokioProcessRunner::default()),
            events: EventBus::default(),
            active_requests: Arc::new(Mutex::new(HashMap::new())),
            vibe_home,
            isolated_vr_home,
            registration_reviews: Default::default(),
            metadata_reviews: Default::default(),
            hub_unlink_reviews: Default::default(),
            hub_create_reviews: Default::default(),
            hub_edit_reviews: Default::default(),
            profile_create_reviews: Default::default(),
            safety_snapshot_root,
            confirmations: Arc::new(ConfirmationStore::default()),
            exclude_confirmations: Default::default(),
            handoff_sessions: Default::default(),
            author_sessions: Default::default(),
            route_sessions: Default::default(),
            account_removal_session: Default::default(),
            account_save_session: Default::default(),
            vv_save_confirmations: Default::default(),
            local_tools: Arc::new(crate::services::local_tools::LocalTools::new(
                data_dir.join("local-tools"),
            )),
            automation,
            automation_scheduler,
            advanced_plans: Arc::new(Mutex::new(HashMap::new())),
            startup_sync_recovery: Vec::new(),
            recovery_worker: Arc::new(Default::default()),
            git_commit_plans: Arc::new(Mutex::new(HashMap::new())),
            git_publish_plans: Arc::new(Mutex::new(HashMap::new())),
        };
        if recover_on_startup {
            state.recover_interrupted_tasks()?;
            state.startup_sync_recovery = state.inspect_sync_recovery()?;
        }
        Ok(state)
    }

    pub fn events(&self) -> &EventBus {
        &self.events
    }

    pub fn app_info(&self) -> ApiResult<BootstrapInfo> {
        success(BootstrapInfo {
            app_name: "VibeHub".to_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol_version: "1.0".to_owned(),
        })
    }

    pub fn list_tools(&self) -> ApiResult<Vec<ToolInfo>> {
        match self.repository.list_tools() {
            Ok(stored) => success(merge_stored_tools(stored)),
            Err(_) => failure(database_error()),
        }
    }

    pub async fn refresh_tools(&self, tool_id: Option<String>) -> ApiResult<Vec<ToolInfo>> {
        if tool_id
            .as_deref()
            .is_some_and(|tool_id| !TOOL_NAMES.contains(&tool_id))
        {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "The requested tool is not registered.",
                false,
            ));
        }

        let task = match self.create_refresh_task(tool_id.as_deref()) {
            Ok(task) => task,
            Err(error) => return failure(error),
        };
        if let Err(error) = self.transition_task(&task.id, TaskStatus::Running, 0.05, None) {
            return failure(error);
        }

        let bridge = ProductionProbeRunner {
            runner: self.process_runner.clone(),
            active_requests: self.active_requests.clone(),
            task_id: task.id.clone(),
        };
        let registry = ToolRegistry::new(&bridge, self.discovery_config());
        let discovered = match tool_id.as_deref() {
            Some(name) => vec![registry.refresh_tool(name).await],
            None => registry.refresh().await,
        };

        if self.task_status(&task.id) == Some(TaskStatus::Cancelled) {
            return self.list_tools();
        }
        self.publish_task_progress(&task.id, 75);

        for tool in &discovered {
            let Some(stored) = stored_tool(tool) else {
                continue;
            };
            if self.repository.upsert_tool(&stored).is_err() {
                let error = database_error();
                let _ = self.fail_task(&task.id, error.code);
                return failure(error);
            }
        }

        if self.task_status(&task.id) != Some(TaskStatus::Cancelled) {
            if let Err(error) = self.transition_task(&task.id, TaskStatus::Succeeded, 1.0, None) {
                return failure(error);
            }
        }
        self.list_tools()
    }

    pub fn tool_capabilities(&self, tool_id: &str) -> ApiResult<Vec<String>> {
        if !TOOL_NAMES.contains(&tool_id) {
            return failure(api_error(ErrorCode::NotFound, "Tool was not found.", false));
        }
        match self.repository.get_tool(tool_id) {
            Ok(Some(tool)) => success(tool.capabilities),
            Ok(None) => success(Vec::new()),
            Err(_) => failure(database_error()),
        }
    }

    pub fn list_tasks(&self) -> ApiResult<Vec<TaskInfo>> {
        match self.repository.list_tasks() {
            Ok(tasks) => success(tasks.into_iter().map(task_info).collect()),
            Err(_) => failure(database_error()),
        }
    }

    pub fn get_task(&self, task_id: &str) -> ApiResult<TaskInfo> {
        match self.repository.get_task(task_id) {
            Ok(Some(task)) => success(task_info(task)),
            Ok(None) => failure(api_error(ErrorCode::NotFound, "Task was not found.", false)),
            Err(_) => failure(database_error()),
        }
    }

    pub fn list_audit_entries(&self, query: AuditQuery) -> ApiResult<AuditPage> {
        match self.repository.list_audit_entries(&query) {
            Ok(page) => success(page),
            Err(_) => failure(database_error()),
        }
    }

    pub fn cancel_task(&self, task_id: &str) -> ApiResult<TaskInfo> {
        let current = match self.repository.get_task(task_id) {
            Ok(Some(task)) => task,
            Ok(None) => {
                return failure(api_error(ErrorCode::NotFound, "Task was not found.", false))
            }
            Err(_) => return failure(database_error()),
        };
        if !matches!(
            current.status,
            TaskStatus::Queued | TaskStatus::Running | TaskStatus::WaitingConfirmation
        ) {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "Task cannot be cancelled in its current state.",
                false,
            ));
        }
        if let Some(request_id) = self
            .active_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(task_id)
            .copied()
        {
            self.process_runner.cancel(request_id);
        }
        match self.transition_task(
            task_id,
            TaskStatus::Cancelled,
            current.progress,
            Some("PROCESS_CANCELLED".to_owned()),
        ) {
            Ok(task) => success(task_info(task)),
            Err(error) => failure(error),
        }
    }

    pub fn get_settings(&self) -> ApiResult<AppSettings> {
        let mut paths = vec![self.vibe_home.join("bin").to_string_lossy().into_owned()];
        if let Some(path) = env::var_os("PATH") {
            paths.extend(env::split_paths(&path).map(|item| item.to_string_lossy().into_owned()));
        }
        paths.sort();
        paths.dedup();
        success(AppSettings {
            vibe_home: self.vibe_home.to_string_lossy().into_owned(),
            allowed_tool_paths: paths,
        })
    }

    pub fn update_ui_settings(&self, update: UiSettingsUpdate) -> ApiResult<UiSettings> {
        if !matches!(update.theme.as_str(), "system" | "light" | "dark")
            || !matches!(update.locale.as_str(), "zh-CN" | "en")
        {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "Unsupported UI settings value.",
                false,
            ));
        }
        let timestamp = now_rfc3339();
        for (key, value) in [
            ("ui.theme", Value::String(update.theme.clone())),
            ("ui.locale", Value::String(update.locale.clone())),
        ] {
            if self
                .repository
                .upsert_setting(&AppSetting {
                    key: key.to_owned(),
                    value,
                    updated_at: timestamp.clone(),
                })
                .is_err()
            {
                return failure(database_error());
            }
        }
        success(UiSettings {
            theme: update.theme,
            locale: update.locale,
        })
    }

    pub fn list_workspace_roots(&self) -> ApiResult<Vec<WorkspaceRoot>> {
        match self.repository.list_workspace_roots() {
            Ok(roots) => success(roots.into_iter().map(workspace_root_dto).collect()),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn preview_workspace_root(
        &self,
        input: WorkspaceRootInput,
        editing_id: Option<&str>,
    ) -> ApiResult<WorkspaceImpact> {
        let path = match resolve_workspace_path(&input.path) {
            Ok(path) => path,
            Err(error) => return failure(error),
        };
        if let Err(error) = validate_workspace_input(&input, &path) {
            return failure(error);
        }
        let key = workspace_path_key(&path);
        let roots = match self.repository.list_workspace_roots() {
            Ok(roots) => roots,
            Err(error) => return failure(error.to_api_error()),
        };
        if roots
            .iter()
            .any(|root| Some(root.id.as_str()) != editing_id && root.path_key == key)
        {
            return failure(api_error(
                ErrorCode::Conflict,
                "Workspace path is already registered.",
                false,
            ));
        }
        let affected_projects = match editing_id {
            Some(id) => match self.repository.count_projects_for_workspace_root(id) {
                Ok(count) => count,
                Err(error) => return failure(error.to_api_error()),
            },
            None => 0,
        };
        success(WorkspaceImpact {
            summary: if editing_id.is_some() {
                "Updating this root may require its projects to be re-indexed.".to_owned()
            } else {
                "The selected directory will be scanned within its canonical boundary.".to_owned()
            },
            affected_projects,
            paths: vec![path.to_string_lossy().into_owned()],
        })
    }

    pub fn create_workspace_root(&self, input: WorkspaceRootInput) -> ApiResult<WorkspaceRoot> {
        if let ApiResult::Failure { error, .. } = self.preview_workspace_root(input.clone(), None) {
            return failure(error);
        }
        let path = match resolve_workspace_path(&input.path) {
            Ok(path) => path,
            Err(error) => return failure(error),
        };
        let now = now_rfc3339();
        let stored =
            stored_workspace_root(Uuid::new_v4().to_string(), input, path, now.clone(), now);
        match self.repository.create_workspace_root(&stored) {
            Ok(()) => success(workspace_root_dto(stored)),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn update_workspace_root(
        &self,
        id: &str,
        input: WorkspaceRootInput,
    ) -> ApiResult<WorkspaceRoot> {
        let current = match self.repository.get_workspace_root(id) {
            Ok(Some(root)) => root,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Workspace root was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        if let ApiResult::Failure { error, .. } =
            self.preview_workspace_root(input.clone(), Some(id))
        {
            return failure(error);
        }
        let path = match resolve_workspace_path(&input.path) {
            Ok(path) => path,
            Err(error) => return failure(error),
        };
        let mut stored = stored_workspace_root(
            id.to_owned(),
            input,
            path,
            current.created_at,
            now_rfc3339(),
        );
        // Preserve scan metadata when only workspace configuration changes.
        // The repository will rebase indexed project paths if the root path
        // changed; the next scan then reconciles them with the filesystem.
        stored.last_scanned_at = current.last_scanned_at;
        match self.repository.update_workspace_root(&stored) {
            Ok(()) => success(workspace_root_dto(stored)),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn delete_workspace_root(&self, id: &str) -> ApiResult<WorkspaceImpact> {
        let root = match self.repository.get_workspace_root(id) {
            Ok(Some(root)) => root,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Workspace root was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let affected = match self.repository.count_projects_for_workspace_root(id) {
            Ok(count) => count,
            Err(error) => return failure(error.to_api_error()),
        };
        match self.repository.delete_workspace_root(id) {
            Ok(true) => success(WorkspaceImpact {
                summary: "The root registration was removed; project files were not deleted."
                    .to_owned(),
                affected_projects: affected,
                paths: vec![root.path],
            }),
            Ok(false) => failure(api_error(
                ErrorCode::NotFound,
                "Workspace root was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn scan_workspace_root(&self, id: &str) -> ApiResult<WorkspaceScan> {
        let stored = match self.repository.get_workspace_root(id) {
            Ok(Some(root)) => root,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Workspace root was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let root = workspace_root_dto(stored);
        let cancellation = ScanCancellationToken::new();
        let result = match WorkspaceScanner::default().scan(&root, &cancellation) {
            Ok(result) => result,
            Err(_) => {
                return failure(api_error(
                    ErrorCode::SecurityBlocked,
                    "Workspace scan was blocked by path policy.",
                    false,
                ))
            }
        };
        let indexed_at = now_rfc3339();
        let entries = result
            .projects
            .iter()
            .map(|project| ProjectIndexEntry {
                id: project
                    .id
                    .clone()
                    .unwrap_or_else(|| Uuid::new_v4().to_string()),
                workspace_root_id: id.to_owned(),
                name: project.name.clone(),
                path: project.path.to_string_lossy().into_owned(),
                path_key: workspace_path_key(&project.path),
                kind: project_kind_name(project.kind).to_owned(),
                last_modified_at: project.last_modified_at.map(millis_to_rfc3339),
            })
            .collect::<Vec<_>>();
        let stats = match self
            .repository
            .apply_project_index(id, &entries, &indexed_at, &|| false)
        {
            Ok(stats) => stats,
            Err(error) => return failure(error.to_api_error()),
        };
        let scanned_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        if let Err(error) =
            self.repository
                .set_workspace_last_scanned_at(id, scanned_at, &indexed_at)
        {
            return failure(error.to_api_error());
        }
        success(WorkspaceScan {
            task_id: Uuid::new_v4().to_string(),
            workspace_root_id: id.to_owned(),
            status: "completed".to_owned(),
            progress: 100,
            discovered: result.projects.len() as u64,
            indexed: stats.new + stats.updated + stats.unchanged,
            skipped: result.stats.skipped,
            warnings: result
                .warnings
                .into_iter()
                .map(|warning| crate::domain::ApiWarning {
                    code: warning.code,
                    message: warning.message,
                    details: None,
                })
                .collect(),
        })
    }

    pub fn list_projects(&self, query: ProjectListQuery) -> ApiResult<IndexedProjectPage> {
        let page = query.page.max(1);
        let page_size = query.page_size.clamp(1, 100);
        let missing = match query.status.as_deref() {
            Some("missing" | "offline") => Some(true),
            Some("ready") => Some(false),
            Some(_) => {
                return failure(api_error(
                    ErrorCode::InvalidArgument,
                    "Project status filter is not supported.",
                    false,
                ))
            }
            None => None,
        };
        let sort = match query.sort.as_deref() {
            None | Some("name") => ProjectSort::Name,
            Some("last_modified") => ProjectSort::LastModified,
            Some(_) => {
                return failure(api_error(
                    ErrorCode::InvalidArgument,
                    "Project sort option is not supported.",
                    false,
                ))
            }
        };
        let stored_query = StoredProjectQuery {
            search: query.search,
            workspace_root_id: query.workspace_root_id,
            kind: query.kind,
            label: query.label,
            favorite: query.favorite,
            hidden: Some(query.hidden.unwrap_or(false)),
            missing,
            sort,
            descending: query.descending.unwrap_or(false),
            offset: (page - 1) * page_size,
            limit: page_size,
        };
        match self.repository.list_projects(&stored_query) {
            Ok(result) => success(IndexedProjectPage {
                items: result.items.into_iter().map(indexed_project_dto).collect(),
                page,
                page_size,
                total: result.total,
            }),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn get_project(&self, id: &str) -> ApiResult<IndexedProject> {
        match self.repository.get_project(id) {
            Ok(Some(project)) => success(indexed_project_dto(project)),
            Ok(None) => failure(api_error(
                ErrorCode::NotFound,
                "Project was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn create_safety_snapshot(&self, project_id: &str, request_id: &str) -> ApiResult<String> {
        let result = (|| {
            if Uuid::parse_str(request_id).is_err() {
                return Err(api_error(
                    ErrorCode::InvalidArgument,
                    "Invalid snapshot request ID.",
                    false,
                ));
            }
            let Some(worker) = self.recovery_worker.begin(request_id) else {
                return Err(api_error(
                    ErrorCode::Conflict,
                    "Snapshot or recovery worker is busy.",
                    true,
                ));
            };
            let project = self
                .repository
                .get_project(project_id)
                .map_err(|e| e.to_api_error())?
                .ok_or_else(|| api_error(ErrorCode::NotFound, "Project not found.", false))?;
            let target = std::fs::canonicalize(project.path).map_err(|_| {
                api_error(ErrorCode::IoError, "Snapshot project unavailable.", false)
            })?;
            let _lease = crate::services::sync_lock::acquire(&[&target]).map_err(|_| {
                api_error(
                    ErrorCode::Conflict,
                    "Snapshot resource is busy or unavailable.",
                    false,
                )
            })?;
            let storage = self
                .safety_snapshot_root
                .join(blake3::hash(project_id.as_bytes()).to_hex().as_str());
            if !storage.exists() {
                create_private_dir(&storage).map_err(|_| {
                    api_error(
                        ErrorCode::IoError,
                        "Cannot provision project snapshot storage.",
                        false,
                    )
                })?;
                crate::services::safe_write::sync_directory(&self.safety_snapshot_root).map_err(
                    |_| {
                        api_error(
                            ErrorCode::IoError,
                            "Snapshot storage persistence failed.",
                            false,
                        )
                    },
                )?;
            }
            let provider = crate::services::pre_sync_snapshot::DiskSnapshot {
                storage_root: storage,
            };
            let directory = provider.capture_cancellable(&target, request_id, &|| worker.cancelled()).map_err(|e| api_error(if e.kind() == std::io::ErrorKind::Interrupted { ErrorCode::ProcessCancelled } else { ErrorCode::SecurityBlocked }, "Snapshot could not complete; partial material may remain. Project files were not changed.", false))?;
            Ok(directory
                .file_name()
                .expect("snapshot basename")
                .to_string_lossy()
                .into_owned())
        })();
        match result {
            Ok(id) => success(id),
            Err(e) => failure(e),
        }
    }

    pub fn verify_safety_snapshot(
        &self,
        project_id: &str,
        record_id: &str,
        request_id: &str,
    ) -> ApiResult<crate::services::pre_sync_snapshot::VerifiedSnapshotSummary> {
        let result = (|| {
            if Uuid::parse_str(request_id).is_err()
                || record_id
                    .strip_prefix("snapshot-")
                    .is_none_or(|id| Uuid::parse_str(id).is_err())
            {
                return Err(api_error(
                    ErrorCode::InvalidArgument,
                    "Invalid snapshot identifier.",
                    false,
                ));
            }
            let Some(worker) = self.recovery_worker.begin(request_id) else {
                return Err(api_error(
                    ErrorCode::Conflict,
                    "Snapshot or recovery worker is busy.",
                    true,
                ));
            };
            let project = self
                .repository
                .get_project(project_id)
                .map_err(|e| e.to_api_error())?
                .ok_or_else(|| api_error(ErrorCode::NotFound, "Project not found.", false))?;
            let target = std::fs::canonicalize(project.path).map_err(|_| {
                api_error(ErrorCode::IoError, "Snapshot project unavailable.", false)
            })?;
            let _lease = crate::services::sync_lock::acquire(&[&target]).map_err(|_| {
                api_error(ErrorCode::Conflict, "Snapshot resource unavailable.", false)
            })?;
            let storage = self
                .safety_snapshot_root
                .join(blake3::hash(project_id.as_bytes()).to_hex().as_str());
            let directory = storage.join(record_id);
            crate::services::pre_sync_snapshot::DiskSnapshot {
                storage_root: storage,
            }
            .verify(&directory, &target, &|| worker.cancelled())
            .map_err(|e| {
                api_error(
                    if e.kind() == std::io::ErrorKind::Interrupted {
                        ErrorCode::ProcessCancelled
                    } else {
                        ErrorCode::SecurityBlocked
                    },
                    "Snapshot verification cancelled or failed. No restore authorized.",
                    false,
                )
            })
        })();
        match result {
            Ok(value) => success(value),
            Err(e) => failure(e),
        }
    }

    pub fn list_safety_snapshots(&self, project_id: &str) -> ApiResult<Vec<String>> {
        let result = (|| {
            self.repository
                .get_project(project_id)
                .map_err(|e| e.to_api_error())?
                .ok_or_else(|| api_error(ErrorCode::NotFound, "Project not found.", false))?;
            let storage = self
                .safety_snapshot_root
                .join(blake3::hash(project_id.as_bytes()).to_hex().as_str());
            crate::services::pre_sync_snapshot::list_record_ids(&storage).map_err(|_| {
                api_error(
                    ErrorCode::SecurityBlocked,
                    "Snapshot catalog unavailable; no safety clearance implied.",
                    false,
                )
            })
        })();
        match result {
            Ok(ids) => success(ids),
            Err(e) => failure(e),
        }
    }

    pub fn list_snapshots(&self, query: SnapshotQuery) -> ApiResult<Vec<SnapshotRecord>> {
        let project_query = StoredProjectQuery {
            hidden: Some(false),
            missing: Some(false),
            limit: 1000,
            ..StoredProjectQuery::default()
        };
        let projects = if let Some(id) = query.project_id.as_deref() {
            match self.repository.get_project(id) {
                Ok(project) => project.into_iter().collect(),
                Err(error) => return failure(error.to_api_error()),
            }
        } else {
            match self.repository.list_projects(&project_query) {
                Ok(page) => page.items,
                Err(error) => return failure(error.to_api_error()),
            }
        };
        let (records, warnings) = snapshot_catalog::list(&projects, &query);
        ApiResult::Success {
            ok: true,
            data: records,
            warnings,
            request_id: Uuid::new_v4().to_string(),
        }
    }

    pub fn diagnose_vv_catalog(
        &self,
        project_id: &str,
    ) -> ApiResult<snapshot_catalog::CatalogDiagnosis> {
        match self.repository.get_project(project_id) {
            Ok(Some(project)) if !project.hidden && !project.missing => {
                success(snapshot_catalog::diagnose(&project))
            }
            Ok(_) => failure(api_error(
                ErrorCode::NotFound,
                "Project was not found or is unavailable.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn get_snapshot(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> ApiResult<CatalogSnapshotDetail> {
        let project = match self.repository.get_project(project_id) {
            Ok(Some(project)) if !project.hidden && !project.missing => project,
            Ok(Some(_)) | Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Project was not found or is unavailable.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        match snapshot_catalog::get(&project, snapshot_id) {
            Ok(detail) => success(detail),
            Err(error) => failure(error),
        }
    }

    pub fn set_project_favorite(&self, id: &str, favorite: bool) -> ApiResult<IndexedProject> {
        let update = ProjectMetadataUpdate {
            favorite: Some(favorite),
            ..ProjectMetadataUpdate::default()
        };
        match self
            .repository
            .update_project_metadata(id, &update, &now_rfc3339())
        {
            Ok(Some(project)) => success(indexed_project_dto(project)),
            Ok(None) => failure(api_error(
                ErrorCode::NotFound,
                "Project was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn update_project(
        &self,
        id: &str,
        input: ProjectConfigurationInput,
    ) -> ApiResult<IndexedProject> {
        let existing = match self.repository.get_project(id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        if existing.workspace_root_id != input.workspace_root_id {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "A project edit cannot change its Workspace root.",
                false,
            ));
        }
        let path = match self.validate_project_child_path(&input.workspace_root_id, &input.path) {
            Ok(path) => path,
            Err(error) => return failure(error),
        };
        let scan_base = PathBuf::from(&existing.scan_path_key);
        let canonical_scan_base = fs::canonicalize(&scan_base).unwrap_or(scan_base);
        if !path.starts_with(&canonical_scan_base) {
            return failure(api_error(
                ErrorCode::SecurityBlocked,
                "An edited project folder must stay inside its originally scanned project path.",
                false,
            ));
        }
        let name = input.name.trim();
        if name.is_empty() {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "Project name must not be empty.",
                false,
            ));
        }
        let display_path = path.to_string_lossy().into_owned();
        match self.repository.update_project_configuration(
            id,
            name,
            &display_path,
            &workspace_path_key(&path),
            &now_rfc3339(),
        ) {
            Ok(Some(project)) => success(indexed_project_dto(project)),
            Ok(None) => failure(api_error(
                ErrorCode::NotFound,
                "Project was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn add_project(&self, input: ProjectConfigurationInput) -> ApiResult<IndexedProject> {
        let path = match self.validate_project_child_path(&input.workspace_root_id, &input.path) {
            Ok(path) => path,
            Err(error) => return failure(error),
        };
        let project = match Self::registered_project(input, &path) {
            Ok(project) => project,
            Err(error) => return failure(error),
        };
        match self.repository.create_project(&project) {
            Ok(()) => success(indexed_project_dto(project)),
            Err(error) => failure(error.to_api_error()),
        }
    }

    fn registered_project(
        input: ProjectConfigurationInput,
        path: &Path,
    ) -> Result<StoredProject, ApiError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Project name must not be empty.",
                false,
            ));
        }
        let now = now_rfc3339();
        let display_path = path.to_string_lossy().into_owned();
        let path_key = workspace_path_key(path);
        let kind = if path.join(".git").exists() && path.join(".v-cli").exists() {
            "git_and_vv"
        } else if path.join(".git").exists() {
            "git"
        } else if path.join(".v-cli").exists() {
            "vv"
        } else {
            "plain"
        };
        Ok(StoredProject {
            id: Uuid::new_v4().to_string(),
            workspace_root_id: input.workspace_root_id,
            name: name.to_owned(),
            path: display_path,
            path_key: path_key.clone(),
            kind: kind.to_owned(),
            labels: Vec::new(),
            favorite: false,
            missing: false,
            hidden: false,
            manually_configured: true,
            scan_path_key: path_key,
            last_modified_at: None,
            last_indexed_at: Some(now.clone()),
            size_bytes: None,
            git_status: None,
            vv_status: None,
            remote_status: None,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub async fn initialize_project(&self, id: &str, target: &str) -> ApiResult<IndexedProject> {
        if !matches!(target, "git" | "vibeversion") {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "Project initialization target is not supported.",
                false,
            ));
        }
        let project = match self.repository.get_project(id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let workspace = match self
            .repository
            .get_workspace_root(&project.workspace_root_id)
        {
            Ok(Some(workspace)) => workspace,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "The project's Workspace was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let target_allowed = matches!(
            (target, workspace.root_type.as_str()),
            ("git", "git") | ("vibeversion", "private")
        );
        if !target_allowed {
            return failure(api_error(
                ErrorCode::SecurityBlocked,
                if target == "git" {
                    "Git initialization is available only for projects in a Git Workspace."
                } else {
                    "VibeVersion initialization is available only for projects in a Private Workspace."
                },
                false,
            ));
        }
        let has_git = matches!(project.kind.as_str(), "git" | "git_and_vv");
        let has_vibeversion = matches!(project.kind.as_str(), "vv" | "git_and_vv");
        let project_path = PathBuf::from(&project.path);
        if target == "vibeversion" && has_vibeversion {
            return failure(api_error(
                ErrorCode::Conflict,
                format!("{target} initialization has already been completed."),
                false,
            ));
        }
        if !project_path.is_dir() {
            return failure(api_error(
                ErrorCode::PathInvalid,
                "Project folder is unavailable.",
                false,
            ));
        }

        if target == "git" {
            let targets = match git_repository_targets(&project_path) {
                Ok(value) => value,
                Err(error) => return failure(error),
            };
            let pending = targets
                .into_iter()
                .filter(|path| !path.join(".git").exists())
                .collect::<Vec<_>>();
            if pending.is_empty() {
                return failure(api_error(
                    ErrorCode::Conflict,
                    "Git initialization has already been completed for every folder under repositories.",
                    false,
                ));
            }
            for repository in pending {
                if let Err(error) = self
                    .run_project_init_tool("git", vec![OsString::from("init")], &repository, false)
                    .await
                {
                    return failure(error);
                }
            }
        } else {
            let request_id = Uuid::new_v4();
            let arguments = vec![
                OsString::from("init"),
                OsString::from("--project"),
                project_path.as_os_str().to_owned(),
                OsString::from("--request-id"),
                OsString::from(request_id.to_string()),
                OsString::from("--non-interactive"),
                OsString::from("--no-color"),
                OsString::from("--json"),
            ];
            if let Err(error) = self
                .run_project_init_tool("vv", arguments, &project_path, true)
                .await
            {
                return failure(error);
            }
        }

        let kind = match (target, has_git, has_vibeversion) {
            ("git", _, true) | ("vibeversion", true, _) => "git_and_vv",
            ("git", _, _) => "git",
            _ => "vv",
        };
        match self
            .repository
            .update_project_kind(id, kind, &now_rfc3339())
        {
            Ok(Some(project)) => success(indexed_project_dto(project)),
            Ok(None) => failure(api_error(
                ErrorCode::NotFound,
                "Project was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    async fn run_project_init_tool(
        &self,
        tool_id: &str,
        args: Vec<OsString>,
        project_path: &Path,
        json: bool,
    ) -> Result<(), ApiError> {
        let tool = self
            .repository
            .get_tool(tool_id)
            .map_err(|_| database_error())?
            .ok_or_else(|| {
                api_error(
                    ErrorCode::DependencyMissing,
                    format!("{tool_id} is not installed in an approved path."),
                    false,
                )
            })?;
        if tool.health_status != ToolHealthStatus::Healthy {
            return Err(api_error(
                ErrorCode::DependencyMissing,
                format!("{tool_id} is not healthy or compatible."),
                false,
            ));
        }
        let request_id = Uuid::new_v4();
        let mut request = ProcessRequest::new(PathBuf::from(tool.executable_path), request_id);
        request.args = args;
        request.cwd = Some(project_path.to_path_buf());
        request.timeout = Duration::from_secs(60);
        request.stream_mode = if json {
            StreamMode::Json
        } else {
            StreamMode::RawText
        };
        let output = self
            .process_runner
            .run(request, None)
            .await
            .map_err(|error| {
                api_error(error.code, error.message, error.code == ErrorCode::IoError)
            })?;
        if output.exit_code != Some(0) {
            return Err(api_error(
                ErrorCode::InternalError,
                format!("{tool_id} initialization failed."),
                false,
            ));
        }
        Ok(())
    }

    pub fn hide_project(&self, id: &str) -> ApiResult<IndexedProject> {
        self.set_project_hidden(id, true)
    }

    pub fn restore_hidden_project(&self, id: &str) -> ApiResult<IndexedProject> {
        self.set_project_hidden(id, false)
    }

    fn set_project_hidden(&self, id: &str, hidden: bool) -> ApiResult<IndexedProject> {
        match self
            .repository
            .set_project_hidden(id, hidden, &now_rfc3339())
        {
            Ok(Some(project)) => success(indexed_project_dto(project)),
            Ok(None) => failure(api_error(
                ErrorCode::NotFound,
                "Project was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    fn validate_project_child_path(
        &self,
        workspace_root_id: &str,
        input: &str,
    ) -> Result<PathBuf, ApiError> {
        let root = self
            .repository
            .get_workspace_root(workspace_root_id)
            .map_err(|error| error.to_api_error())?
            .ok_or_else(|| {
                api_error(ErrorCode::NotFound, "Workspace root was not found.", false)
            })?;
        let candidate = PathBuf::from(input.trim());
        if !candidate.is_absolute() || !candidate.is_dir() {
            return Err(api_error(
                ErrorCode::PathInvalid,
                "Project path must be an existing absolute folder.",
                false,
            ));
        }
        let canonical_root = fs::canonicalize(&root.path).map_err(|_| {
            api_error(
                ErrorCode::PathInvalid,
                "Workspace root is unavailable.",
                false,
            )
        })?;
        let canonical_candidate = fs::canonicalize(&candidate).map_err(|_| {
            api_error(
                ErrorCode::PathInvalid,
                "Project folder is unavailable.",
                false,
            )
        })?;
        if canonical_candidate == canonical_root
            || !canonical_candidate.starts_with(&canonical_root)
        {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Select a child folder inside the chosen Workspace root.",
                false,
            ));
        }
        Ok(canonical_candidate)
    }

    pub fn relocate_project(&self, id: &str, workspace_root_id: &str) -> ApiResult<IndexedProject> {
        let project = match self.repository.get_project(id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let root = match self.repository.get_workspace_root(workspace_root_id) {
            Ok(Some(root)) => root,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Workspace root was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let file_name = Path::new(&project.path)
            .file_name()
            .map(|value| value.to_owned())
            .unwrap_or_else(|| project.name.clone().into());
        let new_path = Path::new(&root.path).join(file_name);
        let path = new_path.to_string_lossy().into_owned();
        let path_key = workspace_path_key(&new_path);
        match self.repository.relocate_project(
            id,
            workspace_root_id,
            &path,
            &path_key,
            !new_path.exists(),
            &now_rfc3339(),
        ) {
            Ok(Some(project)) => success(indexed_project_dto(project)),
            Ok(None) => failure(api_error(
                ErrorCode::NotFound,
                "Project was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn list_git_identities(&self) -> ApiResult<Vec<GitIdentity>> {
        match self.repository.list_git_identities() {
            Ok(identities) => success(identities),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn create_git_identity(&self, input: GitIdentityInput) -> ApiResult<GitIdentity> {
        let now = now_rfc3339();
        let identity = git_identity_from_input(Uuid::new_v4().to_string(), input, now.clone(), now);
        match self.repository.create_git_identity(&identity) {
            Ok(()) => success(identity),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn update_git_identity(&self, id: &str, input: GitIdentityInput) -> ApiResult<GitIdentity> {
        let current = match self.repository.get_git_identity(id) {
            Ok(Some(value)) => value,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Git identity was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let identity =
            git_identity_from_input(id.to_owned(), input, current.created_at, now_rfc3339());
        match self.repository.update_git_identity(&identity) {
            Ok(()) => success(identity),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn remove_git_identity(&self, id: &str) -> ApiResult<bool> {
        match self.repository.delete_git_identity(id) {
            Ok(value) => success(value),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub async fn authorize_github_account(
        &self,
        on_device_code: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> ApiResult<GitHubAuthorizationResult> {
        let executable = match find_executable("gh") {
            Some(value) => value,
            None => return failure(api_error(ErrorCode::DependencyMissing, "GitHub CLI is required for browser authorization. Install gh, then retry from Accounts.", false)),
        };
        let mut request = ProcessRequest::new(executable.clone(), Uuid::new_v4());
        request.args = [
            "auth",
            "login",
            "--hostname",
            "github.com",
            "--git-protocol",
            "https",
            "--web",
            "--clipboard",
            "--skip-ssh-key",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        request.timeout = Duration::from_secs(600);
        request.stdout_limit = 1024 * 1024;
        request.stderr_limit = 1024 * 1024;
        request.stream_mode = StreamMode::RawText;
        add_user_environment(&mut request);
        // A Tauri app launched from Finder has no terminal and often no browser
        // environment. Force gh to use the platform browser launcher; --clipboard
        // keeps the device code available even if focus stays in VibeHub.
        #[cfg(target_os = "macos")]
        {
            request
                .env_allowlist
                .insert("GH_BROWSER".into(), "/usr/bin/open".into());
            request
                .env_allowlist
                .insert("BROWSER".into(), "/usr/bin/open".into());
        }
        #[cfg(target_os = "windows")]
        request
            .env_allowlist
            .insert("GH_BROWSER".into(), "cmd /c start".into());

        // Do not rely solely on gh spawning a browser from a GUI application.
        // In a sandboxed or Finder-launched process gh can print the device URL
        // and then wait forever even when GH_BROWSER is set. Open the fixed,
        // non-user-controlled GitHub device page ourselves shortly after gh
        // starts, giving --clipboard time to place the one-time code there.
        let browser_open = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(800)).await;
            if let Some(code) = read_github_device_code_from_clipboard() {
                if let Some(notify) = on_device_code {
                    notify(code);
                }
            }
            open_github_device_authorization_page()
        });

        let authorization = self.process_runner.run(request, None).await;
        if let Ok(Err(error)) = browser_open.await {
            return failure(api_error(
                ErrorCode::IoError,
                format!(
                    "GitHub authorization page could not be opened: {error}. Open https://github.com/login/device manually, then retry."
                ),
                true,
            ));
        }
        match authorization {
            Ok(value) if value.exit_code == Some(0) => {}
            Ok(_) => {
                return failure(api_error(
                    ErrorCode::AuthRequired,
                    "GitHub browser authorization was cancelled or failed.",
                    true,
                ))
            }
            Err(error) => {
                return failure(api_error(
                    error.code,
                    "GitHub browser authorization did not complete.",
                    true,
                ))
            }
        }
        let mut setup = ProcessRequest::new(executable.clone(), Uuid::new_v4());
        setup.args = ["auth", "setup-git", "--hostname", "github.com"]
            .into_iter()
            .map(OsString::from)
            .collect();
        setup.timeout = Duration::from_secs(30);
        setup.stream_mode = StreamMode::RawText;
        add_user_environment(&mut setup);
        if self
            .process_runner
            .run(setup, None)
            .await
            .as_ref()
            .map(|value| value.exit_code)
            != Ok(Some(0))
        {
            return failure(api_error(
                ErrorCode::AuthRequired,
                "GitHub CLI authenticated, but the Git credential helper could not be configured.",
                false,
            ));
        }
        let mut status = ProcessRequest::new(executable, Uuid::new_v4());
        status.args = ["api", "user", "--jq", ".login"]
            .into_iter()
            .map(OsString::from)
            .collect();
        status.timeout = Duration::from_secs(30);
        status.stream_mode = StreamMode::RawText;
        add_user_environment(&mut status);
        let output = match self.process_runner.run(status, None).await {
            Ok(value) if value.exit_code == Some(0) => value,
            _ => {
                return failure(api_error(
                    ErrorCode::AuthRequired,
                    "GitHub login could not be verified after browser authorization.",
                    false,
                ))
            }
        };
        let login = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if login.is_empty() {
            return failure(api_error(
                ErrorCode::AuthRequired,
                "GitHub returned an empty account login after browser authorization.",
                false,
            ));
        }
        success(GitHubAuthorizationResult { login, host: "github.com".to_owned(), auth_method: GitAuthMethod::HttpsHelper, helper: "gh".to_owned(), message: "Browser authorization completed; Git will use the installed credential helper without exposing the token to VibeHub.".to_owned() })
    }

    fn inspect_sync_recovery(&self) -> Result<Vec<SyncRecoveryNotice>, ApiError> {
        let mut notices = Vec::new();
        for pair in self
            .repository
            .list_project_pairs()
            .map_err(|error| error.to_api_error())?
        {
            // Both roots can be a destination. Do not silently omit offline or
            // deleted projects: their recovery state is unknown, not clean.
            for project_id in [&pair.private_project_id, &pair.git_project_id] {
                let inspected = self
                    .repository
                    .get_project(project_id)
                    .ok()
                    .flatten()
                    .and_then(|project| std::fs::canonicalize(&project.path).ok())
                    .and_then(|root| {
                        crate::services::sync_recovery::inspect_ancestors(&root)
                            .ok()
                            .map(|records| (root, records))
                    });
                let (state, pending_records, record_ids) = match inspected {
                    Some((root, records)) => {
                        let pending = records
                            .iter()
                            .filter(|record| record.requires_review)
                            .count();
                        if pending == 0 {
                            continue;
                        }
                        // Ancestor evidence must be reviewed through its own
                        // registered target, never rebound to this nested root.
                        let ids = records
                            .iter()
                            .filter(|record| {
                                record.requires_review && record.directory.parent() == root.parent()
                            })
                            .filter_map(|record| {
                                record.directory.file_name()?.to_str().map(str::to_owned)
                            })
                            .collect();
                        ("review_required", pending, ids)
                    }
                    None => ("inspection_unavailable", 0, Vec::new()),
                };
                notices.push(SyncRecoveryNotice {
                    pair_id: pair.id.clone(),
                    project_id: project_id.clone(),
                    state: state.into(),
                    pending_records,
                    record_ids,
                });
            }
        }
        Ok(notices)
    }

    pub fn cancel_sync_recovery_review(&self, request_id: &str) -> ApiResult<bool> {
        success(self.recovery_worker.cancel(request_id))
    }

    pub fn review_sync_recovery(
        &self,
        pair_id: &str,
        project_id: &str,
        record_id: &str,
        request_id: &str,
    ) -> ApiResult<RecoveryReviewResult> {
        if Uuid::parse_str(request_id).is_err()
            || !record_id.starts_with(".vibegui-sync-")
            || record_id.len() > 128
            || !record_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
        {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "Invalid recovery review identifier.",
                false,
            ));
        }
        let Some(lease) = self.recovery_worker.begin(request_id) else {
            return failure(api_error(
                ErrorCode::Conflict,
                "A recovery review is already running.",
                true,
            ));
        };
        let result = (|| {
            let pair = self
                .repository
                .get_project_pair(pair_id)
                .map_err(|error| error.to_api_error())?
                .ok_or_else(|| api_error(ErrorCode::NotFound, "Pair was not found.", false))?;
            if project_id != pair.private_project_id && project_id != pair.git_project_id {
                return Err(api_error(
                    ErrorCode::SecurityBlocked,
                    "Project does not belong to this Pair.",
                    false,
                ));
            }
            let project = self
                .repository
                .get_project(project_id)
                .map_err(|error| error.to_api_error())?
                .ok_or_else(|| api_error(ErrorCode::NotFound, "Project was not found.", false))?;
            let root = std::fs::canonicalize(project.path).map_err(|_| {
                api_error(ErrorCode::IoError, "Recovery root is unavailable.", true)
            })?;
            let _sync_lease = crate::services::sync_lock::acquire(&[&root]).map_err(|_| {
                api_error(
                    ErrorCode::Conflict,
                    "Overlapping sync or recovery review is running, or its root is unavailable.",
                    true,
                )
            })?;
            let records = crate::services::sync_recovery::inspect(&root).map_err(|_| {
                api_error(ErrorCode::IoError, "Recovery catalog is unavailable.", true)
            })?;
            let record = records
                .iter()
                .find(|record| {
                    record
                        .directory
                        .file_name()
                        .is_some_and(|name| name == record_id)
                })
                .ok_or_else(|| {
                    api_error(ErrorCode::NotFound, "Recovery record was not found.", false)
                })?;
            let entries = crate::services::sync_reconcile::review_cancellable(&record.directory, &root, &|| lease.cancelled())
                .map_err(|error| api_error(if error.kind() == std::io::ErrorKind::Interrupted { ErrorCode::ProcessCancelled } else { ErrorCode::SecurityBlocked }, "Recovery review cancelled or could not be safely completed. No files were changed.", false))?;
            let manifest_state = match self.repository.get_sync_manifest(pair_id) {
                Ok(current) => crate::services::manifest_recovery::classify(
                    &record.directory,
                    &root,
                    pair_id,
                    current.as_ref(),
                ),
                Err(_) => crate::services::manifest_recovery::ManifestState::Unavailable,
            };
            if lease.cancelled() {
                return Err(api_error(
                    ErrorCode::ProcessCancelled,
                    "Recovery review cancelled.",
                    false,
                ));
            }
            Ok(RecoveryReviewResult {
                entries,
                manifest_state,
            })
        })();
        match result {
            Ok(review) => success(review),
            Err(error) => failure(error),
        }
    }

    pub fn list_sync_recovery(&self) -> ApiResult<Vec<SyncRecoveryNotice>> {
        match self.inspect_sync_recovery() {
            Ok(mut current) => {
                // Retain startup warnings for this session. Removing a directory
                // externally is not an acknowledged recovery operation.
                for notice in &self.startup_sync_recovery {
                    if !current.iter().any(|item| {
                        item.pair_id == notice.pair_id && item.project_id == notice.project_id
                    }) {
                        current.push(notice.clone());
                    }
                }
                success(current)
            }
            Err(error) => failure(error),
        }
    }

    pub fn list_project_pairs(&self) -> ApiResult<Vec<ProjectPair>> {
        match self.repository.list_project_pairs() {
            Ok(pairs) => success(pairs),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn create_project_pair(&self, input: ProjectPairInput) -> ApiResult<ProjectPair> {
        let now = now_rfc3339();
        let pair = ProjectPair {
            id: Uuid::new_v4().to_string(),
            name: input.name,
            private_project_id: input.private_project_id,
            source_subpath: normalize_source_subpath(input.source_subpath),
            git_project_id: input.git_project_id,
            sync_direction: input.sync_direction,
            sync_profile_id: input.sync_profile_id,
            default_git_identity_id: input.default_git_identity_id,
            auto_snapshot_before_sync: input.auto_snapshot_before_sync,
            created_at: now.clone(),
            updated_at: now,
        };
        match self.repository.create_project_pair(&pair) {
            Ok(()) => success(pair),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn update_project_pair(&self, id: &str, input: ProjectPairInput) -> ApiResult<ProjectPair> {
        let current = match self.repository.get_project_pair(id) {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Project pair was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let pair = ProjectPair {
            id: id.to_owned(),
            name: input.name,
            private_project_id: input.private_project_id,
            source_subpath: normalize_source_subpath(input.source_subpath),
            git_project_id: input.git_project_id,
            sync_direction: input.sync_direction,
            sync_profile_id: input.sync_profile_id,
            default_git_identity_id: input.default_git_identity_id,
            auto_snapshot_before_sync: input.auto_snapshot_before_sync,
            created_at: current.created_at,
            updated_at: now_rfc3339(),
        };
        match self.repository.update_project_pair(&pair) {
            Ok(()) => success(pair),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn preview_remove_project_pair(&self, id: &str) -> ApiResult<RemoveProjectPairPreview> {
        match self.repository.preview_remove_project_pair(id) {
            Ok(Some(preview)) => success(preview),
            Ok(None) => failure(api_error(
                ErrorCode::NotFound,
                "Project pair was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn remove_project_pair(&self, id: &str) -> ApiResult<bool> {
        match self.repository.remove_project_pair(id) {
            Ok(true) => success(true),
            Ok(false) => failure(api_error(
                ErrorCode::NotFound,
                "Project pair was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn list_sync_profiles(&self) -> ApiResult<Vec<SyncProfile>> {
        match self.repository.list_sync_profiles() {
            Ok(profiles) => success(profiles),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn create_sync_profile(&self, input: SyncProfileInput) -> ApiResult<SyncProfile> {
        let now = now_rfc3339();
        let profile = SyncProfile {
            id: Uuid::new_v4().to_string(),
            name: input.name,
            include_rules: input.include_rules,
            exclude_rules: input.exclude_rules,
            sensitive_rules: input.sensitive_rules,
            required_rules: input.required_rules,
            preserved_rules: input.preserved_rules,
            forbidden_rules: input.forbidden_rules,
            delete_policy: input.delete_policy,
            symlink_policy: input.symlink_policy,
            line_ending_policy: input.line_ending_policy,
            permission_policy: input.permission_policy,
            pre_hooks: input.pre_hooks,
            post_hooks: input.post_hooks,
            version: 1,
            created_at: now.clone(),
            updated_at: now,
        };
        match self.repository.create_sync_profile(&profile) {
            Ok(()) => success(profile),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn update_sync_profile(&self, id: &str, input: SyncProfileInput) -> ApiResult<SyncProfile> {
        let current = match self.repository.get_sync_profile(id) {
            Ok(Some(profile)) => profile,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Sync profile was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let profile = SyncProfile {
            id: id.to_owned(),
            name: input.name,
            include_rules: input.include_rules,
            exclude_rules: input.exclude_rules,
            sensitive_rules: input.sensitive_rules,
            required_rules: input.required_rules,
            preserved_rules: input.preserved_rules,
            forbidden_rules: input.forbidden_rules,
            delete_policy: input.delete_policy,
            symlink_policy: input.symlink_policy,
            line_ending_policy: input.line_ending_policy,
            permission_policy: input.permission_policy,
            pre_hooks: input.pre_hooks,
            post_hooks: input.post_hooks,
            version: input.version.unwrap_or(current.version),
            created_at: current.created_at,
            updated_at: now_rfc3339(),
        };
        match self.repository.update_sync_profile(&profile) {
            Ok(updated) => success(updated),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn remove_sync_profile(&self, id: &str) -> ApiResult<bool> {
        match self.repository.remove_sync_profile(id) {
            Ok(true) => success(true),
            Ok(false) => failure(api_error(
                ErrorCode::NotFound,
                "Sync profile was not found.",
                false,
            )),
            Err(error) => failure(error.to_api_error()),
        }
    }

    pub fn create_pair_diff_plan(&self, pair_id: &str) -> ApiResult<SyncPlan> {
        let pair = match self.repository.get_project_pair(pair_id) {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Project pair was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let private = match self.repository.get_project(&pair.private_project_id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Private project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let git = match self.repository.get_project(&pair.git_project_id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Git project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let profile = match self.repository.get_sync_profile(&pair.sync_profile_id) {
            Ok(Some(profile)) => profile,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Sync profile was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let baseline = match self.repository.get_sync_manifest(pair_id) {
            Ok(Some(stored)) => Some(crate::domain::sync::SyncManifest {
                entries: stored
                    .entries
                    .into_iter()
                    .map(|(path, entry)| {
                        (
                            path.clone(),
                            crate::domain::sync::ManifestEntry {
                                relative_path: path,
                                size: entry.size,
                                mtime_ms: entry.mtime_ms,
                                content_hash: entry.content_hash,
                                source_hash: entry.source_hash,
                                target_hash: entry.target_hash,
                                last_synced_at: Some(entry.last_synced_at),
                            },
                        )
                    })
                    .collect(),
            }),
            Ok(None) => None,
            Err(error) => return failure(error.to_api_error()),
        };
        let identity_version = match pair.default_git_identity_id.as_deref() {
            Some(id) => match self.repository.get_git_identity(id) {
                Ok(Some(identity)) => identity.updated_at,
                Ok(None) => {
                    return failure(api_error(
                        ErrorCode::NotFound,
                        "Git identity was not found.",
                        false,
                    ))
                }
                Err(error) => return failure(error.to_api_error()),
            },
            None => "none".to_owned(),
        };
        let source_root =
            match resolve_pair_source_root(&private.path, pair.source_subpath.as_deref()) {
                Ok(path) => path,
                Err(error) => return failure(error),
            };
        let context = SyncPlanContext {
            pair_id: pair.id,
            source_root,
            target_root: git.path,
            profile_id: profile.id,
            git_identity_id: pair.default_git_identity_id,
            profile_version: profile.version,
            identity_version,
            include_rules: profile.include_rules,
            exclude_rules: profile.exclude_rules,
            sensitive_rules: profile.sensitive_rules,
            required_rules: profile.required_rules,
            preserved_rules: profile.preserved_rules,
            forbidden_rules: profile.forbidden_rules,
        };
        match create_bound_sync_plan(&context, baseline, false) {
            Ok(plan) => success(plan),
            Err(error) => failure(api_error(
                error.code,
                "Pair diff plan could not be created.",
                false,
            )),
        }
    }

    pub fn list_workflow_commands(&self) -> ApiResult<Vec<WorkflowCommandSpec>> {
        success(controlled_workflow_registry())
    }

    pub fn create_pair_workflow_plan(&self, pair_id: &str) -> ApiResult<TransformWorkflowPlan> {
        let pair = match self.repository.get_project_pair(pair_id) {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Project pair was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let private = match self.repository.get_project(&pair.private_project_id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Private project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let git = match self.repository.get_project(&pair.git_project_id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Paired Git project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let profile = match self.repository.get_sync_profile(&pair.sync_profile_id) {
            Ok(Some(profile)) => profile,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Paired sync profile was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let source_root =
            match resolve_pair_source_root(&private.path, pair.source_subpath.as_deref()) {
                Ok(path) => path,
                Err(error) => return failure(error),
            };
        match plan_transform_workflow(pair_id, &profile, &source_root, &git.path) {
            Ok(plan) => success(plan),
            Err(error) => failure(error),
        }
    }

    pub fn issue_workflow_confirmation(
        &self,
        plan: TransformWorkflowPlan,
    ) -> ApiResult<ConfirmationChallenge> {
        let bytes = match workflow_confirmation_bytes(&plan) {
            Ok(bytes) => bytes,
            Err(error) => return failure(error),
        };
        let task = match self.create_operation_task(
            "transform_workflow",
            Some(plan.pair_id.clone()),
            if plan.writes_target { "high" } else { "low" },
            format!("{} controlled registry steps", plan.steps.len()),
        ) {
            Ok(task) => task,
            Err(error) => return failure(error),
        };
        if let Err(error) =
            self.transition_task(&task.id, TaskStatus::WaitingConfirmation, 0.0, None)
        {
            return failure(error);
        }
        success(self.confirmations.issue(
            task.id,
            format!("Run {} controlled workflow steps", plan.steps.len()),
            &bytes,
            Duration::from_secs(300),
        ))
    }

    pub fn execute_pair_workflow(
        &self,
        request: WorkflowExecutionRequest,
    ) -> ApiResult<TransformWorkflowExecution> {
        if request.plan.writes_target {
            if let Err(error) = crate::services::write_readiness::require_recoverable_writes() {
                return failure(error);
            }
        }
        let current = match self.create_pair_workflow_plan(&request.plan.pair_id) {
            ApiResult::Success { data, .. } => data,
            ApiResult::Failure { error, .. } => return failure(error),
        };
        if current != request.plan {
            return failure(api_error(
                ErrorCode::Conflict,
                "Workflow plan is stale.",
                false,
            ));
        }
        if request.plan.requires_confirmation {
            let Some(token) = request.confirmation_token.as_deref() else {
                return failure(api_error(
                    ErrorCode::SecurityBlocked,
                    "Workflow confirmation is required.",
                    false,
                ));
            };
            let bytes = match workflow_confirmation_bytes(&request.plan) {
                Ok(bytes) => bytes,
                Err(error) => return failure(error),
            };
            let task_id = match self.confirmations.consume(token, &bytes) {
                Ok(value) => value,
                Err(error) => return failure(confirmation_api_error(error)),
            };
            if let Err(error) = self.transition_task(&task_id, TaskStatus::Running, 0.1, None) {
                return failure(error);
            }
            return match execute_transform_workflow(&request) {
                Ok(result) => {
                    if let Err(error) = self.refresh_pair_manifest(&request.plan.pair_id) {
                        let _ = self.fail_task(&task_id, error.code);
                        return failure(error);
                    }
                    let _ = self.transition_task(&task_id, TaskStatus::Succeeded, 1.0, None);
                    success(result)
                }
                Err(error) => {
                    let _ = self.fail_task(&task_id, error.code);
                    failure(error)
                }
            };
        }
        match execute_transform_workflow(&request) {
            Ok(result) => success(result),
            Err(error) => failure(error),
        }
    }

    pub fn create_bidirectional_plan(
        &self,
        pair_id: &str,
        settings: AdvancedSyncSettings,
    ) -> ApiResult<BidirectionalPlan> {
        let (pair, private, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let source = match resolve_pair_source_root(&private.path, pair.source_subpath.as_deref()) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let baseline = match self.repository.get_sync_manifest(pair_id) {
            Ok(value) => value.map(stored_to_domain),
            Err(error) => return failure(error.to_api_error()),
        };
        let profile = match self.repository.get_sync_profile(&pair.sync_profile_id) {
            Ok(Some(profile)) => profile,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Sync profile was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        match plan_bidirectional_with_policy(
            pair_id,
            Path::new(&source),
            Path::new(&git.path),
            baseline.as_ref(),
            &settings,
            &profile,
        ) {
            Ok(plan) => {
                self.advanced_plans
                    .lock()
                    .expect("advanced plan mutex poisoned")
                    .insert(plan.plan_token.clone(), plan.clone());
                success(plan)
            }
            Err(error) => failure(error),
        }
    }

    pub fn resolve_bidirectional_plan(
        &self,
        plan_token: &str,
        decisions: Vec<ConflictDecision>,
    ) -> ApiResult<ResolutionSet> {
        let plan = self
            .advanced_plans
            .lock()
            .expect("advanced plan mutex poisoned")
            .get(plan_token)
            .cloned();
        match plan {
            Some(plan) => match resolve_conflicts(&plan, &decisions) {
                Ok(value) => success(value),
                Err(error) => failure(error),
            },
            None => failure(api_error(
                ErrorCode::NotFound,
                "Advanced plan expired or was not found.",
                false,
            )),
        }
    }

    pub fn issue_advanced_confirmation(
        &self,
        plan_token: &str,
        resolution_token: &str,
        settings: AdvancedSyncSettings,
    ) -> ApiResult<ConfirmationChallenge> {
        let bytes = match advanced_confirmation_bytes(plan_token, resolution_token, &settings) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let pair_id = self
            .advanced_plans
            .lock()
            .expect("advanced plan mutex poisoned")
            .get(plan_token)
            .map(|plan| plan.pair_id.clone());
        let task = match self.create_operation_task(
            "advanced_sync",
            pair_id,
            if settings.mirror_enabled {
                "critical"
            } else {
                "high"
            },
            "confirmed bidirectional apply".to_owned(),
        ) {
            Ok(task) => task,
            Err(error) => return failure(error),
        };
        if let Err(error) =
            self.transition_task(&task.id, TaskStatus::WaitingConfirmation, 0.0, None)
        {
            return failure(error);
        }
        success(self.confirmations.issue(
            task.id,
            "Apply reviewed bidirectional synchronization",
            &bytes,
            Duration::from_secs(300),
        ))
    }

    pub fn apply_bidirectional_plan(
        &self,
        request: AdvancedApplyRequest,
    ) -> ApiResult<AdvancedApplyResult> {
        if let Err(error) = crate::services::write_readiness::require_recoverable_writes() {
            return failure(error);
        }
        let Some(stored) = self
            .advanced_plans
            .lock()
            .expect("advanced plan mutex poisoned")
            .get(&request.plan.plan_token)
            .cloned()
        else {
            return failure(api_error(
                ErrorCode::NotFound,
                "Advanced plan expired or was not found.",
                false,
            ));
        };
        if stored != request.plan {
            return failure(api_error(
                ErrorCode::Conflict,
                "Advanced plan changed.",
                false,
            ));
        }
        // Re-resolve profile and roots server-side. A saved plan and confirmation
        // cannot authorize a changed policy, Pair destination or file state.
        match self.create_bidirectional_plan(&request.plan.pair_id, request.settings.clone()) {
            ApiResult::Success { data, .. } if data == request.plan => {}
            ApiResult::Success { .. } => {
                return failure(api_error(
                    ErrorCode::Conflict,
                    "Advanced plan or policy changed. Generate a new preview.",
                    false,
                ))
            }
            ApiResult::Failure { error, .. } => return failure(error),
        }
        let bytes = match advanced_confirmation_bytes(
            &request.plan.plan_token,
            &request.resolution.resolution_token,
            &request.settings,
        ) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let task_id = match self
            .confirmations
            .consume(&request.confirmation_token, &bytes)
        {
            Ok(value) => value,
            Err(error) => return failure(confirmation_api_error(error)),
        };
        if let Err(error) = self.transition_task(&task_id, TaskStatus::Running, 0.1, None) {
            return failure(error);
        }
        let (pair, private, git) = match self.resolve_pair_projects(&request.plan.pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let source = match resolve_pair_source_root(&private.path, pair.source_subpath.as_deref()) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        match apply_bidirectional(Path::new(&source), Path::new(&git.path), &request) {
            Ok(mut value) => {
                match self.refresh_pair_manifest(&request.plan.pair_id) {
                    Ok(version) => value.manifest_version = Some(version),
                    Err(error) => {
                        let _ = self.fail_task(&task_id, error.code);
                        return failure(error);
                    }
                }
                self.advanced_plans
                    .lock()
                    .expect("advanced plan mutex poisoned")
                    .remove(&request.plan.plan_token);
                let _ = self.transition_task(&task_id, TaskStatus::Succeeded, 1.0, None);
                success(value)
            }
            Err(error) => {
                let _ = self.fail_task(&task_id, error.code);
                failure(error)
            }
        }
    }

    pub fn list_git_repository_names(&self, pair_id: &str) -> ApiResult<Vec<String>> {
        let (_, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let targets = match git_repository_targets(Path::new(&git.path)) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        success(
            targets
                .into_iter()
                .filter_map(|path| {
                    path.file_name()
                        .and_then(|value| value.to_str())
                        .map(str::to_owned)
                })
                .collect(),
        )
    }

    pub async fn add_git_remote(
        &self,
        pair_id: &str,
        repository_name: &str,
        remote_name: &str,
        url: &str,
    ) -> ApiResult<GitRemote> {
        let (_, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let repository = match resolve_git_repository_target(Path::new(&git.path), repository_name)
        {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitRemoteService::new(self.process_runner.as_ref(), executable);
        if let Err(error) = service.add_remote(&repository, remote_name, url).await {
            return failure(error);
        }
        let remotes = self.list_git_remotes(pair_id).await;
        match remotes {
            ApiResult::Success { data, .. } => {
                let selection_key = git_remote_selection_key(repository_name, remote_name);
                match data.into_iter().find(|remote| remote.name == selection_key) {
                    Some(remote) => success(remote),
                    None => failure(api_error(
                        ErrorCode::InternalError,
                        "The remote was added but could not be reloaded.",
                        true,
                    )),
                }
            }
            ApiResult::Failure { error, .. } => failure(error),
        }
    }

    pub async fn list_git_remotes(&self, pair_id: &str) -> ApiResult<Vec<GitRemote>> {
        let (pair, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let targets = match git_repository_targets(Path::new(&git.path)) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitRemoteService::new(self.process_runner.as_ref(), executable);
        let mut existing = match self.repository.list_remote_bindings(Some(&git.id)) {
            Ok(value) => value,
            Err(error) => return failure(error.to_api_error()),
        };
        let identities = match self.repository.list_git_identities() {
            Ok(value) => value,
            Err(error) => return failure(error.to_api_error()),
        };
        let default_identity_id = pair.default_git_identity_id.as_deref();
        let mut has_default_binding = existing.iter().any(|binding| binding.is_default);
        let timestamp = now_rfc3339();
        let mut result = Vec::new();
        for repository in targets {
            let repository_name = repository
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("repository")
                .to_owned();
            let raw = match service.remotes(&repository, &[], &identities).await {
                Ok(value) => value,
                Err(error) => return failure(error),
            };
            for mut remote in raw {
                let selection_key = git_remote_selection_key(&repository_name, &remote.name);
                let previous = existing
                    .iter()
                    .find(|binding| binding.name == selection_key);
                let identity_id = previous
                    .and_then(|binding| binding.git_identity_id.clone())
                    .or_else(|| default_identity_id.map(str::to_owned));
                if let Some(identity_id) = identity_id {
                    let provider = match remote.provider.kind {
                        RemoteProviderKind::Github => "github",
                        RemoteProviderKind::Gitlab => "gitlab",
                        RemoteProviderKind::Gitea => "gitea",
                        RemoteProviderKind::SelfHosted => "self_hosted",
                        RemoteProviderKind::LocalBare => "local_bare",
                    };
                    let is_default = previous
                        .map(|binding| binding.is_default)
                        .unwrap_or(!has_default_binding);
                    let binding = RemoteBinding {
                        id: previous
                            .map(|binding| binding.id.clone())
                            .unwrap_or_else(|| Uuid::new_v4().to_string()),
                        project_id: git.id.clone(),
                        name: selection_key.clone(),
                        provider: provider.to_owned(),
                        url: remote.url.clone(),
                        branch: previous
                            .and_then(|binding| binding.branch.clone())
                            .or_else(|| remote.default_branch.clone()),
                        git_identity_id: Some(identity_id.clone()),
                        is_default,
                        last_fetch_at: previous.and_then(|binding| binding.last_fetch_at.clone()),
                        last_push_at: previous.and_then(|binding| binding.last_push_at.clone()),
                        created_at: previous
                            .map(|binding| binding.created_at.clone())
                            .unwrap_or_else(|| timestamp.clone()),
                        updated_at: timestamp.clone(),
                    };
                    if let Err(error) = self.repository.upsert_remote_binding(&binding) {
                        return failure(error.to_api_error());
                    }
                    has_default_binding |= is_default;
                    remote.identity = identities
                        .iter()
                        .find(|identity| identity.id == identity_id)
                        .map(git_remote_identity_summary);
                    remote.is_default = is_default;
                    existing.retain(|value| value.name != selection_key);
                    existing.push(binding);
                }
                remote.remote_name = remote.name.clone();
                remote.name = selection_key;
                remote.repository = repository.clone();
                remote.repository_name = repository_name.clone();
                result.push(remote);
            }
        }
        success(result)
    }

    pub async fn preview_git_network(
        &self,
        pair_id: &str,
        remote_name: &str,
        operation: GitNetworkOperation,
        branch: Option<&str>,
    ) -> ApiResult<GitNetworkPreview> {
        let (pair, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let bindings = match self.repository.list_remote_bindings(Some(&git.id)) {
            Ok(value) => value,
            Err(error) => return failure(error.to_api_error()),
        };
        let binding = match bindings.into_iter().find(|value| value.name == remote_name) {
            Some(value) => value,
            None => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Remote binding was not found.",
                    false,
                ))
            }
        };
        let identity = match binding.git_identity_id.as_deref() {
            Some(id) => match self.repository.get_git_identity(id) {
                Ok(Some(value)) => value,
                Ok(None) => {
                    return failure(api_error(
                        ErrorCode::NotFound,
                        "Remote Git identity was not found.",
                        false,
                    ))
                }
                Err(error) => return failure(error.to_api_error()),
            },
            None => match self.pair_identity(&pair) {
                Ok(value) => value,
                Err(error) => return failure(error),
            },
        };
        let (repository_name, actual_remote_name) =
            match parse_git_remote_selection_key(remote_name) {
                Some(value) => value,
                None => {
                    return failure(api_error(
                        ErrorCode::InvalidArgument,
                        "Select a repository remote discovered by the Git & Remotes page.",
                        false,
                    ))
                }
            };
        let repository = match resolve_git_repository_target(Path::new(&git.path), repository_name)
        {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let mut actual_binding = binding.clone();
        actual_binding.name = actual_remote_name.to_owned();
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitNetworkService::new(self.process_runner.as_ref(), executable);
        match service
            .preview(
                &repository,
                &actual_binding,
                &identity,
                operation,
                branch,
                false,
            )
            .await
        {
            Ok(value) => success(value),
            Err(error) => failure(error),
        }
    }

    pub fn issue_git_network_confirmation(
        &self,
        pair_id: &str,
        preview: &GitNetworkPreview,
    ) -> ApiResult<ConfirmationChallenge> {
        if let Err(error) = self.validate_git_network_preview(pair_id, preview) {
            return failure(error);
        }
        let (_, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        if !preview.requires_confirmation {
            return failure(api_error(
                ErrorCode::InvalidArgument,
                "This operation does not require a confirmation token.",
                false,
            ));
        }
        let bytes = match serde_json::to_vec(&(pair_id, preview)) {
            Ok(value) => value,
            Err(_) => {
                return failure(api_error(
                    ErrorCode::InternalError,
                    "Network confirmation could not be bound.",
                    false,
                ))
            }
        };
        let task = match self.create_operation_task(
            "git_network",
            Some(git.id),
            "remote_change",
            preview.command_preview.clone(),
        ) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        if let Err(error) =
            self.transition_task(&task.id, TaskStatus::WaitingConfirmation, 0.0, None)
        {
            return failure(error);
        }
        let operation = match preview.operation {
            GitNetworkOperation::Fetch => "Fetch",
            GitNetworkOperation::Pull => "Pull",
            GitNetworkOperation::Push => "Push",
        };
        success(self.confirmations.issue(
            task.id,
            format!("{operation} {}/{}", preview.remote, preview.branch),
            &bytes,
            Duration::from_secs(300),
        ))
    }

    pub async fn apply_git_network(
        &self,
        pair_id: &str,
        preview: GitNetworkPreview,
        confirmation_token: Option<&str>,
    ) -> ApiResult<GitNetworkResult> {
        if let Err(error) = self.validate_git_network_preview(pair_id, &preview) {
            return failure(error);
        }
        let (pair, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let identity = match self.repository.get_git_identity(&preview.auth_identity_id) {
            Ok(Some(value)) => value,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Git identity was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        if pair.default_git_identity_id.as_deref() != Some(identity.id.as_str()) {
            let bindings = match self.repository.list_remote_bindings(Some(&git.id)) {
                Ok(value) => value,
                Err(error) => return failure(error.to_api_error()),
            };
            if !bindings.iter().any(|binding| {
                parse_git_remote_selection_key(&binding.name).is_some_and(
                    |(repository_name, remote_name)| {
                        preview
                            .repository
                            .file_name()
                            .and_then(|value| value.to_str())
                            == Some(repository_name)
                            && remote_name == preview.remote
                            && binding.git_identity_id.as_deref() == Some(identity.id.as_str())
                    },
                )
            }) {
                return failure(api_error(
                    ErrorCode::SecurityBlocked,
                    "The confirmed identity is no longer bound to this remote.",
                    false,
                ));
            }
        }
        let mut task_id = None;
        if preview.requires_confirmation {
            let bytes = match serde_json::to_vec(&(pair_id, &preview)) {
                Ok(value) => value,
                Err(_) => {
                    return failure(api_error(
                        ErrorCode::InternalError,
                        "Network confirmation could not be checked.",
                        false,
                    ))
                }
            };
            let token = match confirmation_token {
                Some(value) => value,
                None => {
                    return failure(api_error(
                        ErrorCode::SecurityBlocked,
                        "Network confirmation is required.",
                        false,
                    ))
                }
            };
            match self.confirmations.consume(token, &bytes) {
                Ok(value) => {
                    let _ = self.transition_task(&value, TaskStatus::Running, 0.1, None);
                    task_id = Some(value);
                }
                Err(error) => return failure(confirmation_api_error(error)),
            }
        }
        if let Err(error) = GitNetworkService::new(
            self.process_runner.as_ref(),
            match self.git_executable() {
                Ok(value) => value,
                Err(error) => return failure(error),
            },
        )
        .configure_repository_identity(&preview.repository, &identity)
        .await
        {
            return failure(error);
        }
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitNetworkService::new(self.process_runner.as_ref(), executable);
        match service
            .execute(
                &preview,
                &identity,
                !preview.requires_confirmation || confirmation_token.is_some(),
                false,
            )
            .await
        {
            Ok(value) => {
                if let Ok(bindings) = self.repository.list_remote_bindings(Some(&git.id)) {
                    if let Some(mut binding) = bindings.into_iter().find(|binding| {
                        parse_git_remote_selection_key(&binding.name).is_some_and(
                            |(repository_name, remote_name)| {
                                preview
                                    .repository
                                    .file_name()
                                    .and_then(|part| part.to_str())
                                    == Some(repository_name)
                                    && remote_name == preview.remote
                            },
                        )
                    }) {
                        let timestamp = now_rfc3339();
                        match preview.operation {
                            GitNetworkOperation::Fetch | GitNetworkOperation::Pull => {
                                binding.last_fetch_at = Some(timestamp.clone())
                            }
                            GitNetworkOperation::Push => {
                                binding.last_push_at = Some(timestamp.clone())
                            }
                        }
                        binding.updated_at = timestamp;
                        let _ = self.repository.upsert_remote_binding(&binding);
                    }
                }
                if let Some(id) = task_id {
                    let _ = self.transition_task(&id, TaskStatus::Succeeded, 1.0, None);
                }
                success(value)
            }
            Err(error) => {
                if let Some(id) = task_id {
                    let _ = self.fail_task(&id, error.code);
                }
                failure(error)
            }
        }
    }

    fn validate_git_network_preview(
        &self,
        pair_id: &str,
        preview: &GitNetworkPreview,
    ) -> Result<(), ApiError> {
        let (_, _, git) = self.resolve_pair_projects(pair_id)?;
        let actual = std::fs::canonicalize(&preview.repository).map_err(|_| {
            api_error(
                ErrorCode::IoError,
                "Preview repository could not be resolved.",
                false,
            )
        })?;
        let targets = git_repository_targets(Path::new(&git.path))?;
        if !targets.iter().any(|target| target == &actual) {
            return Err(api_error(
                ErrorCode::SecurityBlocked,
                "Network preview repository does not match the selected Pair.",
                false,
            ));
        }
        let repository_name = actual
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| {
                api_error(ErrorCode::PathInvalid, "Repository name is invalid.", false)
            })?;
        let binding_name = git_remote_selection_key(repository_name, &preview.remote);
        let bindings = self
            .repository
            .list_remote_bindings(Some(&git.id))
            .map_err(|error| error.to_api_error())?;
        let binding = bindings
            .iter()
            .find(|value| value.name == binding_name)
            .ok_or_else(|| {
                api_error(ErrorCode::NotFound, "Remote binding was not found.", false)
            })?;
        if binding.git_identity_id.as_deref() != Some(preview.auth_identity_id.as_str())
            || binding.url != preview.remote_url
        {
            return Err(api_error(
                ErrorCode::Conflict,
                "Remote or identity binding changed after preview.",
                false,
            ));
        }
        Ok(())
    }

    pub async fn git_working_tree_status(
        &self,
        pair_id: &str,
        remote_selection: &str,
    ) -> ApiResult<GitWorkingTreeStatus> {
        let (_, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let (repository_name, _) = match parse_git_remote_selection_key(remote_selection) {
            Some(value) => value,
            None => {
                return failure(api_error(
                    ErrorCode::InvalidArgument,
                    "Select a repository remote before loading Git status.",
                    false,
                ))
            }
        };
        let repository = match resolve_git_repository_target(Path::new(&git.path), repository_name)
        {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitAdvancedService::new(self.process_runner.as_ref(), executable);
        match service.working_tree_status(&repository).await {
            Ok(value) => success(value),
            Err(error) => failure(error),
        }
    }

    pub async fn preview_git_commit(
        &self,
        pair_id: &str,
        remote_selection: &str,
        stage_paths: Vec<String>,
        unstage_paths: Vec<String>,
        message: &str,
    ) -> ApiResult<CommitPlan> {
        let (pair, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let identity = match self.pair_identity(&pair) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let (repository_name, _) = match parse_git_remote_selection_key(remote_selection) {
            Some(value) => value,
            None => {
                return failure(api_error(
                    ErrorCode::InvalidArgument,
                    "Select a repository remote before previewing a commit.",
                    false,
                ))
            }
        };
        let repository = match resolve_git_repository_target(Path::new(&git.path), repository_name)
        {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitAdvancedService::new(self.process_runner.as_ref(), executable);
        match service
            .preview_commit(&repository, &identity, stage_paths, unstage_paths, message)
            .await
        {
            Ok(plan) => {
                self.git_commit_plans
                    .lock()
                    .expect("git commit plans mutex poisoned")
                    .insert(plan.plan_hash.clone(), plan.clone());
                success(plan)
            }
            Err(error) => failure(error),
        }
    }

    pub fn issue_git_commit_confirmation(
        &self,
        pair_id: &str,
        plan_hash: &str,
    ) -> ApiResult<ConfirmationChallenge> {
        let plan = self
            .git_commit_plans
            .lock()
            .expect("git commit plans mutex poisoned")
            .get(plan_hash)
            .cloned();
        let Some(plan) = plan else {
            return failure(api_error(
                ErrorCode::NotFound,
                "Commit plan expired or was not found.",
                false,
            ));
        };
        let (_, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let bytes = match serde_json::to_vec(&("git_commit", pair_id, &plan)) {
            Ok(value) => value,
            Err(_) => {
                return failure(api_error(
                    ErrorCode::InternalError,
                    "Commit confirmation could not be bound.",
                    false,
                ))
            }
        };
        let task = match self.create_operation_task(
            "git_commit",
            Some(git.id),
            "reversible_write",
            plan.command_preview.clone(),
        ) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        if let Err(error) =
            self.transition_task(&task.id, TaskStatus::WaitingConfirmation, 0.0, None)
        {
            return failure(error);
        }
        success(self.confirmations.issue(
            task.id,
            "Create reviewed local Git commit",
            &bytes,
            Duration::from_secs(300),
        ))
    }

    pub async fn apply_git_commit(
        &self,
        pair_id: &str,
        plan: CommitPlan,
        confirmation_token: &str,
    ) -> ApiResult<CommitResult> {
        let stored = self
            .git_commit_plans
            .lock()
            .expect("git commit plans mutex poisoned")
            .get(&plan.plan_hash)
            .cloned();
        if stored.as_ref() != Some(&plan) {
            return failure(api_error(
                ErrorCode::Conflict,
                "Commit plan changed.",
                false,
            ));
        }
        let bytes = match serde_json::to_vec(&("git_commit", pair_id, &plan)) {
            Ok(value) => value,
            Err(_) => {
                return failure(api_error(
                    ErrorCode::InternalError,
                    "Commit confirmation could not be checked.",
                    false,
                ))
            }
        };
        let task_id = match self.confirmations.consume(confirmation_token, &bytes) {
            Ok(value) => value,
            Err(error) => return failure(confirmation_api_error(error)),
        };
        if let Err(error) = self.transition_task(&task_id, TaskStatus::Running, 0.1, None) {
            return failure(error);
        }
        let (pair, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let targets = match git_repository_targets(Path::new(&git.path)) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let plan_repository = match fs::canonicalize(&plan.repository) {
            Ok(value) => value,
            Err(_) => {
                return failure(api_error(
                    ErrorCode::IoError,
                    "Commit repository could not be resolved.",
                    false,
                ))
            }
        };
        if !targets.iter().any(|target| target == &plan_repository) {
            return failure(api_error(
                ErrorCode::SecurityBlocked,
                "Commit repository does not match the selected Pair.",
                false,
            ));
        }
        let identity = match self.pair_identity(&pair) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitAdvancedService::new(self.process_runner.as_ref(), executable);
        match service.commit(&plan, &identity, &plan.plan_hash).await {
            Ok(value) => {
                self.git_commit_plans
                    .lock()
                    .expect("git commit plans mutex poisoned")
                    .remove(&plan.plan_hash);
                let _ = self.transition_task(&task_id, TaskStatus::Succeeded, 1.0, None);
                success(value)
            }
            Err(error) => {
                let _ = self.fail_task(&task_id, error.code);
                failure(error)
            }
        }
    }

    pub async fn preview_git_publish(
        &self,
        pair_id: &str,
        remote_names: Vec<String>,
        mode: RemotePublishMode,
    ) -> ApiResult<MultiRemotePublishPlan> {
        let (_, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let bindings = match self.repository.list_remote_bindings(Some(&git.id)) {
            Ok(value) => value,
            Err(error) => return failure(error.to_api_error()),
        };
        let mut targets = Vec::new();
        for name in remote_names {
            let Some(binding) = bindings
                .iter()
                .find(|binding| binding.name == name)
                .cloned()
            else {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "A selected remote binding was not found.",
                    false,
                ));
            };
            let Some(identity_id) = binding.git_identity_id.as_deref() else {
                return failure(api_error(
                    ErrorCode::InvalidArgument,
                    "A selected remote has no Git identity.",
                    false,
                ));
            };
            let identity = match self.repository.get_git_identity(identity_id) {
                Ok(Some(value)) => value,
                Ok(None) => {
                    return failure(api_error(
                        ErrorCode::NotFound,
                        "A remote Git identity was not found.",
                        false,
                    ))
                }
                Err(error) => return failure(error.to_api_error()),
            };
            targets.push(RemotePublishTarget {
                branch: binding.branch.clone(),
                binding,
                identity,
            });
        }
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitAdvancedService::new(self.process_runner.as_ref(), executable);
        match service
            .preview_publish(Path::new(&git.path), mode, &targets)
            .await
        {
            Ok(plan) => {
                self.git_publish_plans
                    .lock()
                    .expect("git publish plans mutex poisoned")
                    .insert(plan.plan_hash.clone(), plan.clone());
                success(plan)
            }
            Err(error) => failure(error),
        }
    }

    pub fn issue_git_publish_confirmation(
        &self,
        pair_id: &str,
        plan_hash: &str,
    ) -> ApiResult<ConfirmationChallenge> {
        let plan = self
            .git_publish_plans
            .lock()
            .expect("git publish plans mutex poisoned")
            .get(plan_hash)
            .cloned();
        let Some(plan) = plan else {
            return failure(api_error(
                ErrorCode::NotFound,
                "Publish plan expired or was not found.",
                false,
            ));
        };
        let (_, _, git) = match self.resolve_pair_projects(pair_id) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let bytes = match serde_json::to_vec(&("git_publish", pair_id, &plan)) {
            Ok(value) => value,
            Err(_) => {
                return failure(api_error(
                    ErrorCode::InternalError,
                    "Publish confirmation could not be bound.",
                    false,
                ))
            }
        };
        let task = match self.create_operation_task(
            "git_publish",
            Some(git.id),
            "remote_change",
            format!("publish {} reviewed remotes", plan.remotes.len()),
        ) {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        if let Err(error) =
            self.transition_task(&task.id, TaskStatus::WaitingConfirmation, 0.0, None)
        {
            return failure(error);
        }
        success(self.confirmations.issue(
            task.id,
            format!("Push to {} reviewed remotes", plan.remotes.len()),
            &bytes,
            Duration::from_secs(300),
        ))
    }

    pub async fn apply_git_publish(
        &self,
        pair_id: &str,
        plan: MultiRemotePublishPlan,
        confirmation_token: &str,
    ) -> ApiResult<MultiRemotePublishResult> {
        let stored = self
            .git_publish_plans
            .lock()
            .expect("git publish plans mutex poisoned")
            .get(&plan.plan_hash)
            .cloned();
        if stored.as_ref() != Some(&plan) {
            return failure(api_error(
                ErrorCode::Conflict,
                "Publish plan changed.",
                false,
            ));
        }
        let bytes = match serde_json::to_vec(&("git_publish", pair_id, &plan)) {
            Ok(value) => value,
            Err(_) => {
                return failure(api_error(
                    ErrorCode::InternalError,
                    "Publish confirmation could not be checked.",
                    false,
                ))
            }
        };
        let task_id = match self.confirmations.consume(confirmation_token, &bytes) {
            Ok(value) => value,
            Err(error) => return failure(confirmation_api_error(error)),
        };
        if let Err(error) = self.transition_task(&task_id, TaskStatus::Running, 0.1, None) {
            return failure(error);
        }
        let identities = match self.repository.list_git_identities() {
            Ok(value) => value,
            Err(error) => return failure(error.to_api_error()),
        };
        let executable = match self.git_executable() {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let service = GitAdvancedService::new(self.process_runner.as_ref(), executable);
        match service.publish(&plan, &identities, &plan.plan_hash).await {
            Ok(value) => {
                self.git_publish_plans
                    .lock()
                    .expect("git publish plans mutex poisoned")
                    .remove(&plan.plan_hash);
                let _ = self.transition_task(
                    &task_id,
                    if value.failed == 0 {
                        TaskStatus::Succeeded
                    } else {
                        TaskStatus::Failed
                    },
                    1.0,
                    value.partial_failure.then(|| "PARTIAL_FAILURE".to_owned()),
                );
                success(value)
            }
            Err(error) => {
                let _ = self.fail_task(&task_id, error.code);
                failure(error)
            }
        }
    }

    pub fn list_automation_definitions(&self) -> ApiResult<Vec<AutomationDefinition>> {
        match self.automation.list_definitions() {
            Ok(value) => success(value),
            Err(error) => failure(automation_api_error(error)),
        }
    }

    pub fn save_automation_definition(
        &self,
        definition: AutomationDefinition,
    ) -> ApiResult<AutomationDefinition> {
        match self.automation.save_definition(&definition) {
            Ok(()) => success(definition),
            Err(error) => failure(automation_api_error(error)),
        }
    }

    pub fn list_automation_runs(
        &self,
        definition_id: Option<&str>,
    ) -> ApiResult<Vec<AutomationRun>> {
        match self.automation.list_runs(definition_id) {
            Ok(value) => success(value),
            Err(error) => failure(automation_api_error(error)),
        }
    }

    pub fn set_automation_enabled(
        &self,
        definition_id: &str,
        enabled: bool,
    ) -> ApiResult<AutomationDefinition> {
        match self
            .automation_scheduler
            .set_enabled(definition_id, enabled, now_ms())
        {
            Ok(value) => success(value),
            Err(error) => failure(automation_api_error(error)),
        }
    }

    pub fn run_automation_now(&self, definition_id: &str) -> ApiResult<AutomationRun> {
        let definition = match self.automation.get_definition(definition_id) {
            Ok(Some(value)) => value,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Automation definition was not found.",
                    false,
                ))
            }
            Err(error) => return failure(automation_api_error(error)),
        };
        self.execute_automation_definition(definition, now_ms())
    }

    pub fn poll_automation(&self) {
        let now = now_ms();
        let due = match self.automation_scheduler.poll(now) {
            Ok(value) => value,
            Err(_) => return,
        };
        for occurrence in due {
            if let Ok(Some(definition)) = self.automation.get_definition(&occurrence.definition_id)
            {
                let _ = self.execute_automation_definition(definition, occurrence.scheduled_for_ms);
            }
        }
    }

    fn execute_automation_definition(
        &self,
        mut definition: AutomationDefinition,
        scheduled_for_ms: u64,
    ) -> ApiResult<AutomationRun> {
        let now = now_ms();
        let mut run = AutomationRun {
            id: Uuid::new_v4().to_string(),
            definition_id: definition.id.clone(),
            scheduled_for_ms,
            triggered_at_ms: now,
            status: AutomationRunStatus::Queued,
            current_step: None,
            task_ids: Vec::new(),
            error_code: None,
            finished_at_ms: None,
        };
        if let Err(error) = self.automation.save_run(&run) {
            return failure(automation_api_error(error));
        }
        match self.automation_scheduler.try_start(&mut run, &definition) {
            Ok(true) => {}
            Ok(false) => {
                run.status = AutomationRunStatus::Skipped;
                run.error_code = Some("AUTOMATION_RESOURCE_BUSY".to_owned());
                run.finished_at_ms = Some(now_ms());
                let _ = self.automation.save_run(&run);
                return success(run);
            }
            Err(error) => return failure(automation_api_error(error)),
        }
        let mut succeeded = true;
        for step in &definition.steps {
            // Only Diff has a real production dispatcher today. Never report a
            // snapshot, push or sync as successful after merely generating a diff.
            if step.capability != AutomationCapability::Diff {
                succeeded = false;
                run.error_code = Some("AUTOMATION_CAPABILITY_UNAVAILABLE".to_owned());
                break;
            }
            run.current_step = Some(step.id.clone());
            let _ = self.automation.save_run(&run);
            let pair_id = step.resource_key.strip_prefix("pair:");
            let Some(pair_id) = pair_id else {
                succeeded = false;
                run.error_code = Some("AUTOMATION_RESOURCE_INVALID".to_owned());
                break;
            };
            let plan = self.create_pair_diff_plan(pair_id);
            match plan {
                ApiResult::Success { .. } => {}
                ApiResult::Failure { error, .. } => {
                    succeeded = false;
                    run.error_code = Some(error_code_string(error.code).to_owned());
                    if matches!(
                        step.failure_policy,
                        crate::services::automation::WorkflowFailurePolicy::Stop
                    ) {
                        break;
                    }
                }
            }
        }
        if let Err(error) =
            self.automation_scheduler
                .finish(&mut run, &mut definition, succeeded, now_ms())
        {
            return failure(automation_api_error(error));
        }
        success(run)
    }

    fn refresh_pair_manifest(&self, pair_id: &str) -> Result<u64, ApiError> {
        let (pair, private, git) = self.resolve_pair_projects(pair_id)?;
        let profile = self
            .repository
            .get_sync_profile(&pair.sync_profile_id)
            .map_err(|error| error.to_api_error())?
            .ok_or_else(|| api_error(ErrorCode::NotFound, "Sync profile was not found.", false))?;
        let identity_version = match pair.default_git_identity_id.as_deref() {
            Some(id) => self
                .repository
                .get_git_identity(id)
                .map_err(|error| error.to_api_error())?
                .map(|identity| identity.updated_at)
                .ok_or_else(|| {
                    api_error(ErrorCode::NotFound, "Git identity was not found.", false)
                })?,
            None => "none".to_owned(),
        };
        let source_root = resolve_pair_source_root(&private.path, pair.source_subpath.as_deref())?;
        let context = SyncPlanContext {
            pair_id: pair.id.clone(),
            source_root,
            target_root: git.path,
            profile_id: profile.id,
            git_identity_id: pair.default_git_identity_id,
            profile_version: profile.version,
            identity_version,
            include_rules: profile.include_rules,
            exclude_rules: profile.exclude_rules,
            sensitive_rules: profile.sensitive_rules,
            required_rules: profile.required_rules,
            preserved_rules: profile.preserved_rules,
            forbidden_rules: profile.forbidden_rules,
        };
        let verified = create_bound_sync_plan(&context, None, true).map_err(|failure| {
            api_error(failure.code, "Applied files could not be rescanned.", true)
        })?;
        let binding = verified.binding.as_ref().ok_or_else(|| {
            api_error(
                ErrorCode::InternalError,
                "Manifest binding was not generated.",
                false,
            )
        })?;
        let previous = self
            .repository
            .get_sync_manifest(pair_id)
            .map_err(|error| error.to_api_error())?;
        let version = previous
            .as_ref()
            .map_or(1, |manifest| manifest.version.saturating_add(1));
        let completed_at = now_rfc3339();
        let manifest = StoredSyncManifest {
            pair_id: pair.id,
            version,
            source_version_hash: binding.source_version_hash.clone(),
            target_version_hash: binding.target_version_hash.clone(),
            profile_version_hash: binding.profile_version_hash.clone(),
            identity_version_hash: binding.identity_version_hash.clone(),
            last_synced_at: completed_at.clone(),
            created_at: previous.map_or_else(|| completed_at.clone(), |value| value.created_at),
            entries: verified
                .manifest
                .entries
                .iter()
                .map(|(path, entry)| {
                    (
                        path.clone(),
                        StoredManifestEntry {
                            relative_path: path.clone(),
                            size: entry.size,
                            mtime_ms: entry.mtime_ms,
                            content_hash: entry.content_hash.clone(),
                            source_hash: entry.source_hash.clone(),
                            target_hash: entry.target_hash.clone(),
                            last_synced_at: completed_at.clone(),
                        },
                    )
                })
                .collect(),
        };
        self.repository
            .save_sync_manifest(&manifest)
            .map_err(|error| error.to_api_error())?;
        Ok(version)
    }

    fn pair_identity(&self, pair: &ProjectPair) -> Result<GitIdentity, ApiError> {
        let id = pair.default_git_identity_id.as_deref().ok_or_else(|| {
            api_error(
                ErrorCode::InvalidArgument,
                "Pair has no default Git identity.",
                false,
            )
        })?;
        self.repository
            .get_git_identity(id)
            .map_err(|error| error.to_api_error())?
            .ok_or_else(|| {
                api_error(
                    ErrorCode::NotFound,
                    "Pair Git identity was not found.",
                    false,
                )
            })
    }

    fn git_executable(&self) -> Result<PathBuf, ApiError> {
        self.healthy_tool_executable("git", "A healthy approved Git installation is required.")
    }

    async fn vr_executable(&self) -> Result<PathBuf, ApiError> {
        const MESSAGE: &str = "A healthy VibeRemote installation is required; check CLI Tools.";
        if let Ok(executable) = self.healthy_tool_executable("vr", MESSAGE) {
            return Ok(executable);
        }

        // Tool metadata can become stale when VibeRemote is upgraded outside
        // VibeHub. Re-probe the previously approved executable before asking
        // the user to visit CLI Tools manually.
        if let ApiResult::Failure { error, .. } = self.refresh_tools(Some("vr".to_owned())).await {
            return Err(error);
        }
        self.healthy_tool_executable("vr", MESSAGE)
    }

    fn healthy_tool_executable(&self, tool_name: &str, message: &str) -> Result<PathBuf, ApiError> {
        let tool = self
            .repository
            .list_tools()
            .map_err(|_| database_error())?
            .into_iter()
            .find(|tool| {
                tool.tool_name == tool_name && tool.health_status == ToolHealthStatus::Healthy
            })
            .ok_or_else(|| api_error(ErrorCode::DependencyMissing, message, false))?;
        Ok(PathBuf::from(tool.executable_path))
    }

    /// Protocol 2 operations use VR's own state. Never resolve a GUI SQLite pair here:
    /// the two ID spaces and sync baselines are not interchangeable.
    pub async fn vr_core(
        &self,
        operation: &str,
        id: Option<&str>,
        direction: Option<&str>,
        options: Option<&Value>,
    ) -> ApiResult<Value> {
        let args = match vr_core_args(operation, id, direction, options) {
            Ok(args) => args,
            Err(error) => return failure(error),
        };
        match self
            .run_advertised_vr_operation(operation, &args, false)
            .await
        {
            Ok(value) => success(value),
            Err(error) => failure(error),
        }
    }

    pub async fn read_workbench_operation(
        &self,
        request: crate::services::workbench::ReadOperation,
    ) -> ApiResult<crate::services::workbench::ReadResponse> {
        use crate::services::workbench::{ReadOperation, ReadResponse};
        let (operation, args) = match &request {
            ReadOperation::VrPairList {} => ("pair.list", vec!["pair".into(), "list".into()]),
            ReadOperation::VrProfileList {} => {
                ("profile.list", vec!["profile".into(), "list".into()])
            }
            ReadOperation::VrProfilePreviewExclude { pair_id, exclude } => {
                if Uuid::parse_str(pair_id).is_err()
                    || exclude.trim().is_empty()
                    || exclude.trim_end_matches('/').len() > 1024
                    || exclude.len() > 1025
                    || exclude.chars().any(char::is_control)
                {
                    return failure(api_error(
                        ErrorCode::InvalidArgument,
                        "Select a VR Pair and enter one non-empty exclude glob.",
                        false,
                    ));
                }
                (
                    "profile.preview-exclude",
                    vec![
                        "profile".into(),
                        "preview-exclude".into(),
                        format!("--pair={pair_id}").into(),
                        format!("--exclude={exclude}").into(),
                    ],
                )
            }
        };
        let value = match self
            .run_advertised_vr_operation(operation, &args, true)
            .await
        {
            Ok(value) => value,
            Err(error) => return failure(error),
        };
        let decoded = match request {
            ReadOperation::VrPairList {} => serde_json::from_value(value).map(ReadResponse::Pairs),
            ReadOperation::VrProfileList {} => {
                serde_json::from_value(value).map(ReadResponse::Profiles)
            }
            ReadOperation::VrProfilePreviewExclude { .. } => {
                serde_json::from_value(value).map(ReadResponse::ExcludePreview)
            }
        };
        match decoded {
            Ok(data) => success(data),
            Err(_) => failure(api_error(
                ErrorCode::MalformedOutput,
                "VibeRemote returned an invalid workbench result.",
                false,
            )),
        }
    }

    async fn run_advertised_vr_operation(
        &self,
        operation: &str,
        args: &[OsString],
        require_offline_read: bool,
    ) -> Result<Value, ApiError> {
        let executable = self.vr_executable().await?;
        let capabilities = self
            .run_vr2(
                &executable,
                &["capabilities".into()],
                &Uuid::new_v4().to_string(),
            )
            .await?;
        let supported = capabilities
            .get("commands")
            .and_then(Value::as_array)
            .is_some_and(|commands| {
                commands.iter().any(|cmd| {
                    cmd.get("name").and_then(Value::as_str) == Some(operation)
                        && (!require_offline_read
                            || (cmd.get("readOnly").and_then(Value::as_bool) == Some(true)
                                && cmd.get("requiresNetwork").and_then(Value::as_bool)
                                    == Some(false)))
                })
            });
        if !supported {
            return Err(api_error(
                ErrorCode::ProtocolMismatch,
                "VibeRemote does not advertise the required operation capability.",
                false,
            ));
        }
        self.run_vr2(&executable, args, &Uuid::new_v4().to_string())
            .await
    }

    async fn run_vr2(
        &self,
        executable: &Path,
        args: &[OsString],
        request_id: &str,
    ) -> Result<Value, ApiError> {
        let mut request = ProcessRequest::new(executable.to_path_buf(), Uuid::new_v4());
        // The process runner clears the child environment. Pin VR's state
        // explicitly so the GUI and CLI cannot silently use different stores.
        let state_dir = if let Some(path) = &self.isolated_vr_home {
            Some(path.clone())
        } else if let Some(path) = env::var_os("VIBEREMOTE_HOME") {
            if path.is_empty() {
                return Err(api_error(
                    ErrorCode::InvalidArgument,
                    "VIBEREMOTE_HOME must not be empty.",
                    false,
                ));
            }
            Some(PathBuf::from(path))
        } else if let Some(home) = env::var_os("VIBE_HOME") {
            if home.is_empty() {
                return Err(api_error(
                    ErrorCode::InvalidArgument,
                    "VIBE_HOME must not be empty.",
                    false,
                ));
            }
            Some(PathBuf::from(home).join("vr"))
        } else {
            None
        };
        request.args = args
            .iter()
            .cloned()
            .chain(
                state_dir
                    .into_iter()
                    .flat_map(|path| [OsString::from("--state-dir"), path.into_os_string()]),
            )
            .chain([
                OsString::from("--json"),
                OsString::from("--non-interactive"),
                OsString::from("--request-id"),
                OsString::from(request_id),
            ])
            .collect();
        // VR fingerprints this context when binding a Git remote. Preserve
        // only these non-secret values so CLI approvals remain valid in the GUI;
        // VR still requires an explicit external-auth approval before network I/O.
        for name in ["HOME", "PATH", "SSH_AUTH_SOCK"] {
            if let Some(value) = env::var_os(name) {
                request.env_allowlist.insert(name.into(), value);
            }
        }
        request.stream_mode = StreamMode::Json;
        // Guarded, user-confirmed identity operations may locate the saved gh
        // login and OS keyring. Do not inherit token or proxy variables.
        if args.first().is_some_and(|arg| arg == "git")
            && (args.get(1).is_some_and(|arg| arg == "identity-bind")
                || (args.get(1).is_some_and(|arg| arg == "account")
                    && args.get(2).is_some_and(|arg| arg == "save-reviewed")))
            && args.iter().any(|arg| arg == "--verify-online")
        {
            for key in [
                "XDG_CONFIG_HOME",
                "GH_CONFIG_DIR",
                "XDG_RUNTIME_DIR",
                "DBUS_SESSION_BUS_ADDRESS",
            ] {
                if let Some(value) = env::var_os(key) {
                    request.env_allowlist.insert(key.into(), value);
                }
            }
            request.timeout = Duration::from_secs(45);
        }
        // VR's controlled Git network runner may wait up to 60 seconds. Let VR finish
        // and publish its durable journal rather than killing it at the GUI's 30s default.
        // A GUI timeout is not permission to retry an uncertain push automatically.
        if args.first().is_some_and(|arg| arg == "git")
            && args.get(1).is_some_and(|arg| arg == "apply")
        {
            request.timeout = Duration::from_secs(90);
        }
        let output = self
            .process_runner
            .run(request, None)
            .await
            .map_err(|error| api_error(error.code, error.message, false))?;
        let result: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
            api_error(
                ErrorCode::MalformedOutput,
                "vr returned invalid Protocol 2 JSON.",
                false,
            )
        })?;
        if result.get("protocolVersion").and_then(Value::as_str) != Some("2.0")
            || result.get("tool").and_then(Value::as_str) != Some("vr")
            || result.get("requestId").and_then(Value::as_str) != Some(request_id)
        {
            return Err(api_error(
                ErrorCode::ProtocolMismatch,
                "VibeRemote Protocol 2 or request ID mismatch; legacy GUI data was not migrated.",
                false,
            ));
        }
        match result.get("ok").and_then(Value::as_bool) {
            Some(true)
                if output.exit_code == Some(0)
                    && result.get("error").is_some_and(Value::is_null) =>
            {
                result
                    .get("data")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .ok_or_else(|| {
                        api_error(ErrorCode::MalformedOutput, "vr returned no data.", false)
                    })
            }
            Some(false) => {
                let error = result.get("error");
                let code = error
                    .and_then(|v| v.get("code"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        api_error(
                            ErrorCode::MalformedOutput,
                            "vr returned an error without a code.",
                            false,
                        )
                    })?;
                let message = error
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("VibeRemote operation failed.");
                let mut mapped = crate::adapters::vr::map_vr_error(code, message);
                if self.isolated_vr_home.is_some()
                    && matches!(
                        code,
                        "BASELINE_RESET_REQUIRED" | "BASELINE_MIGRATION_REQUIRED"
                    )
                {
                    // Preserve only a structured classification for Atlas, not VR diagnostics.
                    mapped.details =
                        Some([("vrBaselineReviewRequired".into(), Value::Bool(true))].into());
                }
                Err(mapped)
            }
            _ => Err(api_error(
                ErrorCode::MalformedOutput,
                "vr returned an inconsistent result.",
                false,
            )),
        }
    }

    pub async fn vr_overview(&self, pair_id: &str) -> ApiResult<VrOverview> {
        let _ = pair_id;
        failure(api_error(ErrorCode::ProtocolMismatch, "Legacy GUI pair IDs are not VR Protocol 2 pair IDs. Use the VR core view or migrate explicitly.", false))
    }

    pub async fn preview_vr_sync(&self, request: VrSyncPreviewRequest) -> ApiResult<Value> {
        let _ = request;
        failure(api_error(ErrorCode::ProtocolMismatch, "Legacy GUI pair IDs cannot be used for VR sync. Create an explicit pair in VibeRemote and use Protocol 2 plans.", false))
    }

    fn resolve_pair_projects(
        &self,
        pair_id: &str,
    ) -> Result<(ProjectPair, StoredProject, StoredProject), ApiError> {
        let pair = self
            .repository
            .get_project_pair(pair_id)
            .map_err(|e| e.to_api_error())?
            .ok_or_else(|| api_error(ErrorCode::NotFound, "Project pair was not found.", false))?;
        let private = self
            .repository
            .get_project(&pair.private_project_id)
            .map_err(|e| e.to_api_error())?
            .ok_or_else(|| {
                api_error(ErrorCode::NotFound, "Private project was not found.", false)
            })?;
        let git = self
            .repository
            .get_project(&pair.git_project_id)
            .map_err(|e| e.to_api_error())?
            .ok_or_else(|| api_error(ErrorCode::NotFound, "Git project was not found.", false))?;
        Ok((pair, private, git))
    }

    pub fn create_private_project_diff_plans(
        &self,
        private_project_id: &str,
    ) -> ApiResult<OneToManyPlan> {
        let pairs = match self.repository.list_project_pairs() {
            Ok(pairs) => pairs
                .into_iter()
                .filter(|pair| pair.private_project_id == private_project_id)
                .collect::<Vec<_>>(),
            Err(error) => return failure(error.to_api_error()),
        };
        if pairs.is_empty() {
            return failure(api_error(
                ErrorCode::NotFound,
                "No project pairs were found for the private project.",
                false,
            ));
        }
        let private = match self.repository.get_project(private_project_id) {
            Ok(Some(project)) => project,
            Ok(None) => {
                return failure(api_error(
                    ErrorCode::NotFound,
                    "Private project was not found.",
                    false,
                ))
            }
            Err(error) => return failure(error.to_api_error()),
        };
        let mut contexts = Vec::with_capacity(pairs.len());
        for pair in pairs {
            let git = match self.repository.get_project(&pair.git_project_id) {
                Ok(Some(project)) => project,
                Ok(None) => {
                    return failure(api_error(
                        ErrorCode::NotFound,
                        "A paired Git project was not found.",
                        false,
                    ))
                }
                Err(error) => return failure(error.to_api_error()),
            };
            let profile = match self.repository.get_sync_profile(&pair.sync_profile_id) {
                Ok(Some(profile)) => profile,
                Ok(None) => {
                    return failure(api_error(
                        ErrorCode::NotFound,
                        "A paired sync profile was not found.",
                        false,
                    ))
                }
                Err(error) => return failure(error.to_api_error()),
            };
            let identity_version = match pair.default_git_identity_id.as_deref() {
                Some(id) => match self.repository.get_git_identity(id) {
                    Ok(Some(identity)) => identity.updated_at,
                    Ok(None) => {
                        return failure(api_error(
                            ErrorCode::NotFound,
                            "A paired Git identity was not found.",
                            false,
                        ))
                    }
                    Err(error) => return failure(error.to_api_error()),
                },
                None => "none".to_owned(),
            };
            let source_root =
                match resolve_pair_source_root(&private.path, pair.source_subpath.as_deref()) {
                    Ok(path) => path,
                    Err(error) => return failure(error),
                };
            contexts.push(SyncPlanContext {
                pair_id: pair.id,
                source_root,
                target_root: git.path,
                profile_id: profile.id,
                git_identity_id: pair.default_git_identity_id,
                profile_version: profile.version,
                identity_version,
                include_rules: profile.include_rules,
                exclude_rules: profile.exclude_rules,
                sensitive_rules: profile.sensitive_rules,
                required_rules: profile.required_rules,
                preserved_rules: profile.preserved_rules,
                forbidden_rules: profile.forbidden_rules,
            });
        }
        success(plan_one_to_many(self.repository.as_ref(), &contexts))
    }

    pub fn scan_workspace_preview(&self, root: WorkspaceRoot) -> ApiResult<WorkspaceScanResult> {
        let scanner = WorkspaceScanner::default();
        let cancellation = ScanCancellationToken::new();
        match scanner.scan(&root, &cancellation) {
            Ok(result) => success(result),
            Err(_) => failure(api_error(
                ErrorCode::SecurityBlocked,
                "Workspace preview was blocked by path policy.",
                false,
            )),
        }
    }

    pub fn create_diff_plan(
        &self,
        source_root: &Path,
        target_root: &Path,
        options: DiffOptions,
    ) -> ApiResult<SyncPlan> {
        match plan_directory_diff(source_root, target_root, &options) {
            Ok(plan) => success(plan),
            Err(error) => failure(api_error(
                error.code,
                "Diff plan could not be created.",
                false,
            )),
        }
    }

    fn discovery_config(&self) -> DiscoveryConfig {
        let mut explicit = BTreeMap::new();
        let bin = self.vibe_home.join("bin");
        let stored_tools = self.repository.list_tools().unwrap_or_default();
        for name in TOOL_NAMES {
            let managed = bin.join(executable_name(name));
            let approved = if managed.is_file() {
                vec![managed]
            } else {
                stored_tools
                    .iter()
                    .filter(|tool| tool.tool_name == name)
                    .map(|tool| PathBuf::from(&tool.executable_path))
                    .collect()
            };
            explicit.insert(name.to_owned(), approved);
        }
        let path_entries: Vec<PathBuf> = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect())
            .unwrap_or_default();
        let known_locations = BTreeMap::from([
            #[cfg(target_os = "macos")]
            (
                "gh".to_owned(),
                vec![
                    PathBuf::from("/opt/homebrew/bin/gh"),
                    PathBuf::from("/usr/local/bin/gh"),
                    PathBuf::from("/usr/bin/gh"),
                ],
            ),
        ]);
        DiscoveryConfig {
            explicit,
            known_locations,
            path_entries,
            // PATH is discovery-only. TODO 27 may populate this set exclusively
            // from persisted, explicit user approval of canonical executables.
            trusted_paths: Default::default(),
        }
    }

    fn recover_interrupted_tasks(&self) -> Result<(), ApiError> {
        let tasks = self.repository.list_tasks().map_err(|_| database_error())?;
        for task in tasks {
            if matches!(
                task.status,
                TaskStatus::Running | TaskStatus::WaitingConfirmation
            ) {
                self.transition_task(
                    &task.id,
                    TaskStatus::Failed,
                    task.progress,
                    Some("TASK_INTERRUPTED".to_owned()),
                )?;
            }
        }
        Ok(())
    }

    fn create_operation_task(
        &self,
        task_type: &str,
        project_id: Option<String>,
        risk_level: &str,
        command_preview: String,
    ) -> Result<Task, ApiError> {
        // tasks.project_id is a foreign key to projects. Some operation APIs are
        // pair-scoped, so normalize a supplied Pair ID to its Git project instead
        // of letting SQLite surface an opaque foreign-key DATABASE_ERROR.
        let project_id = match project_id {
            Some(id) => match self.repository.get_project(&id) {
                Ok(Some(_)) => Some(id),
                Ok(None) => match self.repository.get_project_pair(&id) {
                    Ok(Some(pair)) => Some(pair.git_project_id),
                    Ok(None) => {
                        return Err(api_error(
                            ErrorCode::NotFound,
                            "The task project or Pair was not found.",
                            false,
                        ))
                    }
                    Err(_) => return Err(database_error()),
                },
                Err(_) => return Err(database_error()),
            },
            None => None,
        };
        let task = Task {
            id: Uuid::new_v4().to_string(),
            request_id: Uuid::new_v4().to_string(),
            task_type: task_type.to_owned(),
            project_id,
            status: TaskStatus::Queued,
            risk_level: risk_level.to_owned(),
            progress: 0.0,
            command_preview,
            created_at: now_rfc3339(),
            started_at: None,
            finished_at: None,
            error_code: None,
        };
        self.repository
            .create_task(&task)
            .map_err(|error| error.to_api_error())?;
        Ok(task)
    }

    fn create_refresh_task(&self, tool_id: Option<&str>) -> Result<Task, ApiError> {
        let now = now_rfc3339();
        let task = Task {
            id: Uuid::new_v4().to_string(),
            request_id: Uuid::new_v4().to_string(),
            task_type: tool_id
                .map(|id| format!("tool_refresh:{id}"))
                .unwrap_or_else(|| "tool_discovery".to_owned()),
            project_id: None,
            status: TaskStatus::Queued,
            risk_level: "low".to_owned(),
            progress: 0.0,
            command_preview: tool_id
                .map(|id| format!("{id} capabilities --json"))
                .unwrap_or_else(|| "registered tools: version/capabilities".to_owned()),
            created_at: now,
            started_at: None,
            finished_at: None,
            error_code: None,
        };
        self.repository
            .create_task(&task)
            .map_err(|_| database_error())?;
        Ok(task)
    }

    fn task_status(&self, task_id: &str) -> Option<TaskStatus> {
        self.repository
            .get_task(task_id)
            .ok()
            .flatten()
            .map(|task| task.status)
    }

    fn fail_task(&self, task_id: &str, code: ErrorCode) -> Result<Task, ApiError> {
        self.transition_task(
            task_id,
            TaskStatus::Failed,
            1.0,
            Some(error_code_string(code).to_owned()),
        )
    }

    fn publish_task_progress(&self, task_id: &str, progress: u8) {
        if let Ok(Some(task)) = self.repository.get_task(task_id) {
            let mut event = TaskEvent::new(
                task_id,
                task.request_id,
                now_rfc3339(),
                TaskEventType::Progress,
            );
            event.progress = Some(progress.min(100));
            self.events.publish(event);
        }
    }

    fn transition_task(
        &self,
        task_id: &str,
        status: TaskStatus,
        progress: f64,
        error_code: Option<String>,
    ) -> Result<Task, ApiError> {
        let current = self
            .repository
            .get_task(task_id)
            .map_err(|error| error.to_api_error())?
            .ok_or_else(|| api_error(ErrorCode::NotFound, "Task was not found.", false))?;
        let now = now_rfc3339();
        let transition = TaskTransition {
            task_id: task_id.to_owned(),
            next_status: status,
            progress,
            started_at: (status == TaskStatus::Running && current.started_at.is_none())
                .then(|| now.clone()),
            finished_at: matches!(
                status,
                TaskStatus::Succeeded | TaskStatus::Failed | TaskStatus::Cancelled
            )
            .then(|| now.clone()),
            error_code: error_code.clone(),
        };
        self.repository
            .transition_with_audit(
                &transition,
                &AuditEntry {
                    id: Uuid::new_v4().to_string(),
                    task_id: Some(task_id.to_owned()),
                    event_type: format!("task_{}", status_name(status)),
                    summary: format!("Task {}", status_name(status)),
                    details: serde_json::json!({ "errorCode": error_code }),
                    created_at: now.clone(),
                },
            )
            .map_err(|error| error.to_api_error())?;
        let updated = self
            .repository
            .get_task(task_id)
            .map_err(|error| error.to_api_error())?
            .ok_or_else(database_error)?;
        let event_type = match status {
            TaskStatus::Running => TaskEventType::Started,
            TaskStatus::Succeeded => TaskEventType::Completed,
            TaskStatus::Failed => TaskEventType::Failed,
            TaskStatus::Cancelled => TaskEventType::Cancelled,
            TaskStatus::WaitingConfirmation => TaskEventType::WaitingConfirmation,
            TaskStatus::Queued => TaskEventType::Progress,
        };
        let mut event = TaskEvent::new(task_id, updated.request_id.clone(), now, event_type);
        event.progress = Some((progress.clamp(0.0, 1.0) * 100.0).round() as u8);
        if status == TaskStatus::Failed {
            event.error = Some(api_error(
                error_code
                    .as_deref()
                    .map(error_code_from_string)
                    .unwrap_or(ErrorCode::InternalError),
                "Task failed.",
                true,
            ));
        }
        self.events.publish(event);
        Ok(updated)
    }
}

struct ProductionProbeRunner {
    runner: Arc<TokioProcessRunner>,
    active_requests: Arc<Mutex<HashMap<String, Uuid>>>,
    task_id: String,
}

impl ProbeRunner for ProductionProbeRunner {
    fn run(&self, request: ProbeRequest) -> crate::adapters::tool::ProcessFuture<'_> {
        Box::pin(async move {
            let request_id = Uuid::new_v4();
            self.active_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(self.task_id.clone(), request_id);
            let mut process_request = ProcessRequest::new(request.executable, request_id);
            process_request.args = request.args;
            process_request.timeout = Duration::from_secs(15);
            process_request.stdout_limit = MAX_JSON_BYTES;
            process_request.stderr_limit = 1024 * 1024;
            process_request.line_limit = MAX_JSONL_LINE_BYTES;
            // Probe adapters own protocol parsing and legacy fallback. Capturing raw text here
            // lets a legacy tool return human-readable output without the process runner
            // rejecting it before the adapter can try `--version`.
            process_request.stream_mode = StreamMode::RawText;
            let result = self.runner.run(process_request, None).await;
            self.active_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&self.task_id);
            result
                .map(|output| ProbeOutput {
                    exit_code: output.exit_code,
                    stdout: output.stdout,
                    stderr: output.stderr,
                })
                .map_err(|error| api_error(error.code, error.message, true))
        })
    }
}

fn resolve_workspace_path(input: &str) -> Result<PathBuf, ApiError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Workspace path is required.",
            false,
        ));
    }
    let expanded = if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
        let home = env::var_os("HOME")
            .or_else(|| env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::PathInvalid,
                    "The user home directory could not be resolved.",
                    false,
                )
            })?;
        if trimmed == "~" {
            home
        } else {
            home.join(&trimmed[2..])
        }
    } else {
        PathBuf::from(trimmed)
    };
    if !expanded.is_absolute()
        || expanded
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Workspace path must be absolute and must not contain traversal.",
            false,
        ));
    }
    fs::canonicalize(&expanded).map_err(|_| {
        api_error(
            ErrorCode::PathInvalid,
            "Workspace directory does not exist or cannot be resolved.",
            false,
        )
    })
}

fn validate_workspace_input(input: &WorkspaceRootInput, path: &Path) -> Result<(), ApiError> {
    if input.name.trim().is_empty() || !(1..=12).contains(&input.scan_depth) {
        return Err(api_error(
            ErrorCode::InvalidArgument,
            "Workspace name and scan depth are invalid.",
            false,
        ));
    }
    let metadata = fs::metadata(path).map_err(|_| {
        api_error(
            ErrorCode::PathInvalid,
            "Workspace directory cannot be read.",
            false,
        )
    })?;
    if !metadata.is_dir() {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Workspace path must refer to a directory.",
            false,
        ));
    }
    if input
        .exclude_patterns
        .iter()
        .any(|pattern| pattern.trim().is_empty() || pattern.contains('\0'))
    {
        return Err(api_error(
            ErrorCode::InvalidArgument,
            "Workspace exclude patterns are invalid.",
            false,
        ));
    }
    Ok(())
}

fn stored_workspace_root(
    id: String,
    input: WorkspaceRootInput,
    path: PathBuf,
    created_at: String,
    updated_at: String,
) -> StoredWorkspaceRoot {
    StoredWorkspaceRoot {
        id,
        path: path.to_string_lossy().into_owned(),
        path_key: workspace_path_key(&path),
        display_name: input.name,
        root_type: workspace_root_type_name(input.root_type).to_owned(),
        platform: workspace_platform_name(input.platform).to_owned(),
        scan_depth: input.scan_depth,
        follow_symlinks: input.follow_symlinks,
        exclude_patterns: input.exclude_patterns,
        enabled: input.enabled,
        last_scanned_at: None,
        created_at,
        updated_at,
    }
}

fn workspace_root_dto(root: StoredWorkspaceRoot) -> WorkspaceRoot {
    WorkspaceRoot {
        id: root.id,
        name: root.display_name,
        root_type: match root.root_type.as_str() {
            "git" => WorkspaceRootType::Git,
            "snapshot" => WorkspaceRootType::Snapshot,
            "archive" => WorkspaceRootType::Archive,
            _ => WorkspaceRootType::Private,
        },
        path: PathBuf::from(root.path),
        platform: match root.platform.as_str() {
            "windows" => WorkspacePlatform::Windows,
            "macos" => WorkspacePlatform::Macos,
            "linux" => WorkspacePlatform::Linux,
            _ => WorkspacePlatform::Other,
        },
        scan_depth: usize::from(root.scan_depth),
        follow_symlinks: root.follow_symlinks,
        exclude_patterns: root.exclude_patterns,
        enabled: root.enabled,
        last_scanned_at: root.last_scanned_at,
    }
}

fn indexed_project_dto(project: StoredProject) -> IndexedProject {
    IndexedProject {
        id: project.id,
        workspace_root_id: project.workspace_root_id,
        name: project.name,
        path: project.path,
        kind: project.kind,
        labels: project.labels,
        favorite: project.favorite,
        hidden: project.hidden,
        status: if project.missing { "missing" } else { "ready" }.to_owned(),
        manually_configured: project.manually_configured,
        last_modified_at: project.last_modified_at,
        last_indexed_at: project.last_indexed_at,
    }
}

fn workspace_path_key(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

fn workspace_root_type_name(value: WorkspaceRootType) -> &'static str {
    match value {
        WorkspaceRootType::Private => "private",
        WorkspaceRootType::Git => "git",
        WorkspaceRootType::Snapshot => "snapshot",
        WorkspaceRootType::Archive => "archive",
    }
}

fn workspace_platform_name(value: WorkspacePlatform) -> &'static str {
    match value {
        WorkspacePlatform::Windows => "windows",
        WorkspacePlatform::Macos => "macos",
        WorkspacePlatform::Linux => "linux",
        WorkspacePlatform::Other => "other",
    }
}

fn project_kind_name(value: ProjectKind) -> &'static str {
    match value {
        ProjectKind::Plain => "plain",
        ProjectKind::Git => "git",
        ProjectKind::Vv => "vv",
        ProjectKind::GitAndVv => "git_and_vv",
    }
}

fn stored_tool(tool: &ToolInstallation) -> Option<StoredTool> {
    let path = tool.executable_path.as_ref()?;
    Some(StoredTool {
        id: tool.tool_name.clone(),
        tool_name: tool.tool_name.clone(),
        executable_path: path.to_string_lossy().into_owned(),
        version: tool.version.clone(),
        protocol_version: tool.protocol_version.clone(),
        capabilities: tool
            .capabilities
            .as_ref()
            .map(|value| {
                value
                    .commands
                    .iter()
                    .map(|command| command.name.clone())
                    .collect()
            })
            .unwrap_or_default(),
        health_status: match tool.health_status {
            ToolHealth::Healthy => ToolHealthStatus::Healthy,
            ToolHealth::Missing => ToolHealthStatus::Missing,
            ToolHealth::Untrusted => ToolHealthStatus::Untrusted,
            ToolHealth::Legacy => ToolHealthStatus::Legacy,
            ToolHealth::Incompatible => ToolHealthStatus::Incompatible,
            ToolHealth::Error => ToolHealthStatus::Error,
        },
        last_checked_at: millis_to_rfc3339(tool.last_checked_at),
    })
}

fn merge_stored_tools(stored: Vec<StoredTool>) -> Vec<ToolInfo> {
    let by_name = stored
        .into_iter()
        .map(|tool| (tool.tool_name.clone(), tool))
        .collect::<HashMap<_, _>>();
    TOOL_NAMES
        .iter()
        .map(|name| {
            by_name
                .get(*name)
                .map(stored_tool_info)
                .unwrap_or_else(|| ToolInfo {
                    id: (*name).to_owned(),
                    name: display_name(name).to_owned(),
                    path: None,
                    version: None,
                    protocol_version: None,
                    health: "missing".to_owned(),
                    capabilities: Vec::new(),
                    error: Some(ToolDisplayError {
                        code: "DEPENDENCY_MISSING".to_owned(),
                        message: "Tool was not found in approved paths.".to_owned(),
                    }),
                    checked_at: now_rfc3339(),
                })
        })
        .collect()
}

fn stored_tool_info(tool: &StoredTool) -> ToolInfo {
    let health = match tool.health_status {
        ToolHealthStatus::Healthy | ToolHealthStatus::Legacy => "healthy",
        ToolHealthStatus::Missing => "missing",
        ToolHealthStatus::Untrusted => "untrusted",
        ToolHealthStatus::Unknown | ToolHealthStatus::Incompatible => "incompatible",
        ToolHealthStatus::Error => "error",
    };
    ToolInfo {
        id: tool.tool_name.clone(),
        name: display_name(&tool.tool_name).to_owned(),
        path: Some(tool.executable_path.clone()),
        version: tool.version.clone(),
        protocol_version: tool.protocol_version.clone(),
        health: health.to_owned(),
        capabilities: tool.capabilities.clone(),
        error: (health != "healthy").then(|| ToolDisplayError {
            code: match health {
                "missing" => "DEPENDENCY_MISSING",
                "untrusted" => "SECURITY_BLOCKED",
                "incompatible" => "PROTOCOL_MISMATCH",
                _ => "MALFORMED_OUTPUT",
            }
            .to_owned(),
            message: "Tool requires review before use.".to_owned(),
        }),
        checked_at: tool.last_checked_at.clone(),
    }
}

fn task_info(task: Task) -> TaskInfo {
    let tool_id = task
        .task_type
        .strip_prefix("tool_refresh:")
        .filter(|name| TOOL_NAMES.contains(name))
        .unwrap_or("git")
        .to_owned();
    TaskInfo {
        id: task.id,
        title: if task.task_type == "tool_discovery" {
            "Detect approved CLI tools".to_owned()
        } else {
            format!("Refresh {tool_id}")
        },
        tool_id,
        status: task.status,
        progress: (task.progress.clamp(0.0, 1.0) * 100.0).round() as u8,
        started_at: task.started_at,
        finished_at: task.finished_at,
        error: task.error_code.map(|code| ToolDisplayError {
            message: if code == "PROCESS_CANCELLED" {
                "Cancelled by user".to_owned()
            } else {
                "Task failed".to_owned()
            },
            code,
        }),
        logs: Vec::new(),
    }
}

pub fn resolve_vibe_home(default_app_data: &Path) -> PathBuf {
    env::var_os("VIBE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_app_data.to_path_buf())
}

fn display_name(name: &str) -> &str {
    match name {
        "git" => "Git",
        "gh" => "GitHub CLI",
        "vv" => "VibeVersion",
        "vr" => "VibeRemote",
        "vc" => "VibeCommand",
        "acf" => "Agent Context Forge",
        "vs" => "VibeSearch",
        _ => name,
    }
}

fn executable_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

fn status_name(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Queued => "queued",
        TaskStatus::Running => "running",
        TaskStatus::WaitingConfirmation => "waiting_confirmation",
        TaskStatus::Succeeded => "succeeded",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "cancelled",
    }
}

fn error_code_string(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidArgument => "INVALID_ARGUMENT",
        ErrorCode::NotFound => "NOT_FOUND",
        ErrorCode::PathInvalid => "PATH_INVALID",
        ErrorCode::Conflict => "CONFLICT",
        ErrorCode::NetworkError => "NETWORK_ERROR",
        ErrorCode::DependencyMissing => "DEPENDENCY_MISSING",
        ErrorCode::ProtocolMismatch => "PROTOCOL_MISMATCH",
        ErrorCode::MalformedOutput => "MALFORMED_OUTPUT",
        ErrorCode::OutputLimitExceeded => "OUTPUT_LIMIT_EXCEEDED",
        ErrorCode::AuthRequired => "AUTH_REQUIRED",
        ErrorCode::KeyringUnavailable => "KEYRING_UNAVAILABLE",
        ErrorCode::SecurityBlocked => "SECURITY_BLOCKED",
        ErrorCode::ProcessTimeout => "PROCESS_TIMEOUT",
        ErrorCode::ProcessCancelled => "PROCESS_CANCELLED",
        ErrorCode::IoError => "IO_ERROR",
        ErrorCode::DatabaseError => "DATABASE_ERROR",
        ErrorCode::InternalError => "INTERNAL_ERROR",
    }
}

fn error_code_from_string(code: &str) -> ErrorCode {
    match code {
        "INVALID_ARGUMENT" => ErrorCode::InvalidArgument,
        "NOT_FOUND" => ErrorCode::NotFound,
        "PATH_INVALID" => ErrorCode::PathInvalid,
        "CONFLICT" => ErrorCode::Conflict,
        "NETWORK_ERROR" => ErrorCode::NetworkError,
        "DEPENDENCY_MISSING" => ErrorCode::DependencyMissing,
        "PROTOCOL_MISMATCH" => ErrorCode::ProtocolMismatch,
        "MALFORMED_OUTPUT" => ErrorCode::MalformedOutput,
        "OUTPUT_LIMIT_EXCEEDED" => ErrorCode::OutputLimitExceeded,
        "AUTH_REQUIRED" => ErrorCode::AuthRequired,
        "KEYRING_UNAVAILABLE" => ErrorCode::KeyringUnavailable,
        "SECURITY_BLOCKED" => ErrorCode::SecurityBlocked,
        "PROCESS_TIMEOUT" => ErrorCode::ProcessTimeout,
        "PROCESS_CANCELLED" => ErrorCode::ProcessCancelled,
        "IO_ERROR" => ErrorCode::IoError,
        "DATABASE_ERROR" => ErrorCode::DatabaseError,
        _ => ErrorCode::InternalError,
    }
}

fn git_identity_from_input(
    id: String,
    input: GitIdentityInput,
    created_at: String,
    updated_at: String,
) -> GitIdentity {
    GitIdentity {
        id,
        name: input.name,
        provider: input.provider,
        host: input.host,
        username: input.username,
        email: input.email,
        auth_method: input.auth_method,
        credential_reference: input.credential_reference,
        ssh_host_alias: input.ssh_host_alias,
        commit_author_name: input.commit_author_name,
        commit_author_email: input.commit_author_email,
        signing_method: input.signing_method,
        signing_key_reference: input.signing_key_reference,
        created_at,
        updated_at,
    }
}

fn find_executable(name: &str) -> Option<PathBuf> {
    if let Some(path) = env::var_os("PATH") {
        if let Some(candidate) = env::split_paths(&path)
            .map(|directory| directory.join(executable_name(name)))
            .find(|candidate| candidate.is_file())
        {
            return Some(candidate);
        }
    }
    // GUI apps launched from Finder/Launchpad often inherit a minimal PATH on macOS.
    // Check standard package-manager locations so GitHub authorization remains usable.
    #[cfg(target_os = "macos")]
    for directory in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        let candidate = Path::new(directory).join(executable_name(name));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn read_github_device_code_from_clipboard() -> Option<String> {
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("/usr/bin/pbpaste")
        .output()
        .ok()?;

    #[cfg(target_os = "windows")]
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Clipboard -Raw"])
        .output()
        .ok()?;

    #[cfg(all(unix, not(target_os = "macos")))]
    let output = std::process::Command::new("sh")
        .args([
            "-c",
            "command -v wl-paste >/dev/null && wl-paste -n || xclip -selection clipboard -o",
        ])
        .output()
        .ok()?;

    let value = String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_uppercase();
    let valid = value.len() == 9
        && value.as_bytes()[4] == b'-'
        && value
            .chars()
            .enumerate()
            .all(|(index, character)| index == 4 || character.is_ascii_alphanumeric());
    valid.then_some(value)
}

fn open_github_device_authorization_page() -> std::io::Result<()> {
    const DEVICE_URL: &str = "https://github.com/login/device";

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(DEVICE_URL)
            .spawn()?;
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", DEVICE_URL])
            .spawn()?;
        return Ok(());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(DEVICE_URL)
            .spawn()?;
        return Ok(());
    }

    #[allow(unreachable_code)]
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "opening a browser is unsupported on this platform",
    ))
}

fn add_user_environment(request: &mut ProcessRequest) {
    for key in [
        "HOME",
        "USERPROFILE",
        "PATH",
        "LANG",
        "LC_ALL",
        "TMPDIR",
        "TEMP",
        "SYSTEMROOT",
    ] {
        if let Some(value) = env::var_os(key) {
            request.env_allowlist.insert(OsString::from(key), value);
        }
    }
}

fn normalize_source_subpath(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().replace('\\', "/"))
        .filter(|value| !value.is_empty())
}

fn resolve_pair_source_root(
    private_root: &str,
    source_subpath: Option<&str>,
) -> Result<String, ApiError> {
    let private = Path::new(private_root);
    let canonical_private = std::fs::canonicalize(private).map_err(|_| {
        api_error(
            ErrorCode::SecurityBlocked,
            "Private project path could not be resolved safely.",
            false,
        )
    })?;
    let Some(source_subpath) = source_subpath else {
        return Ok(canonical_private.to_string_lossy().into_owned());
    };
    let relative = Path::new(source_subpath);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Pair source subpath must stay inside the private project.",
            false,
        ));
    }
    let source = std::fs::canonicalize(canonical_private.join(relative)).map_err(|_| {
        api_error(
            ErrorCode::NotFound,
            "The configured pair source subpath does not exist.",
            false,
        )
    })?;
    if !source.is_dir() || !source.starts_with(&canonical_private) {
        return Err(api_error(
            ErrorCode::SecurityBlocked,
            "The configured pair source subpath escaped the private project.",
            false,
        ));
    }
    Ok(source.to_string_lossy().into_owned())
}

fn api_error(code: ErrorCode, message: impl Into<String>, retryable: bool) -> ApiError {
    ApiError {
        code,
        message: message.into(),
        retryable,
        details: None,
    }
}

fn confirmation_api_error(error: crate::services::confirmation::ConfirmationError) -> ApiError {
    let message = match error {
        crate::services::confirmation::ConfirmationError::NotFoundOrUsed => {
            "Confirmation is invalid or already used."
        }
        crate::services::confirmation::ConfirmationError::Expired => "Confirmation has expired.",
        crate::services::confirmation::ConfirmationError::PlanChanged => {
            "Confirmation does not match the current plan."
        }
    };
    api_error(ErrorCode::Conflict, message, false)
}

fn automation_api_error(error: AutomationError) -> ApiError {
    match error {
        AutomationError::NotFound(message) => api_error(ErrorCode::NotFound, message, false),
        AutomationError::Conflict(message) => api_error(ErrorCode::Conflict, message, false),
        AutomationError::AuthorizationRequired(message) | AutomationError::Capability(message) => {
            api_error(ErrorCode::SecurityBlocked, message, false)
        }
        AutomationError::InvalidDefinition(message) => {
            api_error(ErrorCode::InvalidArgument, message, false)
        }
        AutomationError::Storage(_) => database_error(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn database_error() -> ApiError {
    api_error(
        ErrorCode::DatabaseError,
        "Local data could not be accessed.",
        true,
    )
}

fn git_remote_selection_key(repository_name: &str, remote_name: &str) -> String {
    format!("{repository_name}::{remote_name}")
}

fn parse_git_remote_selection_key(value: &str) -> Option<(&str, &str)> {
    let (repository, remote) = value.split_once("::")?;
    (!repository.is_empty() && !remote.is_empty()).then_some((repository, remote))
}

fn resolve_git_repository_target(
    project_path: &Path,
    repository_name: &str,
) -> Result<PathBuf, ApiError> {
    if repository_name.is_empty()
        || repository_name == "."
        || repository_name == ".."
        || repository_name.contains('/')
        || repository_name.contains('\\')
    {
        return Err(api_error(
            ErrorCode::PathInvalid,
            "Repository selection is invalid.",
            false,
        ));
    }
    git_repository_targets(project_path)?
        .into_iter()
        .find(|path| path.file_name().and_then(|value| value.to_str()) == Some(repository_name))
        .ok_or_else(|| {
            api_error(
                ErrorCode::NotFound,
                "The selected repository folder was not found.",
                false,
            )
        })
}

fn git_remote_identity_summary(identity: &GitIdentity) -> RemoteIdentitySummary {
    RemoteIdentitySummary {
        id: identity.id.clone(),
        name: identity.name.clone(),
        provider: identity.provider.clone(),
        host: identity.host.clone(),
        auth_method: identity.auth_method.to_string(),
        commit_author_name: identity.commit_author_name.clone(),
        commit_author_email: identity.commit_author_email.clone(),
    }
}

fn git_repository_targets(project_path: &Path) -> Result<Vec<PathBuf>, ApiError> {
    let repositories = project_path.join("repositories");
    let metadata = fs::symlink_metadata(&repositories).map_err(|_| {
        api_error(
            ErrorCode::PathInvalid,
            "Git Workspace projects must contain a repositories folder.",
            false,
        )
    })?;
    if is_link_like(&metadata) || !metadata.is_dir() {
        return Err(api_error(
            ErrorCode::SecurityBlocked,
            "The repositories path must be a real directory, not a symlink or file.",
            false,
        ));
    }
    let canonical_project = fs::canonicalize(project_path).map_err(|_| {
        api_error(
            ErrorCode::PathInvalid,
            "Git Workspace project path could not be resolved.",
            false,
        )
    })?;
    let mut targets = fs::read_dir(&repositories)
        .map_err(|_| {
            api_error(
                ErrorCode::IoError,
                "The repositories folder could not be read.",
                true,
            )
        })?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let metadata = fs::symlink_metadata(entry.path()).ok()?;
            (!is_link_like(&metadata) && metadata.is_dir()).then_some(entry.path())
        })
        .filter_map(|path| fs::canonicalize(path).ok())
        .filter(|path| path.starts_with(&canonical_project))
        .collect::<Vec<_>>();
    targets.sort();
    if targets.is_empty() {
        return Err(api_error(
            ErrorCode::NotFound,
            "No repository folders were found directly under the project's repositories folder.",
            false,
        ));
    }
    Ok(targets)
}

fn success<T>(data: T) -> ApiResult<T> {
    ApiResult::success(data, Uuid::new_v4().to_string())
}

fn failure<T>(error: ApiError) -> ApiResult<T> {
    ApiResult::failure(error, Uuid::new_v4().to_string())
}

fn now_rfc3339() -> String {
    millis_to_rfc3339(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX),
    )
}

fn millis_to_rfc3339(millis: u64) -> String {
    let seconds = (millis / 1000) as i64;
    let fraction = millis % 1000;
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = day_seconds / 3_600;
    let minute = (day_seconds % 3_600) / 60;
    let second = day_seconds % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{fraction:03}Z")
}

fn vr_core_args(
    operation: &str,
    id: Option<&str>,
    direction: Option<&str>,
    options: Option<&Value>,
) -> Result<Vec<OsString>, ApiError> {
    let field = |key: &str| {
        options
            .and_then(|v| v.get(key))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(OsString::from)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::InvalidArgument,
                    format!("Missing VR field: {key}"),
                    false,
                )
            })
    };
    let required_id = || {
        id.filter(|s| !s.is_empty())
            .map(OsString::from)
            .ok_or_else(|| {
                api_error(
                    ErrorCode::InvalidArgument,
                    "An explicit VR pair or plan ID is required.",
                    false,
                )
            })
    };
    let confirmed = || {
        if options
            .and_then(|v| v.get("confirm"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            Ok(())
        } else {
            Err(api_error(
                ErrorCode::InvalidArgument,
                "Explicit confirmation is required before applying a VR plan.",
                false,
            ))
        }
    };
    let args = match operation {
        "project.init" => {
            let mut args = vec![
                "project".into(),
                "init".into(),
                field("name")?,
                "--private".into(),
                field("private")?,
                "--git".into(),
                field("git")?,
            ];
            if let Some(profile) = options
                .and_then(|v| v.get("profile"))
                .and_then(Value::as_str)
            {
                if !profile.is_empty() {
                    args.extend(["--profile".into(), profile.into()]);
                }
            }
            if options
                .and_then(|v| v.get("confirm"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                args.push("--yes".into());
            }
            args
        }
        "pair.add" => vec![
            "pair".into(),
            "add".into(),
            field("name")?,
            "--private".into(),
            field("private")?,
            "--git".into(),
            field("git")?,
        ],
        "pair.rename" => vec![
            "pair".into(),
            "rename".into(),
            required_id()?,
            field("name")?,
        ],
        "pair.remove" => vec!["pair".into(), "remove".into(), required_id()?],
        "pair.set-profile" => vec![
            "pair".into(),
            "set-profile".into(),
            required_id()?,
            field("profile")?,
        ],
        "pair.list" => vec!["pair".into(), "list".into()],
        "pair.show" => vec!["pair".into(), "show".into(), required_id()?],
        "profile.add" | "profile.set" => {
            let mut args = vec![
                OsString::from("profile"),
                OsString::from(if operation == "profile.add" {
                    "add"
                } else {
                    "set"
                }),
                if operation == "profile.add" {
                    field("name")?
                } else {
                    required_id()?
                },
            ];
            if operation == "profile.set" {
                args.push("--replace".into());
            }
            for (key, flag) in [
                ("include", "--include"),
                ("exclude", "--exclude"),
                ("preserve", "--preserve"),
            ] {
                if let Some(values) = options.and_then(|v| v.get(key)) {
                    let values = values.as_array().ok_or_else(|| {
                        api_error(
                            ErrorCode::InvalidArgument,
                            "VR rule list must be an array.",
                            false,
                        )
                    })?;
                    for value in values {
                        let rule = value.as_str().ok_or_else(|| {
                            api_error(
                                ErrorCode::InvalidArgument,
                                "VR rule must be a string.",
                                false,
                            )
                        })?;
                        args.push(flag.into());
                        args.push(rule.into());
                    }
                }
            }
            args
        }
        "profile.remove" => vec!["profile".into(), "remove".into(), required_id()?],
        "profile.list" => vec!["profile".into(), "list".into()],
        "profile.show" => vec!["profile".into(), "show".into(), required_id()?],
        "sync.plan" => {
            let direction = direction.unwrap_or("bidirectional");
            if !matches!(
                direction,
                "bidirectional" | "private-to-git" | "git-to-private"
            ) {
                return Err(api_error(
                    ErrorCode::InvalidArgument,
                    "Invalid VR sync direction.",
                    false,
                ));
            }
            vec![
                "sync".into(),
                "plan".into(),
                required_id()?,
                "--direction".into(),
                direction.into(),
            ]
        }
        "sync.show" => vec!["sync".into(), "show".into(), required_id()?],
        "sync.plans" => vec!["sync".into(), "plans".into()],
        "sync.apply" => {
            confirmed()?;
            vec![
                "sync".into(),
                "apply".into(),
                required_id()?,
                "--yes".into(),
            ]
        }
        "sync.pending" => vec!["sync".into(), "pending".into()],
        "sync.inspect" => vec!["sync".into(), "inspect".into(), required_id()?],
        "sync.recover" => {
            confirmed()?;
            if options
                .and_then(|v| v.get("rollback"))
                .and_then(Value::as_bool)
                != Some(true)
            {
                return Err(api_error(
                    ErrorCode::InvalidArgument,
                    "Explicit rollback approval required.",
                    false,
                ));
            }
            vec![
                "sync".into(),
                "recover".into(),
                required_id()?,
                "--rollback".into(),
                "--yes".into(),
            ]
        }
        "sync.baseline-reset" => {
            confirmed()?;
            vec![
                "sync".into(),
                "baseline-reset".into(),
                required_id()?,
                "--yes".into(),
            ]
        }
        "git.attach-github" => {
            let mut args = vec![
                "git".into(),
                "attach-github".into(),
                required_id()?,
                "--owner".into(),
                field("owner")?,
                "--repository".into(),
                field("repository")?,
            ];
            if options
                .and_then(|v| v.get("confirm"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                args.push("--yes".into());
            }
            args
        }
        "git.identity" => vec!["git".into(), "identity".into(), required_id()?],
        "git.identity-bind" => {
            confirmed()?;
            let mut args = vec![
                "git".into(),
                "identity-bind".into(),
                required_id()?,
                "--remote".into(),
                field("remote")?,
                "--identity-ref".into(),
                field("identityRef")?,
                "--yes".into(),
            ];
            if options
                .and_then(|v| v.get("allowExternalAuth"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                args.push("--allow-external-auth".into());
            }
            for (key, flag) in [
                ("sshPublicKey", "--ssh-public-key"),
                ("sshKnownHosts", "--ssh-known-hosts"),
            ] {
                if let Some(value) = options
                    .and_then(|v| v.get(key))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    args.extend([flag.into(), value.into()]);
                }
            }
            args
        }
        "git.status" => vec!["git".into(), "status".into(), required_id()?],
        "git.plans" => vec!["git".into(), "plans".into()],
        "git.stage" | "git.commit" => {
            let mut args = vec![
                "git".into(),
                OsString::from(if operation == "git.stage" {
                    "stage"
                } else {
                    "commit"
                }),
                required_id()?,
            ];
            let paths = options
                .and_then(|v| v.get("paths"))
                .and_then(Value::as_array)
                .filter(|p| !p.is_empty())
                .ok_or_else(|| {
                    api_error(
                        ErrorCode::InvalidArgument,
                        "Select explicit Git paths.",
                        false,
                    )
                })?;
            for path in paths {
                args.push("--path".into());
                args.push(
                    path.as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            api_error(ErrorCode::InvalidArgument, "Invalid Git path.", false)
                        })?
                        .into(),
                );
            }
            if operation == "git.commit" {
                for (flag, key) in [
                    ("--message", "message"),
                    ("--author-name", "authorName"),
                    ("--author-email", "authorEmail"),
                ] {
                    args.push(flag.into());
                    args.push(field(key)?);
                }
                // Signing is not silently bypassed: the user must explicitly opt out.
                if options
                    .and_then(|v| v.get("unsigned"))
                    .and_then(Value::as_bool)
                    != Some(true)
                {
                    return Err(api_error(
                        ErrorCode::InvalidArgument,
                        "Explicit unsigned Git commit approval required.",
                        false,
                    ));
                }
                args.push("--unsigned".into());
            }
            args
        }
        "git.fetch" | "git.pull" | "git.push" => {
            let mut args = vec![
                "git".into(),
                OsString::from(operation.strip_prefix("git.").unwrap_or_default()),
                required_id()?,
            ];
            for (flag, key) in [
                ("--remote", "remote"),
                ("--branch", "branch"),
                ("--identity-ref", "identityRef"),
            ] {
                args.push(flag.into());
                args.push(field(key)?);
            }
            if options
                .and_then(|v| v.get("allowExternalAuth"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                args.push("--allow-external-auth".into());
            }
            args
        }
        "git.show" => vec!["git".into(), "show".into(), required_id()?],
        "git.apply" => {
            confirmed()?;
            vec!["git".into(), "apply".into(), required_id()?, "--yes".into()]
        }
        "git.pending" => vec!["git".into(), "pending".into()],
        "git.inspect" => vec!["git".into(), "inspect".into(), required_id()?],
        "git.recover" => {
            confirmed()?;
            if options
                .and_then(|v| v.get("acknowledgeUncertain"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                return Err(api_error(ErrorCode::InvalidArgument, "Uncertain pushes need independent remote verification; use VR's manual recovery procedure.", false));
            }
            vec![
                "git".into(),
                "recover".into(),
                required_id()?,
                "--yes".into(),
            ]
        }
        _ => {
            return Err(api_error(
                ErrorCode::InvalidArgument,
                "Unsupported VR core operation.",
                false,
            ))
        }
    };
    Ok(args)
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

// Explicit allowlist: no shell, no arbitrary CLI forwarding, no implicit confirmation.
#[cfg(test)]
mod vr_core_contract_tests {
    use super::*;

    #[test]
    fn setup_binding_and_recovery_require_explicit_intent() {
        let init = serde_json::json!({"name":"demo", "private":"/private", "git":"/git"});
        let preview = vr_core_args("project.init", None, None, Some(&init)).unwrap();
        assert!(!preview.contains(&OsString::from("--yes")));
        let approved =
            serde_json::json!({"name":"demo", "private":"/private", "git":"/git", "confirm":true});
        assert!(vr_core_args("project.init", None, None, Some(&approved))
            .unwrap()
            .contains(&OsString::from("--yes")));
        let attach = serde_json::json!({"owner":"Okumai","repository":"demo"});
        let preview = vr_core_args("git.attach-github", Some("pair"), None, Some(&attach)).unwrap();
        assert!(!preview.contains(&OsString::from("--yes")));
        assert!(vr_core_args(
            "git.attach-github",
            Some("pair"),
            None,
            Some(&serde_json::json!({"owner":"Okumai","repository":"demo","confirm":true}))
        )
        .unwrap()
        .contains(&OsString::from("--yes")));
        for op in [
            "git.identity-bind",
            "git.recover",
            "sync.recover",
            "sync.baseline-reset",
        ] {
            assert!(vr_core_args(op, Some("id"), None, None).is_err(), "{op}");
        }
        assert!(vr_core_args(
            "sync.recover",
            Some("id"),
            None,
            Some(&serde_json::json!({"confirm":true}))
        )
        .is_err());
        assert!(vr_core_args(
            "sync.recover",
            Some("id"),
            None,
            Some(&serde_json::json!({"confirm":true, "rollback":true}))
        )
        .unwrap()
        .contains(&OsString::from("--rollback")));
        assert!(!vr_core_args(
            "git.recover",
            Some("id"),
            None,
            Some(&serde_json::json!({"confirm":true}))
        )
        .unwrap()
        .contains(&OsString::from("--acknowledge-uncertain")));
        assert!(vr_core_args(
            "git.recover",
            Some("id"),
            None,
            Some(&serde_json::json!({"confirm":true,"acknowledgeUncertain":true}))
        )
        .is_err());
        let binding = serde_json::json!({"remote":"origin", "identityRef":"test", "confirm":true});
        assert!(
            vr_core_args("git.identity-bind", Some("pair"), None, Some(&binding))
                .unwrap()
                .contains(&OsString::from("--yes"))
        );
        assert!(vr_core_args(
            "git.push",
            Some("pair"),
            None,
            Some(&serde_json::json!({"remote":"origin", "branch":"main", "identityRef":"test"}))
        )
        .is_ok());
    }

    #[test]
    fn only_known_operations_and_directions_are_accepted() {
        assert!(vr_core_args("push", Some("id"), None, None).is_err());
        assert!(vr_core_args("sync.plan", Some("id"), Some("private_to_git"), None).is_err());
        assert!(vr_core_args("sync.apply", None, None, None).is_err());
        assert!(vr_core_args("sync.apply", Some("plan-id"), None, None).is_err());
        assert!(vr_core_args("git.apply", Some("plan-id"), None, None).is_err());
        assert_eq!(
            vr_core_args("sync.plans", None, None, None).unwrap(),
            vec![OsString::from("sync"), OsString::from("plans")]
        );
        assert_eq!(
            vr_core_args("git.plans", None, None, None).unwrap(),
            vec![OsString::from("git"), OsString::from("plans")]
        );
        assert_eq!(
            vr_core_args(
                "sync.apply",
                Some("plan-id"),
                None,
                Some(&serde_json::json!({"confirm": true}))
            )
            .unwrap(),
            vec![
                OsString::from("sync"),
                OsString::from("apply"),
                OsString::from("plan-id"),
                OsString::from("--yes")
            ]
        );
        assert!(vr_core_args("git.commit", Some("pair"), None,
            Some(&serde_json::json!({"paths":["file"],"message":"x","authorName":"a","authorEmail":"a@b"}))).is_err());
        assert!(vr_core_args(
            "profile.add",
            None,
            None,
            Some(&serde_json::json!({"name":"ok","exclude":"bad"}))
        )
        .is_err());
        assert_eq!(
            vr_core_args(
                "git.stage",
                Some("pair"),
                None,
                Some(&serde_json::json!({"paths":["--not-an-option"]}))
            )
            .unwrap(),
            vec!["git", "stage", "pair", "--path", "--not-an-option"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );
    }
}
