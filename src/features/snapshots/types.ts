import type { ApiWarning, RiskLevel } from "../../types/contracts";

export type SnapshotStoreState =
  | "available"
  | "missing"
  | "unavailable"
  | "invalid_reference"
  | "offline"
  | "read_only";

export type VvCatalogDiagnosis =
  | {
      state:
        | "not_initialized"
        | "store_missing"
        | "store_unavailable"
        | "index_missing"
        | "index_unavailable";
    }
  | { state: "configuration_error" | "index_invalid"; message: string }
  | {
      state: "ready";
      present: number;
      missing: number;
      unavailable: number;
      invalid_reference: number;
    };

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
  integrity?: "not_checked";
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

export interface ReviewedVvSave {
  preview: VvSavePreview;
  message: string;
  reviewedFiles: { path: string; bytes: number; executable: boolean }[];
  confirmationId: string;
}

export type VvSaveOutcome =
  | { state: "not_saved"; message: string }
  | { state: "saved"; archivePath: string }
  | {
      state: "partial";
      archivePath: string;
      stage: "index" | "VERSION";
      indexUpdated: boolean;
    }
  | { state: "uncertain"; archivePath: string | null };

export interface VvSavePreview {
  project: string;
  archiveDirectory: string;
  tag: string;
  indexState: "checked" | "missing";
  fileCount: number;
  totalUncompressedBytes: number;
  files: { path: string; bytes: number }[];
  omittedFiles: number;
  versionUpdate: {
    path: "VERSION";
    kind: "create" | "replace";
    includedInZip: boolean;
    after: "archive_and_index";
  };
  archiveCreated: false;
  hooksRun: false;
  cloudCopied: false;
  applySupported: false;
}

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
