import type {
  AccountRemovalReadout,
  AccountRemovalRequest,
  AccountSaveReadout,
  AccountSaveRequest,
  RelayReadout,
  RelayRequest,
} from "./relay";
import type { HandoffReadout, HandoffRequest } from "./handoff";
import type { AuthorReadout, AuthorRequest } from "./author";
import type { RouteReadout, RouteRequest } from "./route";
import type {
  ApiResult,
  AdvancedApplyResult,
  AdvancedSyncSettings,
  ApiWarning,
  AutomationDefinition,
  AutomationRun,
  BidirectionalPlan,
  ConfirmationChallenge,
  ConflictDecision,
  ErrorCode,
  GitHubAuthorizationResult,
  GitIdentity,
  GitIdentityInput,
  GitNetworkOperation,
  GitNetworkPreview,
  GitNetworkResult,
  GitWorkingTreeStatus,
  CommitPlan,
  CommitResult,
  MultiRemotePublishPlan,
  MultiRemotePublishResult,
  OneToManyPlan,
  Project,
  ProjectPair,
  RemoveProjectPairPreview,
  SyncPlan,
  SyncProfile,
  TransformWorkflowExecution,
  TransformWorkflowPlan,
  WorkflowCommandSpec,
  ResolutionSet,
  VrOverview,
  VrSyncPreview,
  VrSyncPreviewRequest,
  WorkspaceRoot,
} from "../../types/contracts";
import type {
  HookAction,
  HookPlan,
  HookStatus,
  RestoreExecution,
  RestorePlan,
  SnapshotDetail,
  SnapshotQuery,
  SnapshotRecord,
  VvCatalogDiagnosis,
  VvSavePreview,
  ReviewedVvSave,
  VvSaveOutcome,
} from "../../features/snapshots/types";
import type {
  PluginInfo,
  UnifiedSearchPage,
  UnifiedSearchRequest,
  VcAssessment,
} from "../../features/extensions/types";

/** Discovery and compatibility state for an approved CLI executable. */
export type ToolHealth =
  "healthy" | "missing" | "untrusted" | "incompatible" | "error";

export type ToolId = "git" | "gh" | "vv" | "vr" | "vc" | "vs" | "acf";
export type ToolArgumentType =
  "string" | "number" | "boolean" | "enum" | "path" | "project" | "identity";
export type ToolArgumentValue = string | number | boolean | null;

export interface ToolArgumentField {
  id: string;
  label: string;
  description?: string;
  type: ToolArgumentType;
  required?: boolean;
  sensitive?: boolean;
  placeholder?: string;
  defaultValue?: ToolArgumentValue;
  minimum?: number;
  maximum?: number;
  pattern?: string;
  options?: Array<{ value: string; label: string }>;
}

export interface ToolCommandSpec {
  name: string;
  title: string;
  description: string;
  readOnly: boolean;
  dangerous: boolean;
  supportsDryRun: boolean;
  supportsStream: boolean;
  supportsCancel: boolean;
  arguments: ToolArgumentField[];
}

export interface ToolInfo {
  id: ToolId;
  name: string;
  path: string | null;
  installCandidates?: string[];
  trustedPath?: boolean;
  version: string | null;
  recommendedVersion?: string | null;
  upgradeAdvice?: string | null;
  protocolVersion: string | null;
  health: ToolHealth;
  capabilities: string[];
  commands?: ToolCommandSpec[];
  dependencies?: string[];
  minimumGuiVersion?: string | null;
  error?: { code: ErrorCode | (string & {}); message: string };
  checkedAt: string;
}

export interface ToolExecutionRequest {
  toolId: ToolId;
  command: string;
  arguments: Record<string, ToolArgumentValue>;
  dryRun: boolean;
  riskConfirmed: boolean;
  timeoutMs: number;
}

export interface ToolExecutionEvent {
  timestamp: string;
  type:
    | "started"
    | "progress"
    | "warning"
    | "log"
    | "completed"
    | "failed"
    | "cancelled";
  level: "info" | "warning" | "error";
  message: string;
  progress?: number;
}

export interface ToolExecution {
  id: string;
  taskId: string;
  requestId: string;
  toolId: ToolId;
  command: string;
  arguments: Record<string, ToolArgumentValue | "[REDACTED]">;
  dryRun: boolean;
  status: "running" | "succeeded" | "failed" | "cancelled";
  progress: number;
  events: ToolExecutionEvent[];
  error?: { code: ErrorCode | (string & {}); message: string };
  startedAt: string;
  finishedAt: string | null;
}

