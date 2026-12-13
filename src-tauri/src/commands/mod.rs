use crate::domain::sync::{DiffOptions, SyncPlan};
use crate::domain::workspace::{WorkspaceRoot, WorkspaceScanResult};
use crate::domain::{ApiResult, BootstrapInfo};
use crate::error::{ApiError, ErrorCode};
use crate::integration::{
    AppSettings, AppState, GitHubAuthorizationResult, GitIdentityInput, IndexedProject,
    IndexedProjectPage, ProjectConfigurationInput, ProjectListQuery, ProjectPairInput,
    SyncProfileInput, TaskInfo, ToolInfo, UiSettings, UiSettingsUpdate, VrOverview,
    VrSyncPreviewRequest, WorkspaceImpact, WorkspaceRootInput, WorkspaceScan,
};
use crate::repositories::{
    AuditPage, AuditQuery, GitIdentity, ProjectPair, RemoveProjectPairPreview, SyncProfile,
};
use crate::services::advanced_sync::{
    AdvancedApplyRequest, AdvancedApplyResult, AdvancedSyncSettings, BidirectionalPlan,
    ConflictDecision, OneToManyPlan, ResolutionSet,
};
use crate::services::automation::{AutomationDefinition, AutomationRun};
use crate::services::confirmation::ConfirmationChallenge;
use crate::services::git_advanced::{
    CommitPlan, CommitResult, GitWorkingTreeStatus, MultiRemotePublishPlan,
    MultiRemotePublishResult, RemotePublishMode,
};
use crate::services::git_network::{GitNetworkOperation, GitNetworkPreview, GitNetworkResult};
use crate::services::git_remote::GitRemote;
use crate::services::snapshot_catalog::{SnapshotDetail, SnapshotQuery, SnapshotRecord};
use crate::services::transform_workflow::{
    TransformWorkflowExecution, TransformWorkflowPlan, WorkflowCommandSpec,
    WorkflowExecutionRequest,
};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, State, Window};
use uuid::Uuid;

#[tauri::command]
pub async fn create_safety_snapshot(
    state: State<'_, AppState>,
    project_id: String,
    request_id: String,
) -> Result<ApiResult<String>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.create_safety_snapshot(&project_id, &request_id)
    })
    .await
    .map_err(|_| "Safety snapshot worker failed".into())
}

#[tauri::command]
pub async fn verify_safety_snapshot(
    state: State<'_, AppState>,
    project_id: String,
    record_id: String,
    request_id: String,
) -> Result<ApiResult<crate::services::pre_sync_snapshot::VerifiedSnapshotSummary>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.verify_safety_snapshot(&project_id, &record_id, &request_id)
    })
    .await
    .map_err(|_| "Snapshot verification worker failed".into())
}

#[tauri::command]
pub async fn list_safety_snapshots(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<ApiResult<Vec<String>>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.list_safety_snapshots(&project_id))
        .await
        .map_err(|_| "Snapshot catalog worker failed".into())
}

#[tauri::command]
pub fn list_snapshots(
    state: State<'_, AppState>,
    query: SnapshotQuery,
) -> ApiResult<Vec<SnapshotRecord>> {
    state.list_snapshots(query)
}

#[tauri::command]
pub async fn preview_vv_save(
    state: State<'_, AppState>,
    project_id: String,
    tag: String,
) -> Result<ApiResult<crate::integration::VvSavePreview>, String> {
    Ok(state.preview_vv_save(&project_id, &tag).await)
}

#[tauri::command]
pub async fn review_vv_save(
    state: State<'_, AppState>,
    project_id: String,
    tag: String,
    message: String,
) -> Result<ApiResult<crate::integration::SaveReview>, String> {
    Ok(state.review_vv_save(&project_id, &tag, &message).await)
}

#[tauri::command]
pub async fn apply_vv_save(
    state: State<'_, AppState>,
    confirmation_id: Uuid,
) -> Result<ApiResult<crate::integration::SaveOutcome>, String> {
    Ok(state.apply_vv_save(confirmation_id).await)
}

