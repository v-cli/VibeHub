import type { ApiResult } from "../../types/contracts";
import type {
  AppSettings,
  IndexedProject,
  ConfirmationRequest,
  IpcApi,
  TaskInfo,
  ToolExecution,
  ToolExecutionRequest,
  ToolInfo,
  WorkspaceRootInput,
} from "./types";
import type {
  GitIdentity,
  OneToManyPlan,
  ProjectPair,
  SyncPlan,
  SyncProfile,
  TransformWorkflowPlan,
  WorkflowCommandSpec,
  WorkspaceRoot,
} from "../../types/contracts";
import type {
  HookPlan,
  HookStatus,
  RestoreExecution,
  RestorePlan,
  SnapshotDetail,
  SnapshotRecord,
} from "../../features/snapshots/types";
import type {
  PluginInfo,
  SearchSourceType,
  UnifiedSearchPage,
  UnifiedSearchResult,
} from "../../features/extensions/types";

const now = "2026-08-15T06:30:00.000Z";

const initialPlugins: PluginInfo[] = [
  {
    id: "builtin-vc",
    name: "vc",
    displayName: "Vibe Command",
    version: "1.0.0",
    protocolVersion: "1.0",
    minimumGuiVersion: "0.1.0",
    source: "Built into VibeHub",
    signature: "builtin",
    trust: "built_in",
    compatibility: "compatible",
    capabilities: ["command.explain", "command.risk"],
    permissions: ["project.read_metadata", "keyring.reference"],
    dependencies: [],
    executableCommands: ["explain"],
    upgradeAdvice: null,
    commands: [
      {
        name: "explain",
        title: "Explain command",
        description:
          "Explain argv and return structured risk without executing it.",
        readOnly: true,
        risk: "read_only",
        permissions: ["project.read_metadata", "keyring.reference"],
        supportsDryRun: false,
        supportsStream: false,
        supportsCancel: false,
        arguments: [],
      },
    ],
  },
  {
    id: "builtin-vs",
    name: "vs",
    displayName: "Vibe Search",
    version: "1.0.0",
    protocolVersion: "1.0",
    minimumGuiVersion: "0.1.0",
    source: "Built into VibeHub",
    signature: "builtin",
    trust: "built_in",
    compatibility: "compatible",
    capabilities: [
      "search.project",
      "search.workspace",
      "search.snapshot",
      "search.repository",
    ],
    permissions: [
      "project.read_metadata",
      "project.read_content",
      "snapshot.read_metadata",
    ],
    dependencies: [],
    executableCommands: ["search"],
    upgradeAdvice: null,
    commands: [],
  },
  {
    id: "third-party-audit",
    name: "audit-helper",
    displayName: "Audit Helper",
    version: "0.4.0",
    protocolVersion: "1.0",
    minimumGuiVersion: "0.1.0",
    source: "~/.v-cli/plugins/audit-helper/manifest.json",
    signature: null,
    trust: "untrusted",
    compatibility: "compatible",
    capabilities: ["doctor", "repository.audit"],
    permissions: ["repository.read_metadata"],
    dependencies: ["git"],
    executableCommands: ["doctor"],
    upgradeAdvice: null,
    commands: [
      {
        name: "doctor",
        title: "Safe probe",
        description: "Untrusted plugins are restricted to safe probes.",
        readOnly: true,
        risk: "read_only",
        permissions: ["repository.read_metadata"],
        supportsDryRun: false,
        supportsStream: true,
        supportsCancel: true,
        arguments: [],
      },
      {
        name: "audit",
        title: "Repository audit",
        description: "Disabled until the plugin source is trusted.",
        readOnly: true,
        risk: "read_only",
        permissions: ["project.read_content"],
        supportsDryRun: false,
        supportsStream: true,
        supportsCancel: true,
        arguments: [],
      },
    ],
  },
  {
    id: "old-protocol-plugin",
    name: "legacy-indexer",
    displayName: "Legacy Indexer",
    version: "0.8.0",
    protocolVersion: "0.9",
    minimumGuiVersion: "0.1.0",
    source: "Managed plugin catalog",
    signature: "sha256:demo",
    trust: "trusted",
    compatibility: "protocol_too_old",
    capabilities: ["search"],
    permissions: ["project.read_metadata"],
    dependencies: [],
    executableCommands: [],
    upgradeAdvice: "Upgrade the plugin to protocol 1.x.",
    commands: [],
  },
];

const initialSearchResults: UnifiedSearchResult[] = [
  {
    id: "search-private",
    sourceType: "private",
    sourceLabel: "Private DevOps",
    title: "VibeHub",
    location: "/Users/demo/Documents/_DevOps_/v-cli/VibeHub",
    excerpt:
      "Private content stays on-device; only this local excerpt is shown.",
    privateContentRedacted: false,
    permission: "allowed",
  },
  {
    id: "search-git",
    sourceType: "git",
    sourceLabel: "GitOps · llm",
    title: "VibeHub repository",
    location: "/Users/demo/Documents/_GitOps_llm_/v-cli/VibeHub",
    excerpt: "public repository metadata",
    privateContentRedacted: false,
    permission: "allowed",
  },
  {
    id: "search-snapshot",
    sourceType: "snapshot",
    sourceLabel: "VibeVersion Archive",
    title: "Before public sync",
    location: "snapshot://p1/snap-release",
    excerpt: "Snapshot metadata and locally indexed paths",
    privateContentRedacted: false,
    permission: "allowed",
  },
  {
    id: "search-remote",
    sourceType: "remote",
    sourceLabel: "Remote provider",
    title: "v-cli/VibeHub",
    location: "remote://github/v-cli/VibeHub",
    excerpt:
      "Remote query contains terms and public metadata only; private content was not uploaded",
    privateContentRedacted: true,
    permission: "allowed",
  },
  {
    id: "search-denied",
    sourceType: "snapshot",
    sourceLabel: "Offline archive",
    title: "Restricted snapshot store",
    location: "snapshot://offline",
    excerpt: null,
    privateContentRedacted: true,
    permission: "denied",
  },
];

const initialTools: ToolInfo[] = [
  {
    id: "git",
    name: "Git",
    path: "<PATH>/git",
    version: "2.51.0",
    protocolVersion: "native",
    health: "healthy",
    capabilities: ["version", "status", "diff", "push"],
    trustedPath: true,
    installCandidates: ["<SYSTEM_PATH>/git"],
    recommendedVersion: "2.51.0",
    dependencies: [],
    minimumGuiVersion: "0.1.0",
    commands: [
      {
        name: "status",
        title: "Repository status",
        description:
          "Read structured repository status without parsing human output.",
        readOnly: true,
        dangerous: false,
        supportsDryRun: false,
        supportsStream: true,
        supportsCancel: true,
        arguments: [
          {
            id: "project",
            label: "Project",
            type: "project",
            required: true,
            options: [
              { value: "private-vcli", label: "v-cli / private" },
              { value: "git-vcli", label: "v-cli / git" },
            ],
          },
          {
            id: "includeUntracked",
            label: "Include untracked",
            type: "boolean",
            defaultValue: true,
          },
          {
            id: "limit",
            label: "Maximum entries",
            type: "number",
            minimum: 1,
            maximum: 500,
            defaultValue: 100,
          },
        ],
      },
      {
        name: "push",
        title: "Push branch",
        description:
          "Network write operation bound to a known project and identity.",
        readOnly: false,
        dangerous: true,
        supportsDryRun: true,
        supportsStream: true,
        supportsCancel: true,
        arguments: [
          {
            id: "project",
            label: "Project",
            type: "project",
            required: true,
            options: [{ value: "git-vcli", label: "v-cli / git" }],
          },
          {
            id: "remote",
            label: "Remote",
            type: "enum",
            required: true,
            options: [
              { value: "origin", label: "origin" },
              { value: "backup", label: "backup" },
            ],
          },
          {
            id: "identity",
            label: "Git identity",
            type: "identity",
            required: true,
            options: [
              { value: "github-llm", label: "GitHub · llm" },
              { value: "github-next", label: "GitHub · next" },
            ],
          },
          {
            id: "token",
            label: "One-time authorization",
            type: "string",
            sensitive: true,
            required: true,
          },
        ],
      },
    ],
    checkedAt: now,
  },
  {
    id: "gh",
    name: "GitHub CLI",
    path: "/usr/local/bin/gh",
    version: "2.98.0",
    protocolVersion: "native",
    health: "healthy",
    capabilities: ["version", "auth"],
    trustedPath: true,
    installCandidates: [
      "/opt/homebrew/bin/gh",
      "/usr/local/bin/gh",
      "<SYSTEM_PATH>/gh",
    ],
    recommendedVersion: "2.0.0",
    upgradeAdvice:
      "Required for GitHub browser authorization in Git & Remotes. Install from https://cli.github.com/ if missing.",
    dependencies: ["git"],
    minimumGuiVersion: "0.1.0",
    commands: [],
    checkedAt: now,
  },
  {
    id: "vv",
    name: "VibeVersion",
    path: null,
    version: null,
    protocolVersion: null,
    health: "missing",
    capabilities: [],
    trustedPath: false,
    installCandidates: ["<VIBE_HOME>/bin/vv", "<SYSTEM_PATH>/vv"],
    recommendedVersion: "1.0.0",
    upgradeAdvice: "Install vv 1.0 or later in an approved path.",
    dependencies: [],
    minimumGuiVersion: "0.1.0",
    commands: [],
    checkedAt: now,
    error: {
      code: "DEPENDENCY_MISSING",
      message: "vv was not found in approved paths",
    },
  },
  {
    id: "vr",
    name: "VibeRemote",
    path: "<VIBE_HOME>/bin/vr",
    version: "0.8.0",
    protocolVersion: "0.9",
    health: "incompatible",
    capabilities: ["version", "doctor"],
    trustedPath: true,
    installCandidates: ["<VIBE_HOME>/bin/vr"],
    recommendedVersion: "1.0.0",
    upgradeAdvice: "Upgrade vr to protocol 1.0 before write operations.",
    dependencies: ["git"],
    minimumGuiVersion: "0.1.0",
    commands: [
      {
        name: "doctor",
        title: "Remote doctor",
        description: "Run protocol health diagnostics.",
        readOnly: true,
        dangerous: false,
        supportsDryRun: false,
        supportsStream: true,
        supportsCancel: true,
        arguments: [{ id: "verbose", label: "Verbose", type: "boolean" }],
      },
    ],
    checkedAt: now,
    error: { code: "PROTOCOL_MISMATCH", message: "Protocol 1.0 is required" },
  },
];

