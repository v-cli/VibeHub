import { invoke } from "@tauri-apps/api/core";
import type { ApiResult } from "../../types/contracts";
import type {
  AppSettings,
  AuditPage,
  ConfirmationDecision,
  ConfirmationRequest,
  IpcApi,
  ProjectPage,
  TaskInfo,
  ToolExecution,
  ToolInfo,
  WorkspaceImpact,
  WorkspaceScan,
} from "./types";
import type {
  AdvancedApplyResult,
  AutomationDefinition,
  AutomationRun,
  BidirectionalPlan,
  ConfirmationChallenge,
  GitIdentity,
  GitWorkingTreeStatus,
  CommitPlan,
  CommitResult,
  MultiRemotePublishPlan,
  MultiRemotePublishResult,
  OneToManyPlan,
  ResolutionSet,
  ProjectPair,
  RemoveProjectPairPreview,
  SyncPlan,
  SyncProfile,
  TransformWorkflowExecution,
  TransformWorkflowPlan,
  VrOverview,
  VrSyncPreview,
  VrSyncPreviewRequest,
  WorkflowCommandSpec,
  WorkspaceRoot,
} from "../../types/contracts";
import type {
  PluginInfo,
  UnifiedSearchPage,
  VcAssessment,
} from "../../features/extensions/types";
import type {
  HookPlan,
  HookStatus,
  RestoreExecution,
  RestorePlan,
  SnapshotDetail,
  SnapshotRecord,
} from "../../features/snapshots/types";

/** Controlled Tauri channel to be wired to TaskApi cache updates in Wave 2. */
export const TASK_EVENT_CHANNEL = "task-event";

