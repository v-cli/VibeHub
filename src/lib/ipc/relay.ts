import type { ApiResult } from "../../types/contracts";
import type {
  LocalGitIdentity,
  ToolId,
  ToolInfo,
  VrExcludePreview,
  VrWorkbenchPair,
} from "./types";

export interface RelayRequestMap {
  pairs: { projectId: string };
  pair: { projectId: string; pairId: string };
  "exclude-preview": { projectId: string; pairId: string; exclude: string };
  tools: Record<never, never>;
  accounts: Record<never, never>;
  account: { alias: string };
  "identity-coverage": Record<never, never>;
}
export interface RelayReadMap {
  pairs: { pairs: VrWorkbenchPair[]; unavailableRoots: number };
  pair: {
    worktree: ApiResult<{
      branch: string | null;
      clean: boolean;
      changed: number;
    }>;
    identity: ApiResult<LocalGitIdentity>;
  };
  tools: {
    checkedAt: string;
    rows: {
      id: ToolId;
      name: string;
      candidates: {
        executablePath: string;
        source: "path" | "explicit_config" | "known_location";
        trusted: boolean;
      }[];
      cached: ToolInfo | null;
    }[];
  };
  "exclude-preview": VrExcludePreview;
  accounts: RelayAccount[];
  account: { account: RelayAccount; bindings: RelayBinding[] };
  "identity-coverage": {
    inspectedPairs: number;
    unavailablePairs: string[];
    orphanedBindings: number;
  };
}
export interface RelayAccount {
  alias: string;
  login: string;
  subject: string;
}
export type AccountSaveRequest =
  | { kind: "preview"; alias: string; mode: "add" | "update"; login: string }
  | { kind: "confirm"; confirmationId: string; verifyOnline: true }
  | { kind: "discard"; confirmationId: string };
export type AccountSavePreview = {
  alias: string;
  mode: "add" | "update";
  login: string;
  before: RelayAccount | null;
  sourceMatches: boolean;
  references: (Omit<RelayBinding, "pairName"> & { pairName: string | null })[];
  confirmationId: string;
};
export type AccountSaveReadout =
  | { kind: "preview"; data: AccountSavePreview }
  | {
      kind: "saved";
      data: {
        account: RelayAccount;
        directory: RelayAccount[];
        changed: boolean;
      };
    }
  | { kind: "rejected"; data: string }
  | { kind: "unknown" }
  | { kind: "discarded"; data: boolean };

export type AccountRemovalRequest =
  | { kind: "preview"; alias: string }
  | { kind: "confirm"; alias: string; confirmationId: string }
  | { kind: "discard"; confirmationId: string };
export type AccountRemovalPreview = {
  account: RelayAccount;
  referenceCount: number;
  unavailableCount: number;
  confirmationId: string | null;
};
export type AccountRemovalReadout =
  | { kind: "preview"; data: AccountRemovalPreview }
  | { kind: "removed"; data: RelayAccount[] }
  | { kind: "rejected"; data: string }
  | { kind: "unknown" }
  | { kind: "discarded"; data: boolean };
export interface RelayBinding {
  pairId: string;
  pairName: string;
  remote: string;
  direction: "fetch" | "push";
}
export type RelayKind = keyof RelayRequestMap;
export type RelayRequest<K extends RelayKind = RelayKind> = {
  [P in K]: { kind: P } & RelayRequestMap[P];
}[K];
export type RelayReadout<K extends RelayKind = RelayKind> = {
  [P in K]: { kind: P; data: RelayReadMap[P] };
}[K];