#[tauri::command]
pub fn discard_vv_save(state: State<'_, AppState>, confirmation_id: Uuid) -> ApiResult<bool> {
    state.discard_vv_save(confirmation_id)
}

#[tauri::command]
pub async fn diagnose_vv_catalog(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<ApiResult<crate::services::snapshot_catalog::CatalogDiagnosis>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.diagnose_vv_catalog(&project_id))
        .await
        .map_err(|_| "VV catalog worker failed".into())
}

#[tauri::command]
pub fn get_snapshot(
    state: State<'_, AppState>,
    project_id: String,
    snapshot_id: String,
) -> ApiResult<SnapshotDetail> {
    state.get_snapshot(&project_id, &snapshot_id)
}

fn snapshot_protocol_required<T>() -> ApiResult<T> {
    ApiResult::failure(
        ApiError {
            code: ErrorCode::ProtocolMismatch,
            message: "This snapshot operation requires a Protocol v1 compatible vv installation. Read-only legacy metadata browsing remains available.".to_owned(),
            retryable: false,
            details: None,
        },
        Uuid::new_v4().to_string(),
    )
}

#[tauri::command]
pub fn preview_snapshot_restore(project_id: String, snapshot_id: String) -> ApiResult<Value> {
    let _ = (project_id, snapshot_id);
    snapshot_protocol_required()
}

#[tauri::command]
pub fn restore_snapshot(input: Value) -> ApiResult<Value> {
    let _ = input;
    snapshot_protocol_required()
}

#[tauri::command]
pub fn cancel_snapshot_restore(task_id: String) -> ApiResult<Value> {
    let _ = task_id;
    snapshot_protocol_required()
}

#[tauri::command]
pub fn get_snapshot_hook_status(project_id: String) -> ApiResult<Value> {
    let _ = project_id;
    snapshot_protocol_required()
}

#[tauri::command]
pub fn preview_snapshot_hook_change(project_id: String, action: String) -> ApiResult<Value> {
    let _ = (project_id, action);
    snapshot_protocol_required()
}

#[tauri::command]
pub fn apply_snapshot_hook_change(project_id: String, plan_token: String) -> ApiResult<Value> {
    let _ = (project_id, plan_token);
    snapshot_protocol_required()
}