const initialTasks: TaskInfo[] = [
  {
    id: "task-discovery",
    title: "Detect approved CLI tools",
    toolId: "git",
    type: "scan",
    projectId: "p1",
    projectName: "VibeHub",
    affectedObjectUrl: "/projects",
    risk: "read_only",
    status: "running",
    progress: 64,
    startedAt: "2026-08-15T06:28:00.000Z",
    finishedAt: null,
    logs: [
      {
        id: "log-1",
        timestamp: "2026-08-15T06:28:01.000Z",
        level: "info",
        message: "Scanning approved tool paths",
        redacted: false,
      },
      {
        id: "log-2",
        timestamp: "2026-08-15T06:28:02.000Z",
        level: "info",
        message: "Credential value: [REDACTED]",
        redacted: true,
      },
    ],
  },
  {
    id: "task-local-sync",
    title: "Preview local Private to Git sync",
    toolId: "vr",
    type: "sync",
    projectId: "p1",
    projectName: "VibeHub",
    affectedObjectUrl: "/sync",
    risk: "read_only",
    status: "succeeded",
    progress: 100,
    startedAt: "2026-08-15T06:24:00.000Z",
    finishedAt: "2026-08-15T06:24:02.000Z",
    logs: [],
    audit: [
      {
        id: "audit-local-sync-plan",
        timestamp: "2026-08-15T06:24:02.000Z",
        action: "sync.plan_created",
        actor: "user",
        outcome: "completed",
      },
    ],
  },
  {
    id: "task-doctor",
    title: "VibeRemote doctor",
    toolId: "vr",
    type: "git",
    projectId: "p2",
    projectName: "VibeHub · Git",
    affectedObjectUrl: "/git",
    risk: "remote_change",
    status: "failed",
    progress: 35,
    startedAt: "2026-08-15T06:20:00.000Z",
    finishedAt: "2026-08-15T06:20:04.000Z",
    error: { code: "PROTOCOL_MISMATCH", message: "Unsupported tool protocol" },
    logs: [
      {
        id: "log-3",
        timestamp: "2026-08-15T06:20:04.000Z",
        level: "error",
        message: "Protocol check failed",
        redacted: false,
      },
    ],
    logsTruncated: true,
    retrySuggestion: "Refresh VibeRemote capabilities, then retry doctor.",
    audit: [
      {
        id: "audit-doctor-start",
        timestamp: "2026-08-15T06:20:00.000Z",
        action: "remote.doctor",
        actor: "user",
        outcome: "accepted",
      },
      {
        id: "audit-doctor-failed",
        timestamp: "2026-08-15T06:20:04.000Z",
        action: "task.failed:PROTOCOL_MISMATCH",
        actor: "system",
        outcome: "completed",
      },
    ],
  },
  {
    id: "task-cancelled",
    title: "Read repository status",
    toolId: "git",
    type: "git",
    projectId: "p2",
    projectName: "VibeHub · Git",
    affectedObjectUrl: "/git",
    risk: "read_only",
    status: "cancelled",
    progress: 18,
    startedAt: "2026-08-15T06:10:00.000Z",
    finishedAt: "2026-08-15T06:10:02.000Z",
    error: { code: "PROCESS_CANCELLED", message: "Cancelled by user" },
    logs: [
      {
        id: "log-4",
        timestamp: "2026-08-15T06:10:02.000Z",
        level: "warning",
        message: "Cancellation acknowledged",
        redacted: false,
      },
    ],
  },
  {
    id: "task-waiting",
    title: "Review read-only capabilities",
    toolId: "vv",
    type: "snapshot",
    projectId: "p1",
    projectName: "VibeHub",
    affectedObjectUrl: "/snapshots",
    risk: "destructive",
    status: "waiting_confirmation",
    progress: 50,
    startedAt: "2026-08-15T06:05:00.000Z",
    finishedAt: null,
    logs: [],
    confirmationId: "confirmation-restore",
    audit: [
      {
        id: "audit-restore-plan",
        timestamp: "2026-08-15T06:05:00.000Z",
        action: "snapshot.restore.plan_bound",
        actor: "system",
        outcome: "accepted",
      },
    ],
  },
  {
    id: "task-queued",
    title: "Queue read-only version check",
    toolId: "git",
    type: "tool",
    projectId: null,
    projectName: null,
    affectedObjectUrl: "/tools",
    risk: "read_only",
    status: "queued",
    progress: 0,
    startedAt: null,
    finishedAt: null,
    logs: [],
  },
  {
    id: "task-succeeded",
    title: "Load Git capabilities",
    toolId: "git",
    type: "tool",
    projectId: "p2",
    projectName: "VibeHub · Git",
    affectedObjectUrl: "/tools",
    risk: "read_only",
    status: "succeeded",
    progress: 100,
    startedAt: "2026-08-15T06:00:00.000Z",
    finishedAt: "2026-08-15T06:00:01.000Z",
    logs: [
      {
        id: "log-5",
        timestamp: "2026-08-15T06:00:01.000Z",
        level: "info",
        message: "Capabilities loaded",
        redacted: false,
      },
    ],
  },
];

const initialConfirmations: ConfirmationRequest[] = [
  {
    id: "confirmation-restore",
    taskId: "task-waiting",
    operation: "Restore snapshot snap-release",
    risk: "destructive",
    planHash: "sha256:restore-plan-6a1a0d8b7f",
    confirmationToken: "RESTORE snap-release",
    expiresAt: "2026-08-15T07:05:00.000Z",
    affectedObjects: ["VibeHub", "snap-release", "4 workspace files"],
    fileCount: 4,
    backup: "Automatic rollback snapshot",
    remote: null,
    identity: null,
    reversible: true,
  },
];

const initialWorkspaces: WorkspaceRoot[] = [
  {
    id: "ws-private",
    name: "Private DevOps",
    type: "private",
    path: "/Users/demo/Documents/_DevOps_",
    platform: "macos",
    scanDepth: 4,
    followSymlinks: false,
    excludePatterns: ["node_modules", ".git"],
    enabled: true,
    lastScannedAt: 1787402400000,
  },
  {
    id: "ws-llm",
    name: "GitOps · llm",
    type: "git",
    path: "/Users/demo/Documents/_GitOps_llm_",
    platform: "macos",
    scanDepth: 3,
    followSymlinks: false,
    excludePatterns: ["node_modules"],
    enabled: true,
    lastScannedAt: 1787402280000,
  },
  {
    id: "ws-next",
    name: "GitOps · next",
    type: "git",
    path: "/Users/demo/Documents/_GitOps_next_",
    platform: "macos",
    scanDepth: 3,
    followSymlinks: false,
    excludePatterns: [],
    enabled: true,
    lastScannedAt: 1787398800000,
  },
  {
    id: "ws-archive",
    name: "VibeVersion Archive",
    type: "snapshot",
    path: "/Volumes/VibeArchive/SnapshotStore",
    platform: "macos",
    scanDepth: 2,
    followSymlinks: false,
    excludePatterns: [],
    enabled: false,
    lastScannedAt: 1787395200000,
  },
];

