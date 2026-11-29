import type { ApiWarning, RiskLevel } from "../../types/contracts";

export type SnapshotStoreState = "available" | "offline" | "read_only";

export interface SnapshotRecord {
  id: string;
  projectId: string;
  projectName: string;
  label: string | null;
  description: string | null;
  tags: string[];
  createdAt: string;
  fileCount: number | null;
  totalBytes: number | null;
  storeLabel: string;
  storeState: SnapshotStoreState;
  hooksEnabled: boolean;
  remoteState: "synced" | "local_only" | "offline";
}

export interface SnapshotQuery {
  projectId?: string;
  search?: string;
  tag?: string;
  createdAfter?: string;
  createdBefore?: string;
}

export type SnapshotDetail = SnapshotRecord;

export interface RestoreImpactFile {
  relativePath: string;
  action: "create" | "overwrite" | "delete";
  unsaved: boolean;
  sensitive: boolean;
}

export interface RestorePlan {
  planToken: string;
  snapshotId: string;
  projectId: string;
  snapshotVersion: string;
  workspaceVersion: string;
  createdAt: string;
  expiresAt: string;
  riskLevel: RiskLevel;
  commandPreview: string[];
  files: RestoreImpactFile[];
  warnings: ApiWarning[];
  confirmationText: string;
  supportsCancelUntil: "before_apply";
}

export interface RestoreExecution {
  taskId: string;
  status: "running" | "succeeded" | "failed" | "cancelled";
  progress: number;
  rollbackSnapshotId: string | null;
  verified: boolean;
  logs: Array<{ timestamp: string; message: string; redacted: boolean }>;
}

export type HookAction = "install" | "uninstall" | "enable" | "disable";
export interface HookStatus {
  installed: boolean;
  enabled: boolean;
  files: string[];
  controlledCommands: Array<{ id: string; label: string }>;
}
export interface HookPlan {
  planToken: string;
  action: HookAction;
  files: string[];
  commands: string[];
  expiresAt: string;
}