#[tauri::command]
pub fn get_bootstrap_info(state: State<'_, AppState>) -> ApiResult<BootstrapInfo> {
    state.app_info()
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> ApiResult<BootstrapInfo> {
    state.app_info()
}

#[tauri::command]
pub fn list_tools(state: State<'_, AppState>) -> ApiResult<Vec<ToolInfo>> {
    state.list_tools()
}

#[tauri::command]
pub async fn refresh_tools(
    state: State<'_, AppState>,
    tool_id: Option<String>,
) -> Result<ApiResult<Vec<ToolInfo>>, String> {
    Ok(state.refresh_tools(tool_id).await)
}

#[tauri::command]
pub fn get_tool_capabilities(
    state: State<'_, AppState>,
    tool_id: String,
) -> ApiResult<Vec<String>> {
    state.tool_capabilities(&tool_id)
}

#[tauri::command]
pub async fn read_workbench_operation(
    state: State<'_, AppState>,
    request: crate::services::workbench::ReadOperation,
) -> Result<ApiResult<crate::services::workbench::ReadResponse>, String> {
    Ok(state.read_workbench_operation(request).await)
}

#[tauri::command]
pub async fn diagnose_local_git_identity(
    state: State<'_, AppState>,
    pair_id: String,
) -> Result<ApiResult<crate::integration::LocalGitIdentity>, String> {
    Ok(state.diagnose_local_git_identity(&pair_id).await)
}

#[tauri::command]
pub async fn vc_analyze_command(
    state: State<'_, AppState>,
    command: String,
) -> Result<ApiResult<crate::integration::VcAssessment>, String> {
    Ok(state.analyze_vc_command(&command).await)
}

#[tauri::command]
pub async fn acf_project_status(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<ApiResult<crate::adapters::acf::ProjectStatus>, String> {
    Ok(state.acf_project_status(&project_id).await)
}

#[tauri::command]
pub async fn acf_context_explanation(
    state: State<'_, AppState>,
    project_id: String,
    goal: String,
) -> Result<ApiResult<crate::adapters::acf::Explanation>, String> {
    Ok(state.acf_context_explanation(&project_id, &goal).await)
}

#[tauri::command]
pub fn draft_workbench_proposal(
    state: State<'_, AppState>,
    request: crate::services::proposals::ProposalRequest,
) -> ApiResult<crate::services::proposals::Proposal> {
    state.draft_workbench_proposal(request)
}

#[tauri::command]
pub fn local_tool_inventory(
    state: State<'_, AppState>,
) -> ApiResult<crate::services::local_tools::Inventory> {
    state.local_tool_inventory()
}

#[tauri::command]
pub async fn enable_local_tool(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: crate::services::local_tools::EnableRequest,
) -> Result<ApiResult<crate::services::local_tools::Inventory>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
    let (label, binary) = match state.local_tool_review(&request).await {
        Ok(review) => review,
        Err(error) => return Ok(ApiResult::failure(error, Uuid::new_v4().to_string())),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(label)
        .title("VibeHub: enable local CLI")
        .buttons(MessageDialogButtons::OkCancel)
        .show(move |approved| {
            let _ = tx.send(approved);
        });
    if !rx
        .await
        .map_err(|_| "Approval dialog unavailable".to_owned())?
    {
        return Ok(state.local_tool_inventory());
    }
    Ok(state.enable_local_tool(request, binary).await)
}

#[tauri::command]
pub fn disable_local_tool(
    state: State<'_, AppState>,
    tool_id: String,
) -> ApiResult<crate::services::local_tools::Inventory> {
    state.disable_local_tool(&tool_id)
}

#[tauri::command]
pub async fn pick_and_run_local_tool(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    tool_id: String,
    operation_id: String,
    manifest_digest: String,
) -> Result<ApiResult<Option<crate::integration::LocalOutput>>, String> {
    use tauri_plugin_dialog::DialogExt;
    // The IPC does not accept a file path: native user selection is required.
    let title = match state.local_tool_operation_label(&tool_id, &operation_id, &manifest_digest) {
        Ok(title) => title,
        Err(error) => return Ok(ApiResult::failure(error, Uuid::new_v4().to_string())),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .add_filter("JSON", &["json"])
        .pick_file(move |file| {
            let _ = tx.send(file);
        });
    let selection = rx
        .await
        .map_err(|_| "File chooser unavailable".to_owned())?;
    let Some(selection) = selection else {
        return Ok(ApiResult::success(None, Uuid::new_v4().to_string()));
    };
    let input_path = selection
        .into_path()
        .map_err(|_| "Select a local JSON file".to_owned())?;
    Ok(state
        .run_local_tool(crate::services::local_tools::RunRequest {
            tool_id,
            operation_id,
            manifest_digest,
            input_path,
        })
        .await)
}

#[tauri::command]
pub async fn prepare_vr_exclude(
    state: State<'_, AppState>,
    request: crate::services::workbench::PrepareExclude,
) -> Result<ApiResult<crate::services::workbench::PreparedExclude>, String> {
    Ok(state.prepare_vr_exclude(request).await)
}

#[tauri::command]
pub async fn prepare_relay_exclude(
    state: State<'_, AppState>,
    request: crate::services::workbench::PrepareRelayExclude,
) -> Result<ApiResult<crate::services::workbench::PreparedExclude>, String> {
    Ok(state.prepare_relay_exclude(request).await)
}

#[tauri::command]
pub fn discard_vr_exclude(state: State<'_, AppState>, confirmation_id: Uuid) -> ApiResult<bool> {
    state.discard_vr_exclude(confirmation_id)
}

#[tauri::command]
pub async fn apply_vr_exclude(
    state: State<'_, AppState>,
    confirmation_id: Uuid,
) -> Result<ApiResult<crate::services::workbench::VrProfile>, String> {
    Ok(state.apply_vr_exclude(confirmation_id).await)
}

#[tauri::command]
pub async fn read_relay(
    state: State<'_, AppState>,
    request: crate::integration::RelayRead,
) -> Result<ApiResult<crate::integration::RelayReadout>, String> {
    Ok(state.read_relay(request).await)
}

#[tauri::command]
pub async fn relay_handoff(
    state: State<'_, AppState>,
    request: crate::integration::HandoffRequest,
) -> Result<ApiResult<crate::integration::HandoffReadout>, String> {
    Ok(state.relay_handoff(request).await)
}

#[tauri::command]
pub async fn relay_author(
    state: State<'_, AppState>,
    request: crate::integration::AuthorRequest,
) -> Result<ApiResult<crate::integration::AuthorReadout>, String> {
    Ok(state.relay_author(request).await)
}

#[tauri::command]
pub async fn relay_route(
    state: State<'_, AppState>,
    request: crate::integration::RouteRequest,
) -> Result<ApiResult<crate::integration::RouteReadout>, String> {
    Ok(state.relay_route(request).await)
}

#[tauri::command]
pub async fn relay_account_removal(
    state: State<'_, AppState>,
    request: crate::integration::AccountRemovalRequest,
) -> Result<ApiResult<crate::integration::AccountRemovalReadout>, String> {
    Ok(state.relay_account_removal(request).await)
}

#[tauri::command]
pub async fn relay_account_save(
    state: State<'_, AppState>,
    request: crate::integration::AccountSaveRequest,
) -> Result<ApiResult<crate::integration::AccountSaveReadout>, String> {
    Ok(state.relay_account_save(request).await)
}

/// VR Protocol 2 uses VR IDs and state; GUI SQLite IDs are deliberately not accepted.
#[tauri::command]
pub async fn vr_core(
    state: State<'_, AppState>,
    operation: String,
    id: Option<String>,
    direction: Option<String>,
    options: Option<Value>,
) -> Result<ApiResult<Value>, String> {
    Ok(state
        .vr_core(
            &operation,
            id.as_deref(),
            direction.as_deref(),
            options.as_ref(),
        )
        .await)
}

#[tauri::command]
pub async fn get_vr_overview(
    state: State<'_, AppState>,
    pair_id: String,
) -> Result<ApiResult<VrOverview>, String> {
    Ok(state.vr_overview(&pair_id).await)
}

#[tauri::command]
pub async fn preview_vr_sync(
    state: State<'_, AppState>,
    request: VrSyncPreviewRequest,
) -> Result<ApiResult<serde_json::Value>, String> {
    Ok(state.preview_vr_sync(request).await)
}

#[tauri::command]
pub fn list_tasks(state: State<'_, AppState>) -> ApiResult<Vec<TaskInfo>> {
    state.list_tasks()
}

#[tauri::command]
pub fn get_task(state: State<'_, AppState>, task_id: String) -> ApiResult<TaskInfo> {
    state.get_task(&task_id)
}

#[tauri::command]
pub fn list_audit_entries(state: State<'_, AppState>, query: AuditQuery) -> ApiResult<AuditPage> {
    state.list_audit_entries(query)
}

#[tauri::command]
pub fn cancel_task(state: State<'_, AppState>, task_id: String) -> ApiResult<TaskInfo> {
    state.cancel_task(&task_id)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> ApiResult<AppSettings> {
    state.get_settings()
}

#[tauri::command]
pub fn update_ui_settings(
    state: State<'_, AppState>,
    update: UiSettingsUpdate,
) -> ApiResult<UiSettings> {
    state.update_ui_settings(update)
}

#[tauri::command]
pub fn list_workspace_roots(state: State<'_, AppState>) -> ApiResult<Vec<WorkspaceRoot>> {
    state.list_workspace_roots()
}

#[tauri::command]
pub fn preview_workspace_root(
    state: State<'_, AppState>,
    input: WorkspaceRootInput,
    id: Option<String>,
) -> ApiResult<WorkspaceImpact> {
    state.preview_workspace_root(input, id.as_deref())
}

#[tauri::command]
pub fn create_workspace_root(
    state: State<'_, AppState>,
    input: WorkspaceRootInput,
) -> ApiResult<WorkspaceRoot> {
    state.create_workspace_root(input)
}

#[tauri::command]
pub fn update_workspace_root(
    state: State<'_, AppState>,
    id: String,
    input: WorkspaceRootInput,
) -> ApiResult<WorkspaceRoot> {
    state.update_workspace_root(&id, input)
}

#[tauri::command]
pub fn delete_workspace_root(state: State<'_, AppState>, id: String) -> ApiResult<WorkspaceImpact> {
    state.delete_workspace_root(&id)
}

#[tauri::command]
pub fn scan_workspace_root(state: State<'_, AppState>, id: String) -> ApiResult<WorkspaceScan> {
    state.scan_workspace_root(&id)
}

#[tauri::command]
pub fn cancel_workspace_scan(
    _state: State<'_, AppState>,
    _task_id: String,
) -> ApiResult<WorkspaceScan> {
    ApiResult::failure(
        crate::error::ApiError {
            code: crate::error::ErrorCode::Conflict,
            message: "The workspace scan is no longer running.".to_owned(),
            retryable: false,
            details: None,
        },
        uuid::Uuid::new_v4().to_string(),
    )
}

#[tauri::command]
pub fn list_projects(
    state: State<'_, AppState>,
    query: ProjectListQuery,
) -> ApiResult<IndexedProjectPage> {
    state.list_projects(query)
}

#[tauri::command]
pub fn get_project(state: State<'_, AppState>, id: String) -> ApiResult<IndexedProject> {
    state.get_project(&id)
}

#[tauri::command]
pub fn set_project_favorite(
    state: State<'_, AppState>,
    id: String,
    favorite: bool,
) -> ApiResult<IndexedProject> {
    state.set_project_favorite(&id, favorite)
}

#[tauri::command]
pub fn update_project(
    state: State<'_, AppState>,
    id: String,
    input: ProjectConfigurationInput,
) -> ApiResult<IndexedProject> {
    state.update_project(&id, input)
}

#[tauri::command]
pub fn add_project(
    state: State<'_, AppState>,
    input: ProjectConfigurationInput,
) -> ApiResult<IndexedProject> {
    state.add_project(input)
}

#[tauri::command]
pub async fn initialize_project(
    state: State<'_, AppState>,
    id: String,
    target: String,
) -> Result<ApiResult<IndexedProject>, ()> {
    Ok(state.initialize_project(&id, &target).await)
}

#[tauri::command]
pub fn hide_project(state: State<'_, AppState>, id: String) -> ApiResult<IndexedProject> {
    state.hide_project(&id)
}

#[tauri::command]
pub fn restore_hidden_project(state: State<'_, AppState>, id: String) -> ApiResult<IndexedProject> {
    state.restore_hidden_project(&id)
}

#[tauri::command]
pub fn relocate_project(
    state: State<'_, AppState>,
    id: String,
    workspace_root_id: String,
) -> ApiResult<IndexedProject> {
    state.relocate_project(&id, &workspace_root_id)
}

#[tauri::command]
pub fn scan_workspace_preview(
    state: State<'_, AppState>,
    root: WorkspaceRoot,
) -> ApiResult<WorkspaceScanResult> {
    state.scan_workspace_preview(root)
}

#[tauri::command]
pub fn list_git_identities(state: State<'_, AppState>) -> ApiResult<Vec<GitIdentity>> {
    state.list_git_identities()
}

#[tauri::command]
pub fn create_git_identity(
    state: State<'_, AppState>,
    input: GitIdentityInput,
) -> ApiResult<GitIdentity> {
    state.create_git_identity(input)
}

#[tauri::command]
pub fn update_git_identity(
    state: State<'_, AppState>,
    id: String,
    input: GitIdentityInput,
) -> ApiResult<GitIdentity> {
    state.update_git_identity(&id, input)
}

#[tauri::command]
pub fn remove_git_identity(state: State<'_, AppState>, id: String) -> ApiResult<bool> {
    state.remove_git_identity(&id)
}

#[tauri::command]
pub async fn authorize_github_account(
    window: Window,
    state: State<'_, AppState>,
) -> Result<ApiResult<GitHubAuthorizationResult>, String> {
    let notify = Arc::new(move |code: String| {
        let _ = window.emit("github-auth-device-code", code);
    });
    Ok(state.authorize_github_account(Some(notify)).await)
}

#[tauri::command]
pub async fn review_sync_recovery(
    state: State<'_, AppState>,
    pair_id: String,
    project_id: String,
    record_id: String,
    request_id: String,
) -> Result<ApiResult<crate::integration::RecoveryReviewResult>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.review_sync_recovery(&pair_id, &project_id, &record_id, &request_id)
    })
    .await
    .map_err(|_| "Recovery review worker failed".to_owned())
}

#[tauri::command]
pub fn cancel_sync_recovery_review(
    state: State<'_, AppState>,
    request_id: String,
) -> ApiResult<bool> {
    state.cancel_sync_recovery_review(&request_id)
}

#[tauri::command]
pub fn list_sync_recovery(
    state: State<'_, AppState>,
) -> ApiResult<Vec<crate::integration::SyncRecoveryNotice>> {
    state.list_sync_recovery()
}

#[tauri::command]
pub fn list_project_pairs(state: State<'_, AppState>) -> ApiResult<Vec<ProjectPair>> {
    state.list_project_pairs()
}

#[tauri::command]
pub fn create_project_pair(
    state: State<'_, AppState>,
    input: ProjectPairInput,
) -> ApiResult<ProjectPair> {
    state.create_project_pair(input)
}

#[tauri::command]
pub fn update_project_pair(
    state: State<'_, AppState>,
    id: String,
    input: ProjectPairInput,
) -> ApiResult<ProjectPair> {
    state.update_project_pair(&id, input)
}

#[tauri::command]
pub fn preview_remove_project_pair(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<RemoveProjectPairPreview> {
    state.preview_remove_project_pair(&id)
}

#[tauri::command]
pub fn remove_project_pair(state: State<'_, AppState>, id: String) -> ApiResult<bool> {
    state.remove_project_pair(&id)
}

#[tauri::command]
pub fn list_sync_profiles(state: State<'_, AppState>) -> ApiResult<Vec<SyncProfile>> {
    state.list_sync_profiles()
}

#[tauri::command]
pub fn create_sync_profile(
    state: State<'_, AppState>,
    input: SyncProfileInput,
) -> ApiResult<SyncProfile> {
    state.create_sync_profile(input)
}

#[tauri::command]
pub fn update_sync_profile(
    state: State<'_, AppState>,
    id: String,
    input: SyncProfileInput,
) -> ApiResult<SyncProfile> {
    state.update_sync_profile(&id, input)
}

#[tauri::command]
pub fn remove_sync_profile(state: State<'_, AppState>, id: String) -> ApiResult<bool> {
    state.remove_sync_profile(&id)
}

#[tauri::command]
pub async fn create_pair_diff_plan(
    state: State<'_, AppState>,
    pair_id: String,
) -> Result<ApiResult<SyncPlan>, String> {
    // Directory traversal, hashing, and sensitive-content scanning are all
    // blocking filesystem work. Running them on Tauri's command thread makes
    // the webview appear frozen and prevents navigation while a large plan is
    // being built.
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.create_pair_diff_plan(&pair_id))
        .await
        .map_err(|error| format!("Pair diff plan worker failed: {error}"))
}

#[tauri::command]
pub fn list_workflow_commands(state: State<'_, AppState>) -> ApiResult<Vec<WorkflowCommandSpec>> {
    state.list_workflow_commands()
}

#[tauri::command]
pub fn create_pair_workflow_plan(
    state: State<'_, AppState>,
    pair_id: String,
) -> ApiResult<TransformWorkflowPlan> {
    state.create_pair_workflow_plan(&pair_id)
}

#[tauri::command]
pub fn issue_workflow_confirmation(
    state: State<'_, AppState>,
    plan: TransformWorkflowPlan,
) -> ApiResult<ConfirmationChallenge> {
    state.issue_workflow_confirmation(plan)
}

#[tauri::command]
pub fn execute_pair_workflow(
    state: State<'_, AppState>,
    request: WorkflowExecutionRequest,
) -> ApiResult<TransformWorkflowExecution> {
    state.execute_pair_workflow(request)
}

#[tauri::command]
pub async fn create_bidirectional_plan(
    state: State<'_, AppState>,
    pair_id: String,
    settings: AdvancedSyncSettings,
) -> Result<ApiResult<BidirectionalPlan>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.create_bidirectional_plan(&pair_id, settings)
    })
    .await
    .map_err(|error| format!("Bidirectional plan worker failed: {error}"))
}