const initialSnapshots: SnapshotDetail[] = [
  {
    id: "snap-release",
    projectId: "p1",
    projectName: "VibeHub",
    label: "Before public sync",
    description: "Known-good state before publishing the desktop release.",
    tags: ["release", "safe"],
    createdAt: "2026-08-22T09:20:00.000Z",
    fileCount: 842,
    totalBytes: 44_879_872,
    storeLabel: "VibeVersion Archive · external",
    storeState: "available",
    hooksEnabled: true,
    remoteState: "synced",
  },
  {
    id: "snap-auto-1",
    projectId: "p1",
    projectName: "VibeHub",
    label: "Automatic snapshot #119",
    description: null,
    tags: ["auto"],
    createdAt: "2026-08-22T08:20:00.000Z",
    fileCount: 838,
    totalBytes: 43_820_221,
    storeLabel: "VibeVersion Archive · external",
    storeState: "available",
    hooksEnabled: true,
    remoteState: "local_only",
  },
  {
    id: "snap-offline",
    projectId: "p2",
    projectName: "VibeHub · Git",
    label: "Remote baseline",
    description: null,
    tags: ["remote"],
    createdAt: "2026-08-20T12:00:00.000Z",
    fileCount: 801,
    totalBytes: 41_001_920,
    storeLabel: "Configured snapshot storage",
    storeState: "offline",
    hooksEnabled: false,
    remoteState: "offline",
  },
];

const initialHookStatus: Record<string, HookStatus> = {
  p1: {
    installed: true,
    enabled: true,
    files: [".git/hooks/pre-commit", ".v-cli/hooks.json"],
    controlledCommands: [
      { id: "vv.snapshot.pre-commit", label: "Create pre-commit snapshot" },
      { id: "vv.snapshot.post-merge", label: "Create post-merge snapshot" },
    ],
  },
  p2: {
    installed: false,
    enabled: false,
    files: [".git/hooks/pre-commit", ".v-cli/hooks.json"],
    controlledCommands: [],
  },
};

const initialProjects: IndexedProject[] = [
  {
    id: "p1",
    workspaceRootId: "ws-private",
    name: "VibeHub",
    path: "/Users/demo/Documents/_DevOps_/v-cli/VibeHub",
    kind: "vv",
    labels: ["desktop", "core"],
    favorite: true,
    hidden: false,
    status: "ready",
    manuallyConfigured: false,
    lastModifiedAt: "2026-08-22T09:42:00Z",
    lastIndexedAt: "2026-08-22T09:45:00Z",
  },
  {
    id: "p2",
    workspaceRootId: "ws-llm",
    name: "VibeHub",
    path: "/Users/demo/Documents/_GitOps_llm_/v-cli/VibeHub",
    kind: "git_and_vv",
    labels: ["public"],
    favorite: true,
    hidden: false,
    status: "ready",
    manuallyConfigured: false,
    lastModifiedAt: "2026-08-22T09:20:00Z",
    lastIndexedAt: "2026-08-22T09:45:00Z",
  },
  {
    id: "p3",
    workspaceRootId: "ws-next",
    name: "VibeRemote-cross-platform-example-with-a-very-long-project-name",
    path: "/Users/demo/Documents/_GitOps_next_/v-cli/VibeRemote-cross-platform-example-with-a-very-long-project-name",
    kind: "git",
    labels: ["remote", "Unicode-test-project"],
    favorite: false,
    hidden: false,
    status: "offline",
    manuallyConfigured: false,
    lastModifiedAt: "2026-08-21T18:20:00Z",
    lastIndexedAt: "2026-08-22T09:40:00Z",
  },
  {
    id: "p4",
    workspaceRootId: "ws-private",
    name: "Legacy CLI",
    path: "/Users/demo/Documents/_DevOps_/legacy/moved-cli",
    kind: "plain",
    labels: ["legacy"],
    favorite: false,
    hidden: false,
    status: "missing",
    manuallyConfigured: false,
    lastModifiedAt: null,
    lastIndexedAt: "2026-08-20T08:00:00Z",
  },
];

let tools = structuredClone(initialTools);
let tasks = structuredClone(initialTasks);
let confirmations = structuredClone(initialConfirmations);
let executions: ToolExecution[] = [];
let workspaces = structuredClone(initialWorkspaces);
let projects = structuredClone(initialProjects);
let syncProfiles: SyncProfile[] = [
  {
    id: "profile-default",
    name: "Safe default",
    includeRules: [],
    excludeRules: ["node_modules/**", "dist/**", "target/**"],
    sensitiveRules: [
      ".env",
      ".env.*",
      "*.pem",
      "*.key",
      "id_rsa",
      "id_ed25519",
    ],
    requiredRules: [],
    preservedRules: [],
    forbiddenRules: [],
    deletePolicy: "never",
    symlinkPolicy: "skip",
    lineEndingPolicy: "preserve",
    permissionPolicy: "preserve",
    preHooks: [],
    postHooks: [],
    version: 1,
    createdAt: now,
    updatedAt: now,
  },
];
let projectPairs: ProjectPair[] = [];
const mockIdentities: GitIdentity[] = [
  {
    id: "id-llm",
    name: "GitHub · llm",
    provider: "GitHub",
    host: "github.com",
    username: "llm-labs",
    email: "133128126+LLMist@users.noreply.github.com",
    authMethod: "https_helper",
    credentialReference: null,
    sshHostAlias: null,
    commitAuthorName: "llmist",
    commitAuthorEmail: "133128126+LLMist@users.noreply.github.com",
    signingMethod: "none",
    signingKeyReference: null,
    createdAt: now,
    updatedAt: now,
  },
];
let activeScan: import("./types").WorkspaceScan | null = null;
let snapshotDetails = structuredClone(initialSnapshots);
let hookStatuses = structuredClone(initialHookStatus);
let restoreExecutions: RestoreExecution[] = [];
let restorePlanVersions = new Map<string, string>();
let activeSearch: UnifiedSearchPage | null = null;

function validateWorkspace(input: WorkspaceRootInput, editingId?: string) {
  if (
    !input.name.trim() ||
    !input.path.trim() ||
    input.scanDepth < 1 ||
    input.scanDepth > 12
  )
    return failure<never>("INVALID_ARGUMENT", "Workspace fields are invalid");
  if (!input.path.startsWith("/"))
    return failure<never>(
      "PATH_INVALID",
      "Only an absolute approved path can be selected",
    );
  if (input.path.includes(".."))
    return failure<never>(
      "SECURITY_BLOCKED",
      "Path traversal is outside the approved boundary",
    );
  if (
    workspaces.some((item) => item.id !== editingId && item.path === input.path)
  )
    return failure<never>("CONFLICT", "Workspace path is already registered");
  return null;
}

function success<T>(data: T): ApiResult<T> {
  return { ok: true, data, warnings: [], requestId: `mock-${Date.now()}` };
}

function failure<T>(code: string, message: string): ApiResult<T> {
  return {
    ok: false,
    error: { code, message, retryable: false },
    warnings: [],
    requestId: `mock-${Date.now()}`,
  };
}

async function pause() {
  await new Promise((resolve) => setTimeout(resolve, 15));
}