export type TaskStatus =
  | "queued"
  | "running"
  | "waiting_confirmation"
  | "succeeded"
  | "failed"
  | "cancelled";

export interface TaskLogEntry {
  id: string;
  timestamp: string;
  level: "info" | "warning" | "error";
  message: string;
  redacted: boolean;
}

export type OperationRisk =
  "read_only" | "reversible_write" | "remote_change" | "destructive";

export interface TaskAuditEntry {
  id: string;
  timestamp: string;
  action: string;
  actor: "user" | "system";
  outcome: "accepted" | "rejected" | "completed";
}

export interface AuditEntry {
  id: string;
  taskId: string | null;
  eventType: string;
  summary: string;
  details: unknown;
  createdAt: string;
}

export interface AuditPage {
  entries: AuditEntry[];
  total: number;
}

export interface AuditQuery {
  taskId?: string | null;
  limit?: number;
}

export interface TaskInfo {
  id: string;
  title: string;
  toolId: ToolInfo["id"];
  type?: "scan" | "sync" | "snapshot" | "git" | "tool";
  projectId?: string | null;
  projectName?: string | null;
  affectedObjectUrl?: string | null;
  risk?: OperationRisk;
  status: TaskStatus;
  progress: number;
  startedAt: string | null;
  finishedAt: string | null;
  error?: { code: ErrorCode | (string & {}); message: string };
  logs: TaskLogEntry[];
  logsTruncated?: boolean;
  audit?: TaskAuditEntry[];
  retrySuggestion?: string | null;
  confirmationId?: string | null;
}

export interface ConfirmationRequest {
  id: string;
  taskId: string;
  operation: string;
  risk: OperationRisk;
  planHash: string;
  confirmationToken: string;
  expiresAt: string;
  affectedObjects: string[];
  fileCount: number;
  backup: string | null;
  remote: string | null;
  identity: string | null;
  reversible: boolean;
}

export interface ConfirmationDecision {
  task: TaskInfo;
  auditId: string;
}

export interface AppSettings {
  vibeHome: string;
  allowedToolPaths: string[];
}

export interface ToolApi {
  list(): Promise<ApiResult<ToolInfo[]>>;
  refresh(toolId: ToolInfo["id"]): Promise<ApiResult<ToolInfo>>;
  execute(request: ToolExecutionRequest): Promise<ApiResult<ToolExecution>>;
  history(toolId?: ToolId): Promise<ApiResult<ToolExecution[]>>;
  retry(executionId: string): Promise<ApiResult<ToolExecution>>;
}

export interface TaskApi {
  list(): Promise<ApiResult<TaskInfo[]>>;
  listAudit(query?: AuditQuery): Promise<ApiResult<AuditPage>>;
  cancel(taskId: string): Promise<ApiResult<TaskInfo>>;
  retry(taskId: string): Promise<ApiResult<TaskInfo>>;
}

export interface ConfirmationApi {
  get(id: string): Promise<ApiResult<ConfirmationRequest>>;
  confirm(input: {
    id: string;
    planHash: string;
    confirmationToken: string;
  }): Promise<ApiResult<ConfirmationDecision>>;
}

export interface SettingsApi {
  get(): Promise<ApiResult<AppSettings>>;
}

export interface WorkspaceRootInput {
  name: string;
  type: WorkspaceRoot["type"];
  path: string;
  platform: WorkspaceRoot["platform"];
  scanDepth: number;
  followSymlinks: boolean;
  excludePatterns: string[];
  enabled: boolean;
}

export interface WorkspaceImpact {
  summary: string;
  affectedProjects: number;
  paths: string[];
}

export interface WorkspaceScan {
  taskId: string;
  workspaceRootId: string;
  status: "running" | "completed" | "cancelled" | "failed";
  progress: number;
  discovered: number;
  indexed: number;
  skipped: number;
  warnings: ApiWarning[];
}