#[tauri::command]
pub fn resolve_bidirectional_plan(
    state: State<'_, AppState>,
    plan_token: String,
    decisions: Vec<ConflictDecision>,
) -> ApiResult<ResolutionSet> {
    state.resolve_bidirectional_plan(&plan_token, decisions)
}

#[tauri::command]
pub fn issue_advanced_confirmation(
    state: State<'_, AppState>,
    plan_token: String,
    resolution_token: String,
    settings: AdvancedSyncSettings,
) -> ApiResult<ConfirmationChallenge> {
    state.issue_advanced_confirmation(&plan_token, &resolution_token, settings)
}

#[tauri::command]
pub async fn apply_bidirectional_plan(
    state: State<'_, AppState>,
    request: AdvancedApplyRequest,
) -> Result<ApiResult<AdvancedApplyResult>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.apply_bidirectional_plan(request))
        .await
        .map_err(|error| format!("Bidirectional apply worker failed: {error}"))
}

#[tauri::command]
pub fn list_git_repository_names(
    state: State<'_, AppState>,
    pair_id: String,
) -> ApiResult<Vec<String>> {
    state.list_git_repository_names(&pair_id)
}

#[tauri::command]
pub async fn add_git_remote(
    state: State<'_, AppState>,
    pair_id: String,
    repository_name: String,
    remote_name: String,
    url: String,
) -> Result<ApiResult<GitRemote>, String> {
    Ok(state
        .add_git_remote(&pair_id, &repository_name, &remote_name, &url)
        .await)
}