export const mockIpc: IpcApi = {
  relay: {
    read: async () =>
      failure("PROTOCOL_MISMATCH", "Relay desktop reads require Tauri"),
    handoff: async () =>
      failure("PROTOCOL_MISMATCH", "Reviewed handoff requires Tauri"),
    author: async () =>
      failure("PROTOCOL_MISMATCH", "Reviewed authors require Tauri"),
    route: async () =>
      failure("PROTOCOL_MISMATCH", "Reviewed routes require Tauri"),
    accountRemoval: async () =>
      failure("PROTOCOL_MISMATCH", "Reviewed account removal requires Tauri"),
    accountSave: async () =>
      failure("PROTOCOL_MISMATCH", "Reviewed account saves require Tauri"),
  },
  acf: {
    status: async () =>
      failure(
        "DEPENDENCY_MISSING",
        "ACF inspection requires the desktop backend.",
      ),
    explain: async () =>
      failure(
        "DEPENDENCY_MISSING",
        "ACF inspection requires the desktop backend.",
      ),
  },
  proposals: {
    draft: async () =>
      success({
        kind: "clarify",
        message: "Offline proposals require the desktop backend.",
      }),
  },
  localTools: {
    list: async () =>
      success({ supported: false, directory: "", issues: [], tools: [] }),
    enable: async () =>
      failure(
        "SECURITY_BLOCKED",
        "Local CLI requires the Linux desktop backend",
      ),
    disable: async () =>
      failure(
        "SECURITY_BLOCKED",
        "Local CLI requires the Linux desktop backend",
      ),
    pickAndRun: async () =>
      failure(
        "SECURITY_BLOCKED",
        "Local CLI requires the Linux desktop backend",
      ),
  },
  workbench: {
    prepareRelayExclude: async () =>
      failure("PROTOCOL_MISMATCH", "Relay exclusion requires Tauri"),
    prepareVrExclude: async () =>
      failure(
        "PROTOCOL_MISMATCH",
        "VR profile editing requires the desktop backend",
      ),
    discardVrExclude: async () => success(false),
    applyVrExclude: async () =>
      failure(
        "PROTOCOL_MISMATCH",
        "VR profile editing requires the desktop backend",
      ),
    listVrProfiles: async () =>
      failure("PROTOCOL_MISMATCH", "VR profiles require the desktop backend"),
    previewVrExclude: async () =>
      failure(
        "PROTOCOL_MISMATCH",
        "VR rule preview requires the desktop backend",
      ),
    read: async () =>
      failure(
        "PROTOCOL_MISMATCH",
        "VR pair listing requires the desktop backend",
      ),
  },
  safetySnapshots: {
    async verify() {
      return failure(
        "SECURITY_BLOCKED",
        "Snapshot verification requires the desktop backend.",
      );
    },
    async create() {
      return failure(
        "SECURITY_BLOCKED",
        "Safety snapshots require the desktop backend.",
      );
    },
    async list() {
      return success([]);
    },
    async cancel() {
      return success(false);
    },
  },
  syncRecovery: {
    async list() {
      return success([]);
    }, // Browser fixture; no filesystem inspection.
    async review() {
      return failure(
        "SECURITY_BLOCKED",
        "Recovery hashing requires the desktop backend.",
      );
    },
    async cancel() {
      return success(false);
    },
  },
  tools: {
    async list() {
      await pause();
      return success(structuredClone(tools));
    },
    async refresh(toolId) {
      await pause();
      const tool = tools.find((item) => item.id === toolId);
      if (!tool) return failure("NOT_FOUND", "Tool was not registered");
      tool.checkedAt = new Date().toISOString();
      if (tool.id === "vv" && tool.health === "missing") {
        Object.assign(tool, {
          path: "<VIBE_HOME>/bin/vv",
          version: "1.0.0",
          protocolVersion: "1.0",
          health: "healthy" as const,
          capabilities: ["version", "capabilities", "snapshot.list"],
          error: undefined,
        });
      } else if (tool.id === "vr" && tool.health === "incompatible") {
        Object.assign(tool, {
          version: "1.0.0",
          protocolVersion: "1.0",
          health: "healthy" as const,
          capabilities: ["version", "capabilities", "doctor"],
          error: undefined,
        });
      }
      return success(structuredClone(tool));
    },
    async execute(request) {
      await pause();
      const invalid = validateExecution(request);
      if (invalid)
        return failure(
          invalid,
          "Command request rejected by backend validation",
        );
      const tool = tools.find((item) => item.id === request.toolId)!;
      const command = tool.commands!.find(
        (item) => item.name === request.command,
      )!;
      const timestamp = new Date().toISOString();
      const execution: ToolExecution = {
        id: `execution-${Date.now()}`,
        taskId: `task-${Date.now()}`,
        requestId: `req-${Date.now()}`,
        toolId: request.toolId,
        command: request.command,
        arguments: Object.fromEntries(
          command.arguments.map((field) => [
            field.id,
            field.sensitive && request.arguments[field.id]
              ? "[REDACTED]"
              : request.arguments[field.id],
          ]),
        ),
        dryRun: request.dryRun,
        status: "succeeded",
        progress: 100,
        events: [
          {
            timestamp,
            type: "started",
            level: "info",
            message: "Structured command accepted",
            progress: 0,
          },
          {
            timestamp,
            type: "progress",
            level: "info",
            message: "Adapter progress event",
            progress: 45,
          },
          {
            timestamp,
            type: "warning",
            level: "warning",
            message: "Preview data only",
            progress: 70,
          },
          {
            timestamp,
            type: "completed",
            level: "info",
            message: "Protocol result ok=true",
            progress: 100,
          },
        ],
        startedAt: timestamp,
        finishedAt: timestamp,
      };
      executions.unshift(execution);
      tasks.unshift({
        id: execution.taskId,
        title: `${tool.name} ${command.title}`,
        toolId: tool.id,
        status: "succeeded",
        progress: 100,
        startedAt: timestamp,
        finishedAt: timestamp,
        logs: execution.events.map((event, index) => ({
          id: `${execution.taskId}-${index}`,
          timestamp,
          level: event.level,
          message: event.message,
          redacted: false,
        })),
      });
      return success(structuredClone(execution));
    },
    async history(toolId) {
      await pause();
      return success(
        structuredClone(
          toolId
            ? executions.filter((item) => item.toolId === toolId)
            : executions,
        ),
      );
    },
    async retry(executionId) {
      await pause();
      const previous = executions.find((item) => item.id === executionId);
      if (!previous) return failure("NOT_FOUND", "Execution was not found");
      return mockIpc.tools.execute({
        toolId: previous.toolId,
        command: previous.command,
        arguments: previous.arguments,
        dryRun: previous.dryRun,
        riskConfirmed: true,
        timeoutMs: 30_000,
      });
    },
  },
  tasks: {
    async list() {
      await pause();
      return success(structuredClone(tasks));
    },
    async listAudit(query = {}) {
      await pause();
      const entries = tasks
        .flatMap((task) =>
          (task.audit ?? []).map((entry) => ({
            id: entry.id,
            taskId: task.id,
            eventType: entry.action,
            summary: `${entry.action} · ${entry.outcome}`,
            details: { actor: entry.actor, outcome: entry.outcome },
            createdAt: entry.timestamp,
          })),
        )
        .filter((entry) => !query.taskId || entry.taskId === query.taskId)
        .sort((left, right) => right.createdAt.localeCompare(left.createdAt));
      return success({
        entries: structuredClone(entries.slice(0, query.limit ?? 200)),
        total: entries.length,
      });
    },
    async cancel(taskId) {
      await pause();
      const task = tasks.find((item) => item.id === taskId);
      if (!task) return failure("NOT_FOUND", "Task was not found");
      if (
        task.status !== "running" &&
        task.status !== "queued" &&
        task.status !== "waiting_confirmation"
      ) {
        return failure(
          "INVALID_ARGUMENT",
          "Task cannot be cancelled in its current state",
        );
      }
      task.status = "cancelled";
      task.finishedAt = new Date().toISOString();
      task.error = { code: "PROCESS_CANCELLED", message: "Cancelled by user" };
      task.logs.push({
        id: `log-${Date.now()}`,
        timestamp: task.finishedAt,
        level: "warning",
        message: "Cancellation acknowledged",
        redacted: false,
      });
      return success(structuredClone(task));
    },
    async retry(taskId) {
      await pause();
      const previous = tasks.find((item) => item.id === taskId);
      if (!previous) return failure("NOT_FOUND", "Task was not found");
      if (previous.status !== "failed" && previous.status !== "cancelled")
        return failure("CONFLICT", "Only failed or cancelled tasks can retry");
      const timestamp = new Date().toISOString();
      const retried: TaskInfo = {
        ...structuredClone(previous),
        id: `retry-${Date.now()}`,
        title: `Retry: ${previous.title}`,
        status: "queued",
        progress: 0,
        startedAt: null,
        finishedAt: null,
        error: undefined,
        logs: [],
        logsTruncated: false,
        retrySuggestion: null,
        audit: [
          ...(previous.audit ?? []),
          {
            id: `audit-retry-${Date.now()}`,
            timestamp,
            action: `task.retry:${previous.id}`,
            actor: "user",
            outcome: "accepted",
          },
        ],
      };
      tasks.unshift(retried);
      return success(structuredClone(retried));
    },
  },
  confirmations: {
    async get(id) {
      await pause();
      const confirmation = confirmations.find((item) => item.id === id);
      return confirmation
        ? success(structuredClone(confirmation))
        : failure("NOT_FOUND", "Confirmation was not found");
    },
    async confirm(input) {
      await pause();
      const confirmation = confirmations.find((item) => item.id === input.id);
      if (!confirmation)
        return failure("NOT_FOUND", "Confirmation was not found");
      if (
        input.planHash !== confirmation.planHash ||
        input.confirmationToken !== confirmation.confirmationToken
      )
        return failure(
          "CONFLICT",
          "Confirmation token is stale or does not match the plan hash",
        );
      const task = tasks.find((item) => item.id === confirmation.taskId);
      if (!task || task.status !== "waiting_confirmation")
        return failure("CONFLICT", "Confirmation task is no longer waiting");
      const timestamp = new Date().toISOString();
      const auditId = `audit-confirm-${Date.now()}`;
      task.status = "queued";
      task.audit = [
        ...(task.audit ?? []),
        {
          id: auditId,
          timestamp,
          action: `confirmation.accepted:${confirmation.planHash}`,
          actor: "user",
          outcome: "accepted",
        },
      ];
      confirmations = confirmations.filter((item) => item.id !== input.id);
      return success({ task: structuredClone(task), auditId });
    },
  },
  settings: {
    async get(): Promise<ApiResult<AppSettings>> {
      await pause();
      return success({
        vibeHome: "~/.v-cli",
        allowedToolPaths: ["<VIBE_HOME>/bin", "<SYSTEM_PATH>"],
      });
    },
  },
  workspaces: {
    async list() {
      await pause();
      return success(structuredClone(workspaces));
    },
    async preview(input, id) {
      await pause();
      const invalid = validateWorkspace(input, id);
      if (invalid) return invalid;
      const affected = id
        ? projects.filter((item) => item.workspaceRootId === id)
        : [];
      return success({
        summary: id
          ? `Updating this root can re-index ${affected.length} projects.`
          : "The selected directory will be scanned within the approved boundary.",
        affectedProjects: affected.length,
        paths: [input.path],
      });
    },
    async create(input) {
      await pause();
      const invalid = validateWorkspace(input);
      if (invalid) return invalid;
      const root = { ...input, id: `ws-${Date.now()}`, lastScannedAt: null };
      workspaces.push(root);
      return success(structuredClone(root));
    },
    async update(id, input) {
      await pause();
      const invalid = validateWorkspace(input, id);
      if (invalid) return invalid;
      const index = workspaces.findIndex((item) => item.id === id);
      if (index < 0)
        return failure("NOT_FOUND", "Workspace root was not found");
      workspaces[index] = { ...workspaces[index], ...input };
      return success(structuredClone(workspaces[index]));
    },
    async remove(id) {
      await pause();
      const root = workspaces.find((item) => item.id === id);
      if (!root) return failure("NOT_FOUND", "Workspace root was not found");
      const affected = projects.filter((item) => item.workspaceRootId === id);
      workspaces = workspaces.filter((item) => item.id !== id);
      projects = projects.map((item) =>
        item.workspaceRootId === id
          ? { ...item, status: "missing" as const }
          : item,
      );
      return success({
        summary: "The root registration was removed; files were not deleted.",
        affectedProjects: affected.length,
        paths: [root.path],
      });
    },
    async scan(id) {
      await pause();
      if (!workspaces.some((item) => item.id === id))
        return failure("NOT_FOUND", "Workspace root was not found");
      activeScan = {
        taskId: `scan-${Date.now()}`,
        workspaceRootId: id,
        status: "running",
        progress: 36,
        discovered: 18,
        indexed: 11,
        skipped: 2,
        warnings: [
          {
            code: "SCAN_PERMISSION_SKIPPED",
            message: "One nested directory could not be read.",
          },
        ],
      };
      return success(structuredClone(activeScan));
    },
    async cancelScan(taskId) {
      await pause();
      if (!activeScan || activeScan.taskId !== taskId)
        return failure("NOT_FOUND", "Scan task was not found");
      activeScan.status = "cancelled";
      return success(structuredClone(activeScan));
    },
  },
  projects: {
    async list(query) {
      await pause();
      let rows = projects.filter((item) => {
        const text =
          `${item.name} ${item.path} ${item.labels.join(" ")}`.toLowerCase();
        return (
          (!query.search || text.includes(query.search.toLowerCase())) &&
          (!query.workspaceRootId ||
            item.workspaceRootId === query.workspaceRootId) &&
          (!query.kind || item.kind === query.kind) &&
          (!query.label || item.labels.includes(query.label)) &&
          (query.favorite === undefined || item.favorite === query.favorite) &&
          item.hidden === (query.hidden ?? false) &&
          (!query.status || item.status === query.status)
        );
      });
      const descending = query.descending ?? false;
      rows = rows.sort((a, b) => {
        const comparison =
          query.sort === "last_modified"
            ? (a.lastModifiedAt ?? "").localeCompare(b.lastModifiedAt ?? "")
            : a.name.localeCompare(b.name, undefined, {
                sensitivity: "base",
                numeric: true,
              });
        if (comparison !== 0) return descending ? -comparison : comparison;
        return a.id.localeCompare(b.id);
      });
      const start = (query.page - 1) * query.pageSize;
      return success({
        items: structuredClone(rows.slice(start, start + query.pageSize)),
        page: query.page,
        pageSize: query.pageSize,
        total: rows.length,
      });
    },
    async get(id) {
      await pause();
      const item = projects.find((row) => row.id === id);
      return item
        ? success(structuredClone(item))
        : failure("NOT_FOUND", "Project was not found");
    },
    async setFavorite(id, favorite) {
      await pause();
      const item = projects.find((row) => row.id === id);
      if (!item) return failure("NOT_FOUND", "Project was not found");
      item.favorite = favorite;
      return success(structuredClone(item));
    },
    async update(id, input) {
      await pause();
      const item = projects.find((row) => row.id === id);
      const root = workspaces.find((row) => row.id === input.workspaceRootId);
      if (!item || !root)
        return failure("NOT_FOUND", "Project or workspace was not found");
      if (
        item.workspaceRootId !== input.workspaceRootId ||
        !input.path.startsWith(`${root.path}/`)
      )
        return failure(
          "SECURITY_BLOCKED",
          "Select a child folder inside the chosen Workspace root",
        );
      item.name = input.name.trim();
      item.path = input.path;
      item.status = "ready";
      item.manuallyConfigured = true;
      return success(structuredClone(item));
    },
    async add(input) {
      await pause();
      const root = workspaces.find((row) => row.id === input.workspaceRootId);
      if (!root || !input.path.startsWith(`${root.path}/`))
        return failure(
          "SECURITY_BLOCKED",
          "Select a child folder inside the chosen Workspace root",
        );
      const item: IndexedProject = {
        id: `manual-${Date.now()}`,
        workspaceRootId: input.workspaceRootId,
        name: input.name.trim(),
        path: input.path,
        kind: "plain",
        labels: [],
        favorite: false,
        hidden: false,
        status: "ready",
        manuallyConfigured: true,
        lastModifiedAt: null,
        lastIndexedAt: new Date().toISOString(),
      };
      projects.push(item);
      return success(structuredClone(item));
    },
    async hide(id) {
      await pause();
      const item = projects.find((row) => row.id === id);
      if (!item) return failure("NOT_FOUND", "Project was not found");
      item.hidden = true;
      return success(structuredClone(item));
    },
    async restore(id) {
      await pause();
      const item = projects.find((row) => row.id === id);
      if (!item) return failure("NOT_FOUND", "Project was not found");
      item.hidden = false;
      return success(structuredClone(item));
    },
    async relocate(id, workspaceRootId) {
      await pause();
      const item = projects.find((row) => row.id === id);
      if (!item || !workspaces.some((root) => root.id === workspaceRootId))
        return failure("NOT_FOUND", "Project or workspace was not found");
      item.workspaceRootId = workspaceRootId;
      item.status = "ready";
      return success(structuredClone(item));
    },
    async initialize(id, target) {
      await pause();
      const item = projects.find((row) => row.id === id);
      if (!item) return failure("NOT_FOUND", "Project was not found");
      const hasGit = item.kind === "git" || item.kind === "git_and_vv";
      const hasVibeVersion = item.kind === "vv" || item.kind === "git_and_vv";
      if (
        (target === "git" && hasGit) ||
        (target === "vibeversion" && hasVibeVersion)
      )
        return failure("CONFLICT", "Project is already initialized");
      item.kind =
        target === "git"
          ? hasVibeVersion
            ? "git_and_vv"
            : "git"
          : hasGit
            ? "git_and_vv"
            : "vv";
      item.lastIndexedAt = new Date().toISOString();
      return success(structuredClone(item));
    },
  },
  pairs: {
    listIdentities: async () => success(structuredClone(mockIdentities)),
    createIdentity: async (input) => {
      const identity = {
        ...input,
        id: `identity-${Date.now()}`,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      };
      mockIdentities.push(identity);
      return success(structuredClone(identity));
    },
    updateIdentity: async (id, input) => {
      const index = mockIdentities.findIndex((item) => item.id === id);
      if (index < 0) return failure("NOT_FOUND", "Git identity was not found");
      mockIdentities[index] = {
        ...mockIdentities[index],
        ...input,
        updatedAt: new Date().toISOString(),
      };
      return success(structuredClone(mockIdentities[index]));
    },
    removeIdentity: async (id) => {
      const index = mockIdentities.findIndex((item) => item.id === id);
      if (index < 0) return success(false);
      mockIdentities.splice(index, 1);
      return success(true);
    },
    authorizeGitHub: async () =>
      success({
        login: "LLMist",
        host: "github.com",
        authMethod: "https_helper",
        helper: "gh",
        message: "Browser authorization completed.",
      }),
    list: async () => success(structuredClone(projectPairs)),
    create: async (input) => {
      if (!input.name.trim() || input.privateProjectId === input.gitProjectId)
        return failure("INVALID_ARGUMENT", "Pair fields are invalid");
      if (
        projectPairs.some(
          (pair) =>
            pair.privateProjectId === input.privateProjectId &&
            pair.gitProjectId === input.gitProjectId,
        )
      )
        return failure("CONFLICT", "This project pair already exists");
      const pair: ProjectPair = {
        ...input,
        sourceSubpath: input.sourceSubpath?.trim() || null,
        id: `pair-${Date.now()}`,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      };
      projectPairs = [...projectPairs, pair];
      return success(structuredClone(pair));
    },
    update: async (id, input) => {
      const current = projectPairs.find((pair) => pair.id === id);
      if (!current) return failure("NOT_FOUND", "Project pair was not found");
      const pair = {
        ...current,
        ...input,
        sourceSubpath: input.sourceSubpath?.trim() || null,
        updatedAt: new Date().toISOString(),
      };
      projectPairs = projectPairs.map((item) => (item.id === id ? pair : item));
      return success(structuredClone(pair));
    },
    previewRemove: async (id) => {
      const pair = projectPairs.find((item) => item.id === id);
      if (!pair) return failure("NOT_FOUND", "Project pair was not found");
      return success({
        pairId: pair.id,
        pairName: pair.name,
        privateProjectId: pair.privateProjectId,
        gitProjectId: pair.gitProjectId,
        syncProfileId: pair.syncProfileId,
      });
    },
    remove: async (id) => {
      const found = projectPairs.some((item) => item.id === id);
      projectPairs = projectPairs.filter((item) => item.id !== id);
      return found
        ? success(true)
        : failure("NOT_FOUND", "Project pair was not found");
    },
    createPlan: async (pairId) => {
      const pair = projectPairs.find((item) => item.id === pairId);
      const source = projects.find(
        (item) => item.id === pair?.privateProjectId,
      );
      const target = projects.find((item) => item.id === pair?.gitProjectId);
      if (!pair || !source || !target)
        return failure("NOT_FOUND", "Project pair was not found");
      const plan: SyncPlan = {
        deletePolicy: "never",
        items: [],
        stats: {
          added: 0,
          modified: 0,
          deleted: 0,
          ignored: 0,
          sensitive: 0,
          conflict: 0,
          unchanged: 0,
        },
        warnings: [
          {
            code: "mock_plan",
            message: "Mock mode does not scan the local filesystem.",
          },
        ],
        binding: {
          pairId: pair.id,
          sourceRoot: pair.sourceSubpath
            ? `${source.path}/${pair.sourceSubpath}`
            : source.path,
          targetRoot: target.path,
          profileId: pair.syncProfileId,
          gitIdentityId: pair.defaultGitIdentityId,
          sourceVersionHash: "mock-source",
          targetVersionHash: "mock-target",
          profileVersionHash: "mock-profile",
          identityVersionHash: "mock-identity",
          createdAt: new Date().toISOString(),
          expiresAt: new Date(Date.now() + 900000).toISOString(),
          planToken: `mock-${Date.now()}`,
        },
      };
      return success(plan);
    },
    createProjectPlans: async (privateProjectId) => {
      const related = projectPairs.filter(
        (pair) => pair.privateProjectId === privateProjectId,
      );
      if (!related.length)
        return failure("NOT_FOUND", "No project pairs were found");
      const targets = [];
      for (const pair of related) {
        const result = await mockIpc.pairs.createPlan(pair.id);
        targets.push(
          result.ok
            ? {
                pairId: pair.id,
                targetRoot: result.data.binding?.targetRoot ?? "",
                gitIdentityId: pair.defaultGitIdentityId,
                plan: result.data,
              }
            : {
                pairId: pair.id,
                targetRoot: "",
                gitIdentityId: pair.defaultGitIdentityId,
                error: result.error,
              },
        );
      }
      const plan: OneToManyPlan = {
        sourceRoot: targets[0]?.plan?.binding?.sourceRoot ?? "",
        targets,
        ready: targets.filter((target) => target.plan).length,
        blocked: targets.filter((target) => target.error).length,
        totalAdded: 0,
        totalModified: 0,
        totalDeleted: 0,
        totalSensitive: 0,
        totalConflicts: 0,
      };
      return success(plan);
    },
    listWorkflowCommands: async () =>
      success<WorkflowCommandSpec[]>([
        {
          id: "vibegui.validate.required-entries",
          label: "Validate required entries",
          kind: "validation",
          riskLevel: "low",
          writesTarget: false,
          declaredOutputs: [],
          description: "Validate required source entries.",
        },
        {
          id: "vibegui.validate.public-boundary",
          label: "Validate public boundary",
          kind: "validation",
          riskLevel: "high",
          writesTarget: false,
          declaredOutputs: [],
          description: "Block forbidden public-boundary content.",
        },
        {
          id: "vibegui.transform.package-manifest",
          label: "Generate package manifest",
          kind: "transform",
          riskLevel: "high",
          writesTarget: true,
          declaredOutputs: ["package.json"],
          description: "Generate a controlled package manifest.",
        },
        {
          id: "vibegui.transform.vercel-config",
          label: "Generate Vercel configuration",
          kind: "transform",
          riskLevel: "high",
          writesTarget: true,
          declaredOutputs: ["vercel.json"],
          description: "Generate controlled deployment configuration.",
        },
        {
          id: "vibegui.transform.lockfile",
          label: "Refresh lockfile",
          kind: "transform",
          riskLevel: "high",
          writesTarget: true,
          declaredOutputs: ["pnpm-lock.yaml"],
          description: "Refresh the lockfile with a controlled adapter.",
        },
      ]),
    createWorkflowPlan: async (pairId) => {
      const pair = projectPairs.find((item) => item.id === pairId);
      const profile = syncProfiles.find(
        (item) => item.id === pair?.syncProfileId,
      );
      const source = projects.find(
        (item) => item.id === pair?.privateProjectId,
      );
      const target = projects.find((item) => item.id === pair?.gitProjectId);
      if (!pair || !profile || !source || !target)
        return failure("NOT_FOUND", "Workflow pair was not found");
      const registry = await mockIpc.pairs.listWorkflowCommands();
      if (!registry.ok) return registry;
      const ids = [...profile.preHooks, ...profile.postHooks];
      const steps = ids.map((id, index) => ({
        order: index + 1,
        phase:
          index < profile.preHooks.length
            ? ("pre_sync" as const)
            : ("post_sync" as const),
        command: registry.data.find((command) => command.id === id)!,
      }));
      const plan: TransformWorkflowPlan = {
        pairId,
        profileId: profile.id,
        profileVersion: profile.version,
        sourceRoot: pair.sourceSubpath
          ? `${source.path}/${pair.sourceSubpath}`
          : source.path,
        targetRoot: target.path,
        steps,
        writesTarget: steps.some((step) => step.command.writesTarget),
        requiresConfirmation: steps.some((step) => step.command.writesTarget),
        planToken: `workflow-${pairId}-${profile.version}`,
      };
      return success(plan);
    },
    issueWorkflowConfirmation: async (plan) =>
      success({
        token: `confirm-${plan.planToken}`,
        taskId: `workflow:${plan.pairId}`,
        impactSummary: `Run ${plan.steps.length} steps`,
        expiresAtMs: Date.now() + 300000,
      }),
    executeWorkflow: async ({ plan, confirmationToken }) =>
      confirmationToken || !plan.requiresConfirmation
        ? success({
            planToken: plan.planToken,
            steps: plan.steps.map((step) => ({
              commandId: step.command.id,
              status: "succeeded",
              outputHashes: {},
            })),
            rollbackPerformed: false,
          })
        : failure("SECURITY_BLOCKED", "Workflow confirmation is required"),
    createBidirectionalPlan: async (pairId) =>
      success({
        pairId,
        planToken: `advanced-${pairId}`,
        items: [],
        renames: [],
        warnings: [],
        conflicts: 0,
        deleteChanges: 0,
        inboundBlocked: 0,
      }),
    resolveBidirectionalPlan: async (planToken) =>
      success({
        sourcePlanToken: planToken,
        resolutionToken: `resolution-${planToken}`,
        resolutions: [],
      }),
    issueAdvancedConfirmation: async (planToken) =>
      success({
        token: `confirm-${planToken}`,
        taskId: `advanced:${planToken}`,
        impactSummary: "Apply bidirectional sync",
        expiresAtMs: Date.now() + 300000,
      }),
    applyBidirectional: async ({ plan, resolution }) =>
      success({
        planToken: plan.planToken,
        resolutionToken: resolution.resolutionToken,
        copiedToPrivate: 0,
        copiedToGit: 0,
        deletedFromPrivate: 0,
        deletedFromGit: 0,
        skipped: 0,
        rollbackPerformed: false,
        manifestVersion: 1,
      }),
  },
  automation: {
    list: async () => success([]),
    save: async (definition) => success(structuredClone(definition)),
    listRuns: async () => success([]),
    setEnabled: async (_definitionId, enabled) =>
      failure(
        "NOT_FOUND",
        `No mock automation definition to ${enabled ? "enable" : "pause"}`,
      ),
    runNow: async () =>
      failure("NOT_FOUND", "No mock automation definition to run"),
  },
  vibeRemote: {
    diagnoseLocalIdentity: async () =>
      failure(
        "PROTOCOL_MISMATCH",
        "VR identity diagnostics require the desktop backend",
      ),
    async core() {
      return failure(
        "PROTOCOL_MISMATCH",
        "VR Protocol 2 is not available in mock mode",
      );
    },
    async overview(pairId) {
      await pause();
      const pair = projectPairs.find((item) => item.id === pairId);
      if (!pair) return failure("NOT_FOUND", "Project pair was not found");
      return success({
        status: {
          repository: `<VIBE_HOME>/git-sync/${pair.name}`,
          project: pair.name,
          remotes: [],
          warnings: ["No snapshot remote configured in mock mode"],
          snapshots: [],
          lastPush: null,
        },
        doctor: {
          checks: [
            { id: "git", status: "ok", summary: "git available" },
            {
              id: "remote",
              status: "warning",
              summary: "no default snapshot remote",
            },
          ],
          warnings: ["No snapshot remote configured in mock mode"],
        },
      });
    },
    async previewSync(request) {
      await pause();
      const pair = projectPairs.find((item) => item.id === request.pairId);
      if (!pair) return failure("NOT_FOUND", "Project pair was not found");
      return success({
        privateRoot: "<PRIVATE_ROOT>/project",
        gitRoot: "<GIT_ROOT>/project",
        direction: request.direction,
        applied: false,
        copied: 0,
        deleted: 0,
        skipped: 0,
        conflicts: 0,
        items: [],
        warnings: request.allowSensitive
          ? ["Sensitive files are explicitly authorized for this preview"]
          : [],
      });
    },
  },
  gitAdvanced: {
    status: async () =>
      success({
        stagedPaths: ["README.md"],
        unstagedPaths: ["src/main.ts"],
        conflictPaths: [],
        currentBranch: "main",
      }),
    listRepositories: async () => success(["VibeHub"]),
    addRemote: async (_pairId, repositoryName, remoteName, url) =>
      success({
        name: `${repositoryName}::${remoteName}`,
        remoteName,
        repository: `/mock/git/repositories/${repositoryName}`,
        repositoryName,
        url,
        pushUrl: null,
        defaultBranch: "main",
        provider: {
          kind: "self_hosted",
          host: null,
          owner: null,
          repository: repositoryName,
          localPath: null,
        },
        identity: {
          id: "id-llm",
          name: "GitHub · LLMist",
          provider: "GitHub",
          host: "github.com",
          authMethod: "https_helper",
          commitAuthorName: "llmist",
          commitAuthorEmail: "133128126+LLMist@users.noreply.github.com",
        },
        isDefault: true,
      }),
    listRemotes: async () =>
      success([
        {
          name: "VibeHub::origin",
          remoteName: "origin",
          repository: "/mock/git/repositories/VibeHub",
          repositoryName: "VibeHub",
          url: "https://github.com/v-cli/VibeHub.git",
          pushUrl: null,
          defaultBranch: "main",
          provider: {
            kind: "github",
            host: "github.com",
            owner: "v-cli",
            repository: "VibeHub",
            localPath: null,
          },
          identity: {
            id: "id-llm",
            name: "GitHub · LLMist",
            provider: "GitHub",
            host: "github.com",
            authMethod: "https_helper",
            commitAuthorName: "llmist",
            commitAuthorEmail: "133128126+LLMist@users.noreply.github.com",
          },
          isDefault: true,
        },
      ]),
    previewNetwork: async (_pairId, remoteName, operation, branch) =>
      success({
        operation,
        repository: "/mock/git",
        remote: remoteName.split("::").at(-1) ?? remoteName,
        remoteUrl: "https://github.com/v-cli/VibeHub.git",
        branch: branch || "main",
        authIdentityId: "id-llm",
        authIdentityName: "GitHub · LLMist",
        authMethod: "https_helper",
        commitAuthorName: "llmist",
        commitAuthorEmail: "133128126+LLMist@users.noreply.github.com",
        aheadCommits: [],
        force: false,
        risk: operation === "push" ? "high" : "medium",
        commandPreview: `git ${operation} ${remoteName} ${branch || "main"}`,
        warnings: operation === "pull" ? ["Pull uses --ff-only."] : [],
        requiresConfirmation: operation !== "fetch",
      }),
    issueNetworkConfirmation: async (pairId, preview) =>
      success({
        token: `confirm-network-${Date.now()}`,
        taskId: `network:${pairId}`,
        impactSummary: `${preview.operation} ${preview.remote}/${preview.branch}`,
        expiresAtMs: Date.now() + 300000,
      }),
    applyNetwork: async (_pairId, preview) =>
      success({
        operation: preview.operation,
        remote: preview.remote,
        branch: preview.branch,
        output: "Completed",
        remoteHead: "b78dcc445c0081f84ba94cd52f4acdc3c09b2963",
        localHead:
          preview.operation === "fetch"
            ? null
            : "b78dcc445c0081f84ba94cd52f4acdc3c09b2963",
        workingTreeUpdated: preview.operation === "pull",
      }),
    previewCommit: async (
      _pairId,
      _remoteSelection,
      stagePaths,
      unstagePaths,
      message,
    ) =>
      success({
        repository: "/mock/git",
        stagePaths,
        unstagePaths,
        finalStagedPaths: stagePaths.length ? stagePaths : ["README.md"],
        message,
        identityId: "id-llm",
        identity: {
          authorName: "VibeHub Bot",
          authorEmail: "dev@example.invalid",
          signingMethod: "none",
          signingReferenceConfigured: false,
        },
        sensitiveFindings: [],
        commandPreview: "git commit -m [message]",
        planHash: `commit-${Date.now()}`,
        requiresConfirmation: true,
      }),
    issueCommitConfirmation: async (_pairId, planHash) =>
      success({
        token: `confirm-${planHash}`,
        taskId: `git:${planHash}`,
        impactSummary: "Create local commit",
        expiresAtMs: Date.now() + 300000,
      }),
    applyCommit: async (_pairId, plan) =>
      success({
        oid: "0123456789abcdef",
        shortOid: "0123456",
        subject: plan.message,
      }),
    previewPublish: async (_pairId, remoteNames, mode) =>
      success({
        repository: "/mock/git",
        mode,
        remotes: remoteNames.map((remote) => ({
          remote,
          remoteUrl: `mock://${remote}`,
          branch: "main",
          authIdentityId: "id-llm",
          authIdentityName: "Mock identity",
          commandPreview: `git push ${remote} main`,
        })),
        planHash: `publish-${Date.now()}`,
        requiresConfirmation: true,
        warnings: [],
      }),
    issuePublishConfirmation: async (_pairId, planHash) =>
      success({
        token: `confirm-${planHash}`,
        taskId: `publish:${planHash}`,
        impactSummary: "Push reviewed remotes",
        expiresAtMs: Date.now() + 300000,
      }),
    applyPublish: async (_pairId, plan) =>
      success({
        outcomes: plan.remotes.map((remote) => ({
          remote: remote.remote,
          identityId: remote.authIdentityId,
          branch: remote.branch,
          status: "succeeded" as const,
        })),
        succeeded: plan.remotes.length,
        failed: 0,
        retryRemoteNames: [],
        partialFailure: false,
        rollbackAttempted: false,
      }),
  },
  syncProfiles: {
    list: async () => success(structuredClone(syncProfiles)),
    create: async (input) => {
      const profile: SyncProfile = {
        ...input,
        version: 1,
        id: `profile-${Date.now()}`,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      };
      syncProfiles = [...syncProfiles, profile];
      return success(structuredClone(profile));
    },
    update: async (id, input) => {
      const current = syncProfiles.find((item) => item.id === id);
      if (!current) return failure("NOT_FOUND", "Sync profile was not found");
      const profile: SyncProfile = {
        ...current,
        ...input,
        version: current.version + 1,
        updatedAt: new Date().toISOString(),
      };
      syncProfiles = syncProfiles.map((item) =>
        item.id === id ? profile : item,
      );
      return success(structuredClone(profile));
    },
    remove: async (id) => {
      if (projectPairs.some((pair) => pair.syncProfileId === id))
        return failure(
          "CONFLICT",
          "Sync profile is still used by a project pair",
        );
      const found = syncProfiles.some((item) => item.id === id);
      syncProfiles = syncProfiles.filter((item) => item.id !== id);
      return found
        ? success(true)
        : failure("NOT_FOUND", "Sync profile was not found");
    },
  },
  extensions: {
    async listPlugins() {
      await pause();
      return success(structuredClone(initialPlugins));
    },
    analyzeCommand: async () =>
      failure(
        "DEPENDENCY_MISSING",
        "Offline VC analysis requires the desktop backend.",
      ),
    async search(input) {
      await pause();
      if (!input.query.trim())
        return failure("INVALID_ARGUMENT", "Search query is required");
      if (input.includeRemote && !input.sources.includes("remote"))
        return failure(
          "INVALID_ARGUMENT",
          "Remote search source must be explicit",
        );
      const selected = new Set<SearchSourceType>(input.sources);
      const rows = initialSearchResults.filter((item) =>
        selected.has(item.sourceType),
      );
      const start = (input.page - 1) * input.pageSize;
      activeSearch = {
        taskId: `vs-search-${Date.now()}`,
        items: structuredClone(rows.slice(start, start + input.pageSize)),
        page: input.page,
        pageSize: input.pageSize,
        total: rows.length,
        status: "completed",
        privacyBoundary:
          "Private content and local indexes are not sent to remote providers; only query terms and explicitly public scopes are sent.",
      };
      return success(structuredClone(activeSearch));
    },
    async cancelSearch(taskId) {
      await pause();
      if (!activeSearch || activeSearch.taskId !== taskId)
        return failure("NOT_FOUND", "Search task was not found");
      activeSearch.status = "cancelled";
      return success(structuredClone(activeSearch));
    },
  },
  snapshots: {
    diagnose: async () => success({ state: "not_initialized" }),
    reviewSave: async () =>
      failure(
        "DEPENDENCY_MISSING",
        "Reviewed VV save requires the desktop backend",
      ),
    applySave: async () =>
      failure(
        "DEPENDENCY_MISSING",
        "Reviewed VV save requires the desktop backend",
      ),
    discardSave: async () => success(false),
    previewSave: async () =>
      failure(
        "DEPENDENCY_MISSING",
        "VV save preview requires the desktop backend",
      ),
    async list(query) {
      await pause();
      const rows: SnapshotRecord[] = snapshotDetails.filter((item) => {
        const text =
          `${item.label ?? ""} ${item.projectName} ${item.tags.join(" ")}`.toLowerCase();
        return (
          (!query.projectId || item.projectId === query.projectId) &&
          (!query.search || text.includes(query.search.toLowerCase())) &&
          (!query.tag || item.tags.includes(query.tag)) &&
          (!query.createdAfter || item.createdAt >= query.createdAfter) &&
          (!query.createdBefore ||
            item.createdAt <= `${query.createdBefore}T23:59:59.999Z`)
        );
      });
      return success(
        structuredClone(
          rows.sort((a, b) => b.createdAt.localeCompare(a.createdAt)),
        ),
      );
    },
    async get(projectId, snapshotId) {
      await pause();
      const item = snapshotDetails.find(
        (row) => row.projectId === projectId && row.id === snapshotId,
      );
      if (!item) return failure("NOT_FOUND", "Snapshot was not found");
      if (item.storeState === "offline")
        return failure("DEPENDENCY_MISSING", "Snapshot storage is offline");
      return success(structuredClone(item));
    },
    async previewRestore(projectId, snapshotId) {
      await pause();
      const item = snapshotDetails.find(
        (row) => row.projectId === projectId && row.id === snapshotId,
      );
      if (!item) return failure("NOT_FOUND", "Snapshot was not found");
      if (item.storeState !== "available")
        return failure("DEPENDENCY_MISSING", "Snapshot storage is unavailable");
      const token = `restore-plan-${Date.now()}`;
      const workspaceVersion = `workspace-${Date.now()}`;
      restorePlanVersions.set(token, workspaceVersion);
      const plan: RestorePlan = {
        planToken: token,
        snapshotId,
        projectId,
        snapshotVersion: `snapshot-${snapshotId}`,
        workspaceVersion,
        createdAt: new Date().toISOString(),
        expiresAt: new Date(Date.now() + 5 * 60_000).toISOString(),
        riskLevel: "critical",
        commandPreview: [
          "vv",
          "restore",
          "--snapshot",
          snapshotId,
          "--dry-run",
          "--json",
        ],
        files: [
          {
            relativePath: "src/app/router/router.tsx",
            action: "overwrite",
            unsaved: true,
            sensitive: false,
          },
          {
            relativePath: "docs/architecture.md",
            action: "create",
            unsaved: false,
            sensitive: false,
          },
          {
            relativePath: "public/app-icon.png",
            action: "delete",
            unsaved: false,
            sensitive: false,
          },
          {
            relativePath: ".env.production",
            action: "overwrite",
            unsaved: true,
            sensitive: true,
          },
        ],
        warnings: [
          {
            code: "UNSAVED_CHANGES",
            message: "Current workspace contains unsaved changes.",
          },
        ],
        confirmationText: `RESTORE ${snapshotId}`,
        supportsCancelUntil: "before_apply",
      };
      return success(plan);
    },
    async restore(input) {
      await pause();
      const expectedVersion = restorePlanVersions.get(input.planToken);
      if (!expectedVersion)
        return failure("CONFLICT", "Restore plan is stale or expired");
      const snapshotId = input.confirmationToken.replace(/^RESTORE /, "");
      if (
        input.confirmationToken !== `RESTORE ${snapshotId}` ||
        !snapshotDetails.some((item) => item.id === snapshotId)
      )
        return failure(
          "SECURITY_BLOCKED",
          "Confirmation token does not match the restore plan",
        );
      restorePlanVersions.delete(input.planToken);
      const now = new Date().toISOString();
      const execution: RestoreExecution = {
        taskId: `restore-${Date.now()}`,
        status: "succeeded",
        progress: 100,
        rollbackSnapshotId: input.createRollbackSnapshot
          ? `rollback-${Date.now()}`
          : null,
        verified: true,
        logs: [
          {
            timestamp: now,
            message: "Dry-run binding verified",
            redacted: false,
          },
          {
            timestamp: now,
            message: "Private path: <REDACTED_PATH>",
            redacted: true,
          },
          {
            timestamp: now,
            message: "Restore completed and file counts verified",
            redacted: false,
          },
        ],
      };
      restoreExecutions.unshift(execution);
      return success(structuredClone(execution));
    },
    async cancelRestore(taskId) {
      await pause();
      const item = restoreExecutions.find((row) => row.taskId === taskId);
      if (!item) return failure("NOT_FOUND", "Restore task was not found");
      if (item.status !== "running")
        return failure(
          "CONFLICT",
          "Restore has passed the safe cancellation point",
        );
      item.status = "cancelled";
      return success(structuredClone(item));
    },
    async hookStatus(projectId) {
      await pause();
      return success(
        structuredClone(
          hookStatuses[projectId] ?? {
            installed: false,
            enabled: false,
            files: [".git/hooks/pre-commit", ".v-cli/hooks.json"],
            controlledCommands: [],
          },
        ),
      );
    },
    async previewHook(projectId, action) {
      await pause();
      if (!projects.some((item) => item.id === projectId))
        return failure("NOT_FOUND", "Project was not found");
      const plan: HookPlan = {
        planToken: `hook-plan-${projectId}-${action}-${Date.now()}`,
        action,
        files: [".git/hooks/pre-commit", ".v-cli/hooks.json"],
        commands:
          action === "uninstall"
            ? ["vv hook uninstall --id snapshot-hooks"]
            : [`vv hook ${action} --id snapshot-hooks`],
        expiresAt: new Date(Date.now() + 5 * 60_000).toISOString(),
      };
      return success(plan);
    },
    async applyHook(projectId, planToken) {
      await pause();
      const action = (
        ["install", "uninstall", "enable", "disable"] as const
      ).find((value) => planToken.includes(`-${value}-`));
      if (!action)
        return failure("SECURITY_BLOCKED", "Unknown controlled hook plan");
      const old = hookStatuses[projectId] ?? {
        installed: false,
        enabled: false,
        files: [".git/hooks/pre-commit", ".v-cli/hooks.json"],
        controlledCommands: [],
      };
      hookStatuses[projectId] = {
        ...old,
        installed:
          action === "uninstall"
            ? false
            : action === "install"
              ? true
              : old.installed,
        enabled: action === "disable" || action === "uninstall" ? false : true,
        controlledCommands:
          action === "uninstall"
            ? []
            : [
                {
                  id: "vv.snapshot.pre-commit",
                  label: "Create pre-commit snapshot",
                },
              ],
      };
      return success(structuredClone(hookStatuses[projectId]));
    },
  },
};