export interface WorkspaceApi {
  list(): Promise<ApiResult<WorkspaceRoot[]>>;
  preview(
    input: WorkspaceRootInput,
    id?: string,
  ): Promise<ApiResult<WorkspaceImpact>>;
  create(input: WorkspaceRootInput): Promise<ApiResult<WorkspaceRoot>>;
  update(
    id: string,
    input: WorkspaceRootInput,
  ): Promise<ApiResult<WorkspaceRoot>>;
  remove(id: string): Promise<ApiResult<WorkspaceImpact>>;
  scan(id: string): Promise<ApiResult<WorkspaceScan>>;
  cancelScan(taskId: string): Promise<ApiResult<WorkspaceScan>>;
}

export type ProjectAvailability = "ready" | "missing" | "offline";
export interface IndexedProject extends Project {
  status: ProjectAvailability;
  manuallyConfigured: boolean;
}
export interface ProjectConfigurationInput {
  workspaceRootId: string;
  name: string;
  path: string;
}
export type ProjectSort = "name" | "last_modified";
export interface ProjectQuery {
  search?: string;
  workspaceRootId?: string;
  kind?: Project["kind"];
  label?: string;
  favorite?: boolean;
  hidden?: boolean;
  status?: ProjectAvailability;
  sort?: ProjectSort;
  descending?: boolean;
  page: number;
  pageSize: number;
}
export interface ProjectPage {
  items: IndexedProject[];
  page: number;
  pageSize: number;
  total: number;
}
export interface ProjectApi {
  list(query: ProjectQuery): Promise<ApiResult<ProjectPage>>;
  get(id: string): Promise<ApiResult<IndexedProject>>;
  setFavorite(
    id: string,
    favorite: boolean,
  ): Promise<ApiResult<IndexedProject>>;
  update(
    id: string,
    input: ProjectConfigurationInput,
  ): Promise<ApiResult<IndexedProject>>;
  add(input: ProjectConfigurationInput): Promise<ApiResult<IndexedProject>>;
  hide(id: string): Promise<ApiResult<IndexedProject>>;
  restore(id: string): Promise<ApiResult<IndexedProject>>;
  relocate(
    id: string,
    workspaceRootId: string,
  ): Promise<ApiResult<IndexedProject>>;
  initialize(
    id: string,
    target: "git" | "vibeversion",
  ): Promise<ApiResult<IndexedProject>>;
}

export type ProjectPairInput = Omit<
  ProjectPair,
  "id" | "createdAt" | "updatedAt"
>;
export type SyncProfileInput = Omit<
  SyncProfile,
  "id" | "createdAt" | "updatedAt"
> & { version?: number };

export interface PairingApi {
  listIdentities(): Promise<ApiResult<GitIdentity[]>>;
  createIdentity(input: GitIdentityInput): Promise<ApiResult<GitIdentity>>;
  updateIdentity(
    id: string,
    input: GitIdentityInput,
  ): Promise<ApiResult<GitIdentity>>;
  removeIdentity(id: string): Promise<ApiResult<boolean>>;
  authorizeGitHub(): Promise<ApiResult<GitHubAuthorizationResult>>;
  list(): Promise<ApiResult<ProjectPair[]>>;
  create(input: ProjectPairInput): Promise<ApiResult<ProjectPair>>;
  update(id: string, input: ProjectPairInput): Promise<ApiResult<ProjectPair>>;
  previewRemove(id: string): Promise<ApiResult<RemoveProjectPairPreview>>;
  remove(id: string): Promise<ApiResult<boolean>>;
  createPlan(pairId: string): Promise<ApiResult<SyncPlan>>;
  createProjectPlans(
    privateProjectId: string,
  ): Promise<ApiResult<OneToManyPlan>>;
  listWorkflowCommands(): Promise<ApiResult<WorkflowCommandSpec[]>>;
  createWorkflowPlan(pairId: string): Promise<ApiResult<TransformWorkflowPlan>>;
  issueWorkflowConfirmation(
    plan: TransformWorkflowPlan,
  ): Promise<ApiResult<ConfirmationChallenge>>;
  executeWorkflow(input: {
    plan: TransformWorkflowPlan;
    confirmationToken?: string | null;
  }): Promise<ApiResult<TransformWorkflowExecution>>;
  createBidirectionalPlan(
    pairId: string,
    settings: AdvancedSyncSettings,
  ): Promise<ApiResult<BidirectionalPlan>>;
  resolveBidirectionalPlan(
    planToken: string,
    decisions: ConflictDecision[],
  ): Promise<ApiResult<ResolutionSet>>;
  issueAdvancedConfirmation(
    planToken: string,
    resolutionToken: string,
    settings: AdvancedSyncSettings,
  ): Promise<ApiResult<ConfirmationChallenge>>;
  applyBidirectional(input: {
    plan: BidirectionalPlan;
    settings: AdvancedSyncSettings;
    resolution: ResolutionSet;
    decisions: ConflictDecision[];
    confirmationToken: string;
  }): Promise<ApiResult<AdvancedApplyResult>>;
}