#[tauri::command]
pub async fn list_git_remotes(
    state: State<'_, AppState>,
    pair_id: String,
) -> Result<ApiResult<Vec<GitRemote>>, String> {
    Ok(state.list_git_remotes(&pair_id).await)
}

#[tauri::command]
pub async fn preview_git_network(
    state: State<'_, AppState>,
    pair_id: String,
    remote_name: String,
    operation: GitNetworkOperation,
    branch: Option<String>,
) -> Result<ApiResult<GitNetworkPreview>, String> {
    Ok(state
        .preview_git_network(&pair_id, &remote_name, operation, branch.as_deref())
        .await)
}

#[tauri::command]
pub fn issue_git_network_confirmation(
    state: State<'_, AppState>,
    pair_id: String,
    preview: GitNetworkPreview,
) -> ApiResult<ConfirmationChallenge> {
    state.issue_git_network_confirmation(&pair_id, &preview)
}

#[tauri::command]
pub async fn apply_git_network(
    state: State<'_, AppState>,
    pair_id: String,
    preview: GitNetworkPreview,
    confirmation_token: Option<String>,
) -> Result<ApiResult<GitNetworkResult>, String> {
    Ok(state
        .apply_git_network(&pair_id, preview, confirmation_token.as_deref())
        .await)
}