/** Thin adapter reserved for Wave 2 command registration. */
export const tauriIpc: IpcApi = {
  relay: {
    read: (request) => invoke("read_relay", { request }),
    handoff: (request) => invoke("relay_handoff", { request }),
    author: (request) => invoke("relay_author", { request }),
    route: (request) => invoke("relay_route", { request }),
    accountRemoval: (request) => invoke("relay_account_removal", { request }),
    accountSave: (request) => invoke("relay_account_save", { request }),
  },
  acf: {
    status: (projectId) => invoke("acf_project_status", { projectId }),
    explain: (projectId, goal) =>
      invoke("acf_context_explanation", { projectId, goal }),
  },
  proposals: {
    draft: (context, message) =>
      invoke("draft_workbench_proposal", { request: { context, message } }),
  },
  localTools: {
    list: () => invoke("local_tool_inventory"),
    enable: (toolId, manifestDigest) =>
      invoke("enable_local_tool", { request: { toolId, manifestDigest } }),
    disable: (toolId) => invoke("disable_local_tool", { toolId }),
    pickAndRun: (toolId, operationId, manifestDigest) =>
      invoke("pick_and_run_local_tool", {
        toolId,
        operationId,
        manifestDigest,
      }),
  },
  workbench: {
    prepareRelayExclude: (request) =>
      invoke("prepare_relay_exclude", { request }),
    prepareVrExclude: (request) => invoke("prepare_vr_exclude", { request }),
    discardVrExclude: (confirmationId) =>
      invoke("discard_vr_exclude", { confirmationId }),
    applyVrExclude: (confirmationId) =>
      invoke("apply_vr_exclude", { confirmationId }),
    listVrProfiles: () =>
      invoke("read_workbench_operation", {
        request: { operationId: "vr.profile.list" },
      }),
    previewVrExclude: (pairId, exclude) =>
      invoke("read_workbench_operation", {
        request: { operationId: "vr.profile.preview-exclude", pairId, exclude },
      }),
    read: (operationId) =>
      invoke("read_workbench_operation", { request: { operationId } }),
  },
  safetySnapshots: {
    verify: (projectId, recordId, requestId) =>
      invoke("verify_safety_snapshot", { projectId, recordId, requestId }),
    create: (projectId, requestId) =>
      invoke("create_safety_snapshot", { projectId, requestId }),
    list: (projectId) => invoke("list_safety_snapshots", { projectId }),
    cancel: (requestId) => invoke("cancel_sync_recovery_review", { requestId }),
  },
  syncRecovery: {
    list: () => invoke("list_sync_recovery"),
    review: (input) => invoke("review_sync_recovery", input),
    cancel: (requestId) => invoke("cancel_sync_recovery_review", { requestId }),
  },
  tools: {
    list: () => invoke<ApiResult<ToolInfo[]>>("list_tools"),
    async refresh(toolId) {
      const result = await invoke<ApiResult<ToolInfo[]>>("refresh_tools", {
        toolId,
      });
      if (!result.ok) return result;
      const tool = result.data.find((item) => item.id === toolId);
      if (tool) return { ...result, data: tool };
      return {
        ok: false,
        error: {
          code: "NOT_FOUND",
          message: "Refreshed tool was not returned",
          retryable: false,
        },
        warnings: result.warnings,
        requestId: result.requestId,
      };
    },
    execute: (request) =>
      invoke<ApiResult<ToolExecution>>("execute_tool_command", { request }),
    history: (toolId) =>
      invoke<ApiResult<ToolExecution[]>>("list_tool_execution_history", {
        toolId,
      }),
    retry: (executionId) =>
      invoke<ApiResult<ToolExecution>>("retry_tool_command", { executionId }),
  },
  tasks: {
    list: () => invoke<ApiResult<TaskInfo[]>>("list_tasks"),
    listAudit: (query = {}) =>
      invoke<ApiResult<AuditPage>>("list_audit_entries", {
        query: { taskId: query.taskId ?? null, limit: query.limit ?? 200 },
      }),
    cancel: (taskId) => invoke<ApiResult<TaskInfo>>("cancel_task", { taskId }),
    retry: (taskId) => invoke<ApiResult<TaskInfo>>("retry_task", { taskId }),
  },
  confirmations: {
    get: (id) =>
      invoke<ApiResult<ConfirmationRequest>>("get_confirmation", { id }),
    confirm: (input) =>
      invoke<ApiResult<ConfirmationDecision>>("confirm_operation", { input }),
  },
  settings: {
    get: () => invoke<ApiResult<AppSettings>>("get_settings"),
  },
  workspaces: {
    list: () => invoke<ApiResult<WorkspaceRoot[]>>("list_workspace_roots"),
    preview: (input, id) =>
      invoke<ApiResult<WorkspaceImpact>>("preview_workspace_root", {
        input,
        id,
      }),
    create: (input) =>
      invoke<ApiResult<WorkspaceRoot>>("create_workspace_root", { input }),
    update: (id, input) =>
      invoke<ApiResult<WorkspaceRoot>>("update_workspace_root", { id, input }),
    remove: (id) =>
      invoke<ApiResult<WorkspaceImpact>>("delete_workspace_root", { id }),
    scan: (id) =>
      invoke<ApiResult<WorkspaceScan>>("scan_workspace_root", { id }),
    cancelScan: (taskId) =>
      invoke<ApiResult<WorkspaceScan>>("cancel_workspace_scan", { taskId }),
  },
  projects: {
    list: (query) => invoke<ApiResult<ProjectPage>>("list_projects", { query }),
    get: (id) =>
      invoke<ApiResult<import("./types").IndexedProject>>("get_project", {
        id,
      }),
    setFavorite: (id, favorite) =>
      invoke<ApiResult<import("./types").IndexedProject>>(
        "set_project_favorite",
        { id, favorite },
      ),
    update: (id, input) =>
      invoke<ApiResult<import("./types").IndexedProject>>("update_project", {
        id,
        input,
      }),
    add: (input) =>
      invoke<ApiResult<import("./types").IndexedProject>>("add_project", {
        input,
      }),
    hide: (id) =>
      invoke<ApiResult<import("./types").IndexedProject>>("hide_project", {
        id,
      }),
    restore: (id) =>
      invoke<ApiResult<import("./types").IndexedProject>>(
        "restore_hidden_project",
        { id },
      ),
    relocate: (id, workspaceRootId) =>
      invoke<ApiResult<import("./types").IndexedProject>>("relocate_project", {
        id,
        workspaceRootId,
      }),
    initialize: (id, target) =>
      invoke<ApiResult<import("./types").IndexedProject>>(
        "initialize_project",
        { id, target },
      ),
  },
  pairs: {
    listIdentities: () =>
      invoke<ApiResult<GitIdentity[]>>("list_git_identities"),
    createIdentity: (input) =>
      invoke<ApiResult<GitIdentity>>("create_git_identity", { input }),
    updateIdentity: (id, input) =>
      invoke<ApiResult<GitIdentity>>("update_git_identity", { id, input }),
    removeIdentity: (id) =>
      invoke<ApiResult<boolean>>("remove_git_identity", { id }),
    authorizeGitHub: () =>
      invoke<
        ApiResult<import("../../types/contracts").GitHubAuthorizationResult>
      >("authorize_github_account"),
    list: () => invoke<ApiResult<ProjectPair[]>>("list_project_pairs"),
    create: (input) =>
      invoke<ApiResult<ProjectPair>>("create_project_pair", { input }),
    update: (id, input) =>
      invoke<ApiResult<ProjectPair>>("update_project_pair", { id, input }),
    previewRemove: (id) =>
      invoke<ApiResult<RemoveProjectPairPreview>>(
        "preview_remove_project_pair",
        { id },
      ),
    remove: (id) => invoke<ApiResult<boolean>>("remove_project_pair", { id }),
    createPlan: (pairId) =>
      invoke<ApiResult<SyncPlan>>("create_pair_diff_plan", { pairId }),
    createProjectPlans: (privateProjectId) =>
      invoke<ApiResult<OneToManyPlan>>("create_private_project_diff_plans", {
        privateProjectId,
      }),
    listWorkflowCommands: () =>
      invoke<ApiResult<WorkflowCommandSpec[]>>("list_workflow_commands"),
    createWorkflowPlan: (pairId) =>
      invoke<ApiResult<TransformWorkflowPlan>>("create_pair_workflow_plan", {
        pairId,
      }),
    issueWorkflowConfirmation: (plan) =>
      invoke<ApiResult<ConfirmationChallenge>>("issue_workflow_confirmation", {
        plan,
      }),
    executeWorkflow: (request) =>
      invoke<ApiResult<TransformWorkflowExecution>>("execute_pair_workflow", {
        request,
      }),
    createBidirectionalPlan: (pairId, settings) =>
      invoke<ApiResult<BidirectionalPlan>>("create_bidirectional_plan", {
        pairId,
        settings,
      }),
    resolveBidirectionalPlan: (planToken, decisions) =>
      invoke<ApiResult<ResolutionSet>>("resolve_bidirectional_plan", {
        planToken,
        decisions,
      }),
    issueAdvancedConfirmation: (planToken, resolutionToken, settings) =>
      invoke<ApiResult<ConfirmationChallenge>>("issue_advanced_confirmation", {
        planToken,
        resolutionToken,
        settings,
      }),
    applyBidirectional: (request) =>
      invoke<ApiResult<AdvancedApplyResult>>("apply_bidirectional_plan", {
        request,
      }),
  },
  syncProfiles: {
    list: () => invoke<ApiResult<SyncProfile[]>>("list_sync_profiles"),
    create: (input) =>
      invoke<ApiResult<SyncProfile>>("create_sync_profile", { input }),
    update: (id, input) =>
      invoke<ApiResult<SyncProfile>>("update_sync_profile", { id, input }),
    remove: (id) => invoke<ApiResult<boolean>>("remove_sync_profile", { id }),
  },
  extensions: {
    listPlugins: () => invoke<ApiResult<PluginInfo[]>>("list_tool_plugins"),
    analyzeCommand: (command) =>
      invoke<ApiResult<VcAssessment>>("vc_analyze_command", { command }),
    search: (input) =>
      invoke<ApiResult<UnifiedSearchPage>>("vs_unified_search", { input }),
    cancelSearch: (taskId) =>
      invoke<ApiResult<UnifiedSearchPage>>("cancel_vs_search", { taskId }),
  },
  automation: {
    list: () =>
      invoke<ApiResult<AutomationDefinition[]>>("list_automation_definitions"),
    save: (definition) =>
      invoke<ApiResult<AutomationDefinition>>("save_automation_definition", {
        definition,
      }),
    listRuns: (definitionId) =>
      invoke<ApiResult<AutomationRun[]>>("list_automation_runs", {
        definitionId,
      }),
    setEnabled: (definitionId, enabled) =>
      invoke<ApiResult<AutomationDefinition>>("set_automation_enabled", {
        definitionId,
        enabled,
      }),
    runNow: (definitionId) =>
      invoke<ApiResult<AutomationRun>>("run_automation_now", { definitionId }),
  },
  vibeRemote: {
    diagnoseLocalIdentity: (pairId) =>
      invoke("diagnose_local_git_identity", { pairId }),
    core: (
      operation: string,
      id?: string,
      direction?: string,
      options?: Record<string, string | string[] | boolean>,
    ) =>
      invoke<ApiResult<unknown>>("vr_core", {
        operation,
        id,
        direction,
        options,
      }),
    overview: (pairId) =>
      invoke<ApiResult<VrOverview>>("get_vr_overview", { pairId }),
    previewSync: (request: VrSyncPreviewRequest) =>
      invoke<ApiResult<VrSyncPreview>>("preview_vr_sync", { request }),
  },
  gitAdvanced: {
    status: (pairId, remoteSelection) =>
      invoke<ApiResult<GitWorkingTreeStatus>>("git_working_tree_status", {
        pairId,
        remoteSelection,
      }),
    listRepositories: (pairId) =>
      invoke<ApiResult<string[]>>("list_git_repository_names", { pairId }),
    addRemote: (pairId, repositoryName, remoteName, url) =>
      invoke<ApiResult<import("../../types/contracts").GitRemoteView>>(
        "add_git_remote",
        { pairId, repositoryName, remoteName, url },
      ),
    listRemotes: (pairId) =>
      invoke<ApiResult<import("../../types/contracts").GitRemoteView[]>>(
        "list_git_remotes",
        { pairId },
      ),
    previewNetwork: (pairId, remoteName, operation, branch) =>
      invoke<ApiResult<import("../../types/contracts").GitNetworkPreview>>(
        "preview_git_network",
        { pairId, remoteName, operation, branch },
      ),
    issueNetworkConfirmation: (pairId, preview) =>
      invoke<ApiResult<ConfirmationChallenge>>(
        "issue_git_network_confirmation",
        { pairId, preview },
      ),
    applyNetwork: (pairId, preview, confirmationToken) =>
      invoke<ApiResult<import("../../types/contracts").GitNetworkResult>>(
        "apply_git_network",
        { pairId, preview, confirmationToken },
      ),
    previewCommit: (
      pairId,
      remoteSelection,
      stagePaths,
      unstagePaths,
      message,
    ) =>
      invoke<ApiResult<CommitPlan>>("preview_git_commit", {
        pairId,
        remoteSelection,
        stagePaths,
        unstagePaths,
        message,
      }),
    issueCommitConfirmation: (pairId, planHash) =>
      invoke<ApiResult<ConfirmationChallenge>>(
        "issue_git_commit_confirmation",
        { pairId, planHash },
      ),
    applyCommit: (pairId, plan, confirmationToken) =>
      invoke<ApiResult<CommitResult>>("apply_git_commit", {
        pairId,
        plan,
        confirmationToken,
      }),
    previewPublish: (pairId, remoteNames, mode) =>
      invoke<ApiResult<MultiRemotePublishPlan>>("preview_git_publish", {
        pairId,
        remoteNames,
        mode,
      }),
    issuePublishConfirmation: (pairId, planHash) =>
      invoke<ApiResult<ConfirmationChallenge>>(
        "issue_git_publish_confirmation",
        { pairId, planHash },
      ),
    applyPublish: (pairId, plan, confirmationToken) =>
      invoke<ApiResult<MultiRemotePublishResult>>("apply_git_publish", {
        pairId,
        plan,
        confirmationToken,
      }),
  },
  snapshots: {
    diagnose: (projectId) => invoke("diagnose_vv_catalog", { projectId }),
    reviewSave: (projectId, tag, message) =>
      invoke("review_vv_save", { projectId, tag, message }),
    applySave: (confirmationId) => invoke("apply_vv_save", { confirmationId }),
    discardSave: (confirmationId) =>
      invoke("discard_vv_save", { confirmationId }),
    previewSave: (projectId, tag) =>
      invoke("preview_vv_save", { projectId, tag }),
    list: (query) =>
      invoke<ApiResult<SnapshotRecord[]>>("list_snapshots", { query }),
    get: (projectId, snapshotId) =>
      invoke<ApiResult<SnapshotDetail>>("get_snapshot", {
        projectId,
        snapshotId,
      }),
    previewRestore: (projectId, snapshotId) =>
      invoke<ApiResult<RestorePlan>>("preview_snapshot_restore", {
        projectId,
        snapshotId,
      }),
    restore: (input) =>
      invoke<ApiResult<RestoreExecution>>("restore_snapshot", { input }),
    cancelRestore: (taskId) =>
      invoke<ApiResult<RestoreExecution>>("cancel_snapshot_restore", {
        taskId,
      }),
    hookStatus: (projectId) =>
      invoke<ApiResult<HookStatus>>("get_snapshot_hook_status", { projectId }),
    previewHook: (projectId, action) =>
      invoke<ApiResult<HookPlan>>("preview_snapshot_hook_change", {
        projectId,
        action,
      }),
    applyHook: (projectId, planToken) =>
      invoke<ApiResult<HookStatus>>("apply_snapshot_hook_change", {
        projectId,
        planToken,
      }),
  },
};