export interface SyncProfileApi {
  list(): Promise<ApiResult<SyncProfile[]>>;
  create(input: SyncProfileInput): Promise<ApiResult<SyncProfile>>;
  update(id: string, input: SyncProfileInput): Promise<ApiResult<SyncProfile>>;
  remove(id: string): Promise<ApiResult<boolean>>;
}

export interface ExtensionApi {
  listPlugins(): Promise<ApiResult<PluginInfo[]>>;
  analyzeCommand(command: string): Promise<ApiResult<VcAssessment>>;
  search(input: UnifiedSearchRequest): Promise<ApiResult<UnifiedSearchPage>>;
  cancelSearch(taskId: string): Promise<ApiResult<UnifiedSearchPage>>;
}

export interface SnapshotApi {
  diagnose(projectId: string): Promise<ApiResult<VvCatalogDiagnosis>>;
  previewSave(
    projectId: string,
    tag: string,
  ): Promise<ApiResult<VvSavePreview>>;
  reviewSave(
    projectId: string,
    tag: string,
    message: string,
  ): Promise<ApiResult<ReviewedVvSave>>;
  applySave(confirmationId: string): Promise<ApiResult<VvSaveOutcome>>;
  discardSave(confirmationId: string): Promise<ApiResult<boolean>>;
  list(query: SnapshotQuery): Promise<ApiResult<SnapshotRecord[]>>;
  get(
    projectId: string,
    snapshotId: string,
  ): Promise<ApiResult<SnapshotDetail>>;
  previewRestore(
    projectId: string,
    snapshotId: string,
  ): Promise<ApiResult<RestorePlan>>;
  restore(input: {
    planToken: string;
    confirmationToken: string;
    createRollbackSnapshot: boolean;
  }): Promise<ApiResult<RestoreExecution>>;
  cancelRestore(taskId: string): Promise<ApiResult<RestoreExecution>>;
  hookStatus(projectId: string): Promise<ApiResult<HookStatus>>;
  previewHook(
    projectId: string,
    action: HookAction,
  ): Promise<ApiResult<HookPlan>>;
  applyHook(
    projectId: string,
    planToken: string,
  ): Promise<ApiResult<HookStatus>>;
}

export interface LocalGitIdentity {
  pairId: string;
  author: {
    repositoryLocal: { name: string | null; email: string | null };
    binding: { name: string | null; email: string | null } | null;
    differsFromRepositoryLocal: boolean | null;
  };
  gh:
    | { state: "recorded"; login: string }
    | { state: "not_reported" | "unavailable" };
  remotes: { remote: string; fetch: LocalGitRoute; push: LocalGitRoute }[];
  orphanedBindings: {
    remote: string;
    direction: "fetch" | "push";
    account: string;
  }[];
}

export interface LocalGitRoute {
  status:
    | "bound"
    | "unbound"
    | "stale"
    | "configuration-blocked"
    | "unsupported-github-url"
    | "legacy-unverified";
  transport: string;
  account: { alias: string; login: string } | null;
  bindingId?: string;
  endpoint?: { host: string; owner: string; repository: string } | null;
}

export interface VibeRemoteApi {
  diagnoseLocalIdentity(pairId: string): Promise<ApiResult<LocalGitIdentity>>;
  /** Protocol 2: IDs belong to VR, not the legacy GUI pair database. */
  core(
    operation: string,
    id?: string,
    direction?: string,
    options?: Record<string, string | string[] | boolean>,
  ): Promise<ApiResult<unknown>>;
  overview(pairId: string): Promise<ApiResult<VrOverview>>;
  previewSync(request: VrSyncPreviewRequest): Promise<ApiResult<VrSyncPreview>>;
}