#[tauri::command]
pub async fn git_working_tree_status(
    state: State<'_, AppState>,
    pair_id: String,
    remote_selection: String,
) -> Result<ApiResult<GitWorkingTreeStatus>, String> {
    Ok(state
        .git_working_tree_status(&pair_id, &remote_selection)
        .await)
}

#[tauri::command]
pub async fn preview_git_commit(
    state: State<'_, AppState>,
    pair_id: String,
    remote_selection: String,
    stage_paths: Vec<String>,
    unstage_paths: Vec<String>,
    message: String,
) -> Result<ApiResult<CommitPlan>, String> {
    Ok(state
        .preview_git_commit(
            &pair_id,
            &remote_selection,
            stage_paths,
            unstage_paths,
            &message,
        )
        .await)
}

#[tauri::command]
pub fn issue_git_commit_confirmation(
    state: State<'_, AppState>,
    pair_id: String,
    plan_hash: String,
) -> ApiResult<ConfirmationChallenge> {
    state.issue_git_commit_confirmation(&pair_id, &plan_hash)
}

#[tauri::command]
pub async fn apply_git_commit(
    state: State<'_, AppState>,
    pair_id: String,
    plan: CommitPlan,
    confirmation_token: String,
) -> Result<ApiResult<CommitResult>, String> {
    Ok(state
        .apply_git_commit(&pair_id, plan, &confirmation_token)
        .await)
}