function validateExecution(request: ToolExecutionRequest): string | null {
  const tool = tools.find((item) => item.id === request.toolId);
  if (!tool) return "NOT_FOUND";
  const command = tool.commands?.find((item) => item.name === request.command);
  if (!command) return "INVALID_ARGUMENT";
  if (tool.health !== "healthy" && (command.dangerous || !command.readOnly))
    return "SECURITY_BLOCKED";
  if (
    command.dangerous &&
    (!command.supportsDryRun || !request.dryRun || !request.riskConfirmed)
  )
    return "SECURITY_BLOCKED";
  const known = new Set(command.arguments.map((field) => field.id));
  if (Object.keys(request.arguments).some((key) => !known.has(key)))
    return "INVALID_ARGUMENT";
  if (
    command.arguments.some(
      (field) =>
        field.required &&
        (request.arguments[field.id] === "" ||
          request.arguments[field.id] === undefined),
    )
  )
    return "INVALID_ARGUMENT";
  return null;
}

export function resetMockIpc() {
  tools = structuredClone(initialTools);
  tasks = structuredClone(initialTasks);
  confirmations = structuredClone(initialConfirmations);
  executions = [];
  workspaces = structuredClone(initialWorkspaces);
  projects = structuredClone(initialProjects);
  syncProfiles = [
    {
      id: "profile-default",
      name: "Safe default",
      includeRules: [],
      excludeRules: ["node_modules/**", "dist/**", "target/**"],
      sensitiveRules: [
        ".env",
        ".env.*",
        "*.pem",
        "*.key",
        "id_rsa",
        "id_ed25519",
      ],
      requiredRules: [],
      preservedRules: [],
      forbiddenRules: [],
      deletePolicy: "never",
      symlinkPolicy: "skip",
      lineEndingPolicy: "preserve",
      permissionPolicy: "preserve",
      preHooks: [],
      postHooks: [],
      version: 1,
      createdAt: now,
      updatedAt: now,
    },
  ];
  projectPairs = [];
  sessionStorage.clear();
  activeScan = null;
  snapshotDetails = structuredClone(initialSnapshots);
  hookStatuses = structuredClone(initialHookStatus);
  restoreExecutions = [];
  restorePlanVersions = new Map();
  activeSearch = null;
}
