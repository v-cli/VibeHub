export interface HandoffTarget {
  projectId: string;
  pairId: string;
}
export type HandoffRequest =
  | ({ kind: "state" | "prepare" | "read-final" } & HandoffTarget)
  | ({ kind: "confirm"; confirmationId: string } & HandoffTarget)
  | ({
      kind: "record-final";
      reviewId: string;
      untrackedReviewed: boolean;
    } & HandoffTarget)
  | { kind: "discard"; confirmationId: string };

export interface HandoffPending {
  planId: string;
  phase: "no-copy" | "read-back" | "unknown";
  copied: number;
}
export interface FileInfo {
  size: number;
  mode: number;
}
export interface HandoffIssue {
  path: string;
  reason: string;
}
export interface HandoffPlan {
  planId: string;
  privateRoot: string;
  gitRoot: string;
  branch: string | null;
  operations: { path: string; before: FileInfo | null; after: FileInfo }[];
  conflicts: HandoffIssue[];
  deferred: HandoffIssue[];
}
export interface HandoffPrepared {
  preview: HandoffPlan;
  confirmationId: string | null;
  pending: HandoffPending | null;
}
export interface HandoffDiff {
  reviewId: string | null;
  copied: number;
  planId: string;
  branch: string | null;
  unstaged: string[];
  untracked: string[];
  stagedOnly: number;
  hiddenChanges: number;
  patch: string | null;
  unavailable: string | null;
}
export interface HandoffRecorded {
  planId: string;
  copied: number;
  untracked: number;
  unstaged: number;
}
export type HandoffReadout =
  | { kind: "state"; data: HandoffPending | null }
  | { kind: "prepared"; data: HandoffPrepared }
  | { kind: "pending"; data: HandoffPending }
  | { kind: "rejected"; data: string }
  | { kind: "discarded"; data: boolean }
  | { kind: "final"; data: HandoffDiff }
  | { kind: "recorded"; data: HandoffRecorded };