#[tauri::command]
pub async fn preview_git_publish(
    state: State<'_, AppState>,
    pair_id: String,
    remote_names: Vec<String>,
    mode: RemotePublishMode,
) -> Result<ApiResult<MultiRemotePublishPlan>, String> {
    Ok(state
        .preview_git_publish(&pair_id, remote_names, mode)
        .await)
}

#[tauri::command]
pub fn issue_git_publish_confirmation(
    state: State<'_, AppState>,
    pair_id: String,
    plan_hash: String,
) -> ApiResult<ConfirmationChallenge> {
    state.issue_git_publish_confirmation(&pair_id, &plan_hash)
}

#[tauri::command]
pub async fn apply_git_publish(
    state: State<'_, AppState>,
    pair_id: String,
    plan: MultiRemotePublishPlan,
    confirmation_token: String,
) -> Result<ApiResult<MultiRemotePublishResult>, String> {
    Ok(state
        .apply_git_publish(&pair_id, plan, &confirmation_token)
        .await)
}

#[tauri::command]
pub fn list_automation_definitions(
    state: State<'_, AppState>,
) -> ApiResult<Vec<AutomationDefinition>> {
    state.list_automation_definitions()
}

#[tauri::command]
pub fn save_automation_definition(
    state: State<'_, AppState>,
    definition: AutomationDefinition,
) -> ApiResult<AutomationDefinition> {
    state.save_automation_definition(definition)
}

