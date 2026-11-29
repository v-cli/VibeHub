/** Stable application error codes shared with the Rust IPC boundary. */
export const ERROR_CODES = [
  "INVALID_ARGUMENT",
  "NOT_FOUND",
  "PATH_INVALID",
  "CONFLICT",
  "NETWORK_ERROR",
  "DEPENDENCY_MISSING",
  "PROTOCOL_MISMATCH",
  "MALFORMED_OUTPUT",
  "OUTPUT_LIMIT_EXCEEDED",
  "AUTH_REQUIRED",
  "KEYRING_UNAVAILABLE",
  "SECURITY_BLOCKED",
  "PROCESS_TIMEOUT",
  "PROCESS_CANCELLED",
  "IO_ERROR",
  "DATABASE_ERROR",
  "INTERNAL_ERROR",
] as const;

export type ErrorCode = (typeof ERROR_CODES)[number];

/** A non-fatal issue returned alongside an otherwise usable response. */
export interface ApiWarning {
  code: string;
  message: string;
  details?: Record<string, unknown>;
}

/** A stable, serializable error. Callers branch on code, never message text. */
export interface ApiError {
  code: ErrorCode | (string & {});
  message: string;
  retryable: boolean;
  details?: Record<string, unknown>;
}

/** Every Tauri command returns this envelope. */
export type ApiResult<T> =
  | { ok: true; data: T; warnings: ApiWarning[]; requestId: string }
  | { ok: false; error: ApiError; warnings: ApiWarning[]; requestId: string };

/** Protocol v1 result emitted by a v-cli tool. */
export interface ToolProtocolResult<T = unknown> {
  protocolVersion: string;
  tool: string;
  toolVersion: string;
  requestId: string;
  ok: boolean;
  data: T | null;
  warnings: ApiWarning[];
  error: ApiError | null;
}

export interface VrRemoteStatus {
  name: string;
  provider?: string | null;
  defaultBranch?: string | null;
  authenticated?: boolean | null;
  url?: string;
  isDefault?: boolean;
}

export interface VrStatus {
  repository: string;
  project?: string;
  remotes: VrRemoteStatus[];
  warnings: string[];
  snapshots?: Array<{ version: string; label: string; synced: boolean }>;
  lastPush?: Record<string, unknown> | null;
}

export interface VrDoctorCheck {
  id: string;
  status: string;
  summary: string;
  errorCode?: string | null;
  suggestedPlan?: string | null;
}

export interface VrDoctor {
  checks: VrDoctorCheck[];
  warnings: string[];
}

export interface VrSyncPreview {
  privateRoot: string;
  gitRoot: string;
  direction: string;
  applied: boolean;
  copied: number;
  deleted: number;
  skipped: number;
  conflicts: number;
  items: Array<{
    relativePath: string;
    action: string;
    sensitive: boolean;
    reason: string;
  }>;
  warnings: string[];
}

export interface VrOverview {
  status: VrStatus;
  doctor: VrDoctor;
}

export interface VrSyncPreviewRequest {
  pairId: string;
  direction: "private_to_git" | "git_to_private" | "bidirectional";
  delete: boolean;
  allowSensitive: boolean;
  excludes: string[];
}

export const TASK_EVENT_TYPES = [
  "started",
  "progress",
  "warning",
  "log",
  "waiting_confirmation",
  "completed",
  "failed",
  "cancelled",
] as const;

export type TaskEventType = (typeof TASK_EVENT_TYPES)[number];

/** Base payload for streaming task events. */
export interface TaskEvent {
  taskId: string;
  requestId: string;
  timestamp: string;
  type: TaskEventType;
  progress?: number;
  message?: string;
  warningCode?: string;
  error?: ApiError;
  payload?: Record<string, unknown>;
}

export interface BootstrapInfo {
  appName: string;
  appVersion: string;
  protocolVersion: string;
}

export type WorkspaceRootType = "private" | "git" | "snapshot" | "archive";
export type WorkspacePlatform = "windows" | "macos" | "linux" | "other";

export interface WorkspaceRoot {
  id: string;
  name: string;
  type: WorkspaceRootType;
  /** Absolute normalized path; `~` is expanded before persistence. */
  path: string;
  platform: WorkspacePlatform;
  scanDepth: number;
  followSymlinks: boolean;
  excludePatterns: string[];
  enabled: boolean;
  lastScannedAt: number | null;
}