export interface GitAdvancedApi {
  status(
    pairId: string,
    remoteSelection: string,
  ): Promise<ApiResult<GitWorkingTreeStatus>>;
  listRepositories(pairId: string): Promise<ApiResult<string[]>>;
  addRemote(
    pairId: string,
    repositoryName: string,
    remoteName: string,
    url: string,
  ): Promise<ApiResult<import("../../types/contracts").GitRemoteView>>;
  listRemotes(
    pairId: string,
  ): Promise<ApiResult<import("../../types/contracts").GitRemoteView[]>>;
  previewNetwork(
    pairId: string,
    remoteName: string,
    operation: GitNetworkOperation,
    branch?: string,
  ): Promise<ApiResult<GitNetworkPreview>>;
  issueNetworkConfirmation(
    pairId: string,
    preview: GitNetworkPreview,
  ): Promise<ApiResult<ConfirmationChallenge>>;
  applyNetwork(
    pairId: string,
    preview: GitNetworkPreview,
    confirmationToken?: string,
  ): Promise<ApiResult<GitNetworkResult>>;
  previewCommit(
    pairId: string,
    remoteSelection: string,
    stagePaths: string[],
    unstagePaths: string[],
    message: string,
  ): Promise<ApiResult<CommitPlan>>;
  issueCommitConfirmation(
    pairId: string,
    planHash: string,
  ): Promise<ApiResult<ConfirmationChallenge>>;
  applyCommit(
    pairId: string,
    plan: CommitPlan,
    confirmationToken: string,
  ): Promise<ApiResult<CommitResult>>;
  previewPublish(
    pairId: string,
    remoteNames: string[],
    mode: "sequential" | "parallel",
  ): Promise<ApiResult<MultiRemotePublishPlan>>;
  issuePublishConfirmation(
    pairId: string,
    planHash: string,
  ): Promise<ApiResult<ConfirmationChallenge>>;
  applyPublish(
    pairId: string,
    plan: MultiRemotePublishPlan,
    confirmationToken: string,
  ): Promise<ApiResult<MultiRemotePublishResult>>;
}

export interface AutomationApi {
  list(): Promise<ApiResult<AutomationDefinition[]>>;
  save(
    definition: AutomationDefinition,
  ): Promise<ApiResult<AutomationDefinition>>;
  listRuns(definitionId?: string): Promise<ApiResult<AutomationRun[]>>;
  setEnabled(
    definitionId: string,
    enabled: boolean,
  ): Promise<ApiResult<AutomationDefinition>>;
  runNow(definitionId: string): Promise<ApiResult<AutomationRun>>;
}

export interface SyncRecoveryNotice {
  pairId: string;
  projectId: string;
  state: "review_required" | "inspection_unavailable";
  pendingRecords: number;
  recordIds: string[];
}

export interface RecoveryReviewResult {
  entries: RecoveryEntryReview[];
  manifestState:
    "original_matches" | "candidate_matches" | "diverged" | "unavailable";
}

export interface RecoveryEntryReview {
  relativePath: string;
  state:
    | "original_matches"
    | "applied_matches"
    | "restore_from_backup_possible"
    | "unknown_changes"
    | "unavailable";
  backupMatchesOriginal: boolean;
}

export interface VrWorkbenchPair {
  id: string;
  name: string;
  privateRoot: string;
  gitRoot: string;
  profileId: string;
}

export interface VrRules {
  include: string[];
  exclude: string[];
  preserve: string[];
}

export interface VrWorkbenchProfile {
  id: string;
  name: string;
  version: number;
  rules: VrRules;
}

export interface VrExcludePreview {
  pairId: string;
  profile: VrWorkbenchProfile;
  proposedRules: VrRules;
  referencedBy: { id: string; name: string }[];
  changed: boolean;
}

export type VrExcludeScope = "current-pair" | "shared-profile";

export interface PrepareVrExclude {
  pairId: string;
  exclude: string;
  scope: VrExcludeScope;
  profileName?: string;
}

export interface LocalToolInventory {
  directory: string;
  supported: boolean;
  issues: string[];
  tools: {
    descriptor: {
      id: string;
      label: string;
      executable: string;
      versionArgs: string[];
      acceptedVersions: string[];
      operations: { id: string; label: string; args: string[] }[];
    };
    manifestDigest: string;
    enabled: boolean;
    version: string | null;
  }[];
}

export type ProposalContext = "vr-exclude" | "local-tools";