#[tauri::command]
pub fn list_automation_runs(
    state: State<'_, AppState>,
    definition_id: Option<String>,
) -> ApiResult<Vec<AutomationRun>> {
    state.list_automation_runs(definition_id.as_deref())
}

#[tauri::command]
pub fn set_automation_enabled(
    state: State<'_, AppState>,
    definition_id: String,
    enabled: bool,
) -> ApiResult<AutomationDefinition> {
    state.set_automation_enabled(&definition_id, enabled)
}

#[tauri::command]
pub fn run_automation_now(
    state: State<'_, AppState>,
    definition_id: String,
) -> ApiResult<AutomationRun> {
    state.run_automation_now(&definition_id)
}

#[tauri::command]
pub async fn create_private_project_diff_plans(
    state: State<'_, AppState>,
    private_project_id: String,
) -> Result<ApiResult<OneToManyPlan>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.create_private_project_diff_plans(&private_project_id)
    })
    .await
    .map_err(|error| format!("Private project diff plan worker failed: {error}"))
}

#[tauri::command]
pub fn create_diff_plan(
    state: State<'_, AppState>,
    source_root: PathBuf,
    target_root: PathBuf,
    options: Option<DiffOptions>,
) -> ApiResult<SyncPlan> {
    state.create_diff_plan(&source_root, &target_root, options.unwrap_or_default())
}