export type ProjectKind = "plain" | "git" | "vv" | "git_and_vv";

export interface Project {
  id: string;
  workspaceRootId: string;
  name: string;
  path: string;
  kind: ProjectKind;
  labels: string[];
  favorite: boolean;
  hidden: boolean;
  lastModifiedAt: string | null;
  lastIndexedAt: string | null;
}

export interface ProjectPair {
  id: string;
  name: string;
  privateProjectId: string;
  /** Optional portable relative source inside the private project. */
  sourceSubpath: string | null;
  gitProjectId: string;
  syncDirection: "private_to_git" | "bidirectional";
  syncProfileId: string;
  defaultGitIdentityId: string | null;
  autoSnapshotBeforeSync: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface RemoveProjectPairPreview {
  pairId: string;
  pairName: string;
  privateProjectId: string;
  gitProjectId: string;
  syncProfileId: string;
}

export interface SyncProfile {
  id: string;
  name: string;
  includeRules: string[];
  excludeRules: string[];
  sensitiveRules: string[];
  requiredRules: string[];
  preservedRules: string[];
  forbiddenRules: string[];
  deletePolicy: string;
  symlinkPolicy: string;
  lineEndingPolicy: string;
  permissionPolicy: string;
  /** Controlled command IDs; arbitrary shell text is rejected. */
  preHooks: string[];
  postHooks: string[];
  /** Monotonic policy revision used to invalidate stale plans. */
  version: number;
  createdAt: string;
  updatedAt: string;
}

export interface GitIdentity {
  id: string;
  name: string;
  provider: string;
  host: string;
  username: string | null;
  email: string | null;
  authMethod: "ssh" | "https_helper" | "token_reference";
  credentialReference: string | null;
  sshHostAlias: string | null;
  commitAuthorName: string | null;
  commitAuthorEmail: string | null;
  signingMethod: "none" | "ssh" | "gpg";
  signingKeyReference: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface GitIdentityInput {
  name: string;
  provider: string;
  host: string;
  username: string | null;
  email: string | null;
  authMethod: "ssh" | "https_helper" | "token_reference";
  credentialReference: string | null;
  sshHostAlias: string | null;
  commitAuthorName: string | null;
  commitAuthorEmail: string | null;
  signingMethod: "none" | "ssh" | "gpg";
  signingKeyReference: string | null;
}

export interface GitHubAuthorizationResult {
  login: string;
  host: string;
  authMethod: "https_helper";
  helper: string;
  message: string;
}

export type GitNetworkOperation = "fetch" | "pull" | "push";
export interface GitRemoteView {
  name: string;
  remoteName: string;
  repository: string;
  repositoryName: string;
  url: string;
  pushUrl: string | null;
  defaultBranch: string | null;
  provider: {
    kind: "github" | "gitlab" | "gitea" | "self_hosted" | "local_bare";
    host: string | null;
    owner: string | null;
    repository: string | null;
    localPath: string | null;
  };
  identity: {
    id: string;
    name: string;
    provider: string;
    host: string;
    authMethod: string;
    commitAuthorName: string | null;
    commitAuthorEmail: string | null;
  } | null;
  isDefault: boolean;
}
export interface GitNetworkPreview {
  operation: GitNetworkOperation;
  repository: string;
  remote: string;
  remoteUrl: string;
  branch: string;
  authIdentityId: string;
  authIdentityName: string;
  authMethod: GitIdentity["authMethod"];
  commitAuthorName: string | null;
  commitAuthorEmail: string | null;
  aheadCommits: Array<{
    oid: string;
    shortOid: string;
    subject: string;
    authorName: string;
    authorEmail: string;
  }>;
  force: boolean;
  risk: "medium" | "high" | "highest";
  commandPreview: string;
  warnings: string[];
  requiresConfirmation: boolean;
}

export interface GitNetworkResult {
  operation: GitNetworkOperation;
  remote: string;
  branch: string;
  output: string;
  remoteHead: string | null;
  localHead: string | null;
  workingTreeUpdated: boolean;
}

export interface RemoteBinding {
  id: string;
  projectId: string;
  name: string;
  provider: string;
  url: string;
  branch: string | null;
  gitIdentityId: string | null;
  isDefault: boolean;
  lastFetchAt: string | null;
  lastPushAt: string | null;
}

export type RiskLevel = "low" | "medium" | "high" | "critical";

export interface CommandSpec {
  toolId: string;
  command: string;
  readOnly: boolean;
  supportsDryRun: boolean;
  supportsStream: boolean;
  supportsCancel: boolean;
  argumentsSchema: Record<string, unknown>;
}

export interface CommandExecutionRequest {
  toolId: string;
  command: string;
  args: string[];
  cwd: string | null;
  dryRun: boolean;
  nonInteractive: boolean;
  requestId: string;
}

export interface OperationImpact {
  summary: string;
  affectedPaths: string[];
  createCount: number;
  modifyCount: number;
  deleteCount: number;
  reversible: boolean;
}

export interface ConfirmationPlan {
  operationId: string;
  riskLevel: RiskLevel;
  title: string;
  impact: OperationImpact;
  confirmationText: string | null;
  expiresAt: string | null;
}

export interface Snapshot {
  id: string;
  projectId: string;
  label: string | null;
  createdAt: string;
  sizeBytes: number | null;
}

export interface GitStatus {
  branch: string | null;
  detached: boolean;
  staged: number;
  modified: number;
  untracked: number;
  ahead: number;
  behind: number;
}

export type DiffKind =
  | "added"
  | "modified"
  | "deleted"
  | "ignored"
  | "sensitive"
  | "conflict"
  | "unchanged";

export interface DiffFileMetadata {
  size: number;
  modifiedAtMs: number | null;
  contentHash?: string;
  fileType: "file" | "symlink" | "other";
}

export interface DiffItem {
  relativePath: string;
  kind: DiffKind;
  source?: DiffFileMetadata;
  target?: DiffFileMetadata;
  reason?: string;
  rule?: string;
  riskLevel: RiskLevel;
  selected: boolean;
  selectable: boolean;
}

export interface DiffStats {
  added: number;
  modified: number;
  deleted: number;
  ignored: number;
  sensitive: number;
  conflict: number;
  unchanged: number;
}

export interface PlanBinding {
  pairId: string;
  sourceRoot: string;
  targetRoot: string;
  profileId: string;
  gitIdentityId: string | null;
  sourceVersionHash: string;
  targetVersionHash: string;
  profileVersionHash: string;
  identityVersionHash: string;
  createdAt: string;
  expiresAt: string;
  planToken: string;
}

export interface SyncPlan {
  deletePolicy: "never";
  items: DiffItem[];
  stats: DiffStats;
  warnings: ApiWarning[];
  binding: PlanBinding | null;
}

export interface WorkflowCommandSpec {
  id: string;
  label: string;
  kind: "transform" | "validation";
  riskLevel: RiskLevel;
  writesTarget: boolean;
  declaredOutputs: string[];
  description: string;
}

export interface WorkflowPlanStep {
  order: number;
  phase: "pre_sync" | "post_sync";
  command: WorkflowCommandSpec;
}

export interface TransformWorkflowPlan {
  pairId: string;
  profileId: string;
  profileVersion: number;
  sourceRoot: string;
  targetRoot: string;
  steps: WorkflowPlanStep[];
  writesTarget: boolean;
  requiresConfirmation: boolean;
  planToken: string;
}

export interface ConfirmationChallenge {
  token: string;
  taskId: string;
  impactSummary: string;
  expiresAtMs: number;
}

export interface TransformWorkflowExecution {
  planToken: string;
  steps: Array<{
    commandId: string;
    status: string;
    outputHashes: Record<string, string>;
  }>;
  rollbackPerformed: boolean;
}

export interface AdvancedSyncSettings {
  advancedModeEnabled: boolean;
  mode: "private_to_git" | "bidirectional";
  propagateDeletes: boolean;
  mirrorEnabled: boolean;
}

export type AdvancedConflictResolution =
  "skip" | "use_private" | "keep_git" | "manual_merge";
export interface ConflictDecision {
  relativePath: string;
  resolution: AdvancedConflictResolution;
  manualContent?: number[];
}
export interface BidirectionalPlan {
  pairId: string;
  planToken: string;
  items: Array<{
    relativePath: string;
    change: string;
    requiresResolution: boolean;
    deleteRisk: boolean;
    inboundBlocked: boolean;
    reason?: string;
  }>;
  renames: Array<{
    side: string;
    fromPath: string;
    toPath: string;
    contentHash: string;
    confidence: string;
  }>;
  warnings: ApiWarning[];
  conflicts: number;
  deleteChanges: number;
  inboundBlocked: number;
}
export interface ResolutionSet {
  sourcePlanToken: string;
  resolutionToken: string;
  resolutions: Array<{
    relativePath: string;
    resolution: AdvancedConflictResolution;
    resolvedHash?: string;
  }>;
}
export interface AdvancedApplyResult {
  planToken: string;
  resolutionToken: string;
  copiedToPrivate: number;
  copiedToGit: number;
  deletedFromPrivate: number;
  deletedFromGit: number;
  skipped: number;
  rollbackPerformed: boolean;
  manifestVersion: number | null;
}

export interface GitWorkingTreeStatus {
  stagedPaths: string[];
  unstagedPaths: string[];
  conflictPaths: string[];
  currentBranch: string | null;
}
export interface CommitPlan {
  repository: string;
  stagePaths: string[];
  unstagePaths: string[];
  finalStagedPaths: string[];
  message: string;
  identityId: string;
  identity: {
    authorName: string;
    authorEmail: string;
    signingMethod: string;
    signingReferenceConfigured: boolean;
  };
  sensitiveFindings: Array<{ path: string; finding: unknown }>;
  commandPreview: string;
  planHash: string;
  requiresConfirmation: boolean;
}
export interface CommitResult {
  oid: string;
  shortOid: string;
  subject: string;
}
export interface MultiRemotePublishPlan {
  repository: string;
  mode: "sequential" | "parallel";
  remotes: Array<{
    remote: string;
    remoteUrl: string;
    branch: string;
    authIdentityId: string;
    authIdentityName: string;
    commandPreview: string;
  }>;
  planHash: string;
  requiresConfirmation: boolean;
  warnings: string[];
}
export interface MultiRemotePublishResult {
  outcomes: Array<{
    remote: string;
    identityId: string;
    branch: string;
    status: "succeeded" | "failed" | "skipped";
    error?: ApiError;
  }>;
  succeeded: number;
  failed: number;
  retryRemoteNames: string[];
  partialFailure: boolean;
  rollbackAttempted: boolean;
}

export interface AutomationDefinition {
  id: string;
  name: string;
  enabled: boolean;
  schedule:
    | { kind: "interval"; every_seconds: number }
    | { kind: "daily"; hour: number; minute: number; weekdays: number[] };
  timezoneOffsetMinutes: number;
  missedRunPolicy: "skip" | "run_once" | "catch_up";
  maxCatchUpRuns: number;
  maxConcurrentRuns: number;
  disableAfterFailures: number;
  consecutiveFailures: number;
  backoffUntilMs: number | null;
  lastScheduledAtMs: number | null;
  nextRunAtMs: number;
  authorization: {
    allowSnapshot: boolean;
    approvedSyncProfileId: string | null;
    push: null;
  };
  steps: Array<{
    id: string;
    capability: "diff" | "sync";
    resourceKey: string;
    failurePolicy: "stop" | "continue";
  }>;
  createdAtMs: number;
  updatedAtMs: number;
}
export interface AutomationRun {
  id: string;
  definitionId: string;
  scheduledForMs: number;
  triggeredAtMs: number;
  status: string;
  currentStep: string | null;
  taskIds: string[];
  errorCode: string | null;
  finishedAtMs: number | null;
}

export interface BatchPlanItem {
  pairId: string;
  targetRoot: string;
  gitIdentityId: string | null;
  plan?: SyncPlan;
  error?: ApiError;
}

export interface OneToManyPlan {
  sourceRoot: string;
  targets: BatchPlanItem[];
  ready: number;
  blocked: number;
  totalAdded: number;
  totalModified: number;
  totalDeleted: number;
  totalSensitive: number;
  totalConflicts: number;
}

export interface RemoteStatus {
  remoteBindingId: string;
  reachable: boolean;
  authenticated: boolean | null;
  ahead: number | null;
  behind: number | null;
  checkedAt: string;
}