export type WorkbenchProposal =
  | { kind: "vr-exclude"; glob: string }
  | {
      kind: "local-operation";
      toolId: string;
      operationId: string;
      manifestDigest: string;
      label: string;
    }
  | { kind: "clarify"; message: string };

export interface AcfProjectStatus {
  declared: boolean;
  mount: {
    active: boolean;
    external: boolean;
    grants: { path: string; required: boolean }[];
  } | null;
}

export interface AcfExplanation {
  fragments: {
    source: { path: string; sha256: string };
    reason: string;
    required: boolean;
  }[];
  deferred: string[];
  unavailable: string[];
}

export interface IpcApi {
  relay: {
    read(request: RelayRequest): Promise<ApiResult<RelayReadout>>;
    handoff(request: HandoffRequest): Promise<ApiResult<HandoffReadout>>;
    author(request: AuthorRequest): Promise<ApiResult<AuthorReadout>>;
    route(request: RouteRequest): Promise<ApiResult<RouteReadout>>;
    accountRemoval(
      request: AccountRemovalRequest,
    ): Promise<ApiResult<AccountRemovalReadout>>;
    accountSave(
      request: AccountSaveRequest,
    ): Promise<ApiResult<AccountSaveReadout>>;
  };
  acf: {
    status(projectId: string): Promise<ApiResult<AcfProjectStatus>>;
    explain(
      projectId: string,
      goal: string,
    ): Promise<ApiResult<AcfExplanation>>;
  };
  proposals: {
    draft(
      context: ProposalContext,
      message: string,
    ): Promise<ApiResult<WorkbenchProposal>>;
  };
  localTools: {
    list(): Promise<ApiResult<LocalToolInventory>>;
    enable(
      toolId: string,
      manifestDigest: string,
    ): Promise<ApiResult<LocalToolInventory>>;
    disable(toolId: string): Promise<ApiResult<LocalToolInventory>>;
    pickAndRun(
      toolId: string,
      operationId: string,
      manifestDigest: string,
    ): Promise<ApiResult<{ value: unknown } | null>>;
  };
  workbench: {
    prepareRelayExclude(request: {
      projectId: string;
      pairId: string;
      exclude: string;
      profileName: string;
    }): Promise<
      ApiResult<{ preview: VrExcludePreview; confirmationId: string | null }>
    >;
    prepareVrExclude(
      request: PrepareVrExclude,
    ): Promise<
      ApiResult<{ preview: VrExcludePreview; confirmationId: string | null }>
    >;
    discardVrExclude(confirmationId: string): Promise<ApiResult<boolean>>;
    applyVrExclude(
      confirmationId: string,
    ): Promise<ApiResult<VrWorkbenchProfile>>;
    listVrProfiles(): Promise<ApiResult<{ profiles: VrWorkbenchProfile[] }>>;
    previewVrExclude(
      pairId: string,
      exclude: string,
    ): Promise<ApiResult<VrExcludePreview>>;
    read(
      operationId: "vr.pair.list",
    ): Promise<ApiResult<{ pairs: VrWorkbenchPair[] }>>;
  };
  safetySnapshots: {
    verify(
      projectId: string,
      recordId: string,
      requestId: string,
    ): Promise<ApiResult<{ fileCount: number; totalBytes: number }>>;
    create(projectId: string, requestId: string): Promise<ApiResult<string>>;
    list(projectId: string): Promise<ApiResult<string[]>>;
    cancel(requestId: string): Promise<ApiResult<boolean>>;
  };
  syncRecovery: {
    list(): Promise<ApiResult<SyncRecoveryNotice[]>>;
    review(input: {
      pairId: string;
      projectId: string;
      recordId: string;
      requestId: string;
    }): Promise<ApiResult<RecoveryReviewResult>>;
    cancel(requestId: string): Promise<ApiResult<boolean>>;
  };
  tools: ToolApi;
  tasks: TaskApi;
  confirmations: ConfirmationApi;
  settings: SettingsApi;
  workspaces: WorkspaceApi;
  projects: ProjectApi;
  pairs: PairingApi;
  syncProfiles: SyncProfileApi;
  snapshots: SnapshotApi;
  extensions: ExtensionApi;
  automation: AutomationApi;
  vibeRemote: VibeRemoteApi;
  gitAdvanced: GitAdvancedApi;
}
