import type { LocalGitIdentity } from "./types";

export type RouteDirection = "fetch" | "push";
type Target = { projectId: string; pairId: string };
export type RouteRequest =
  | ({
      kind: "preview";
      remote: string;
      direction: RouteDirection;
      account?: string;
      migration?: {
        fromAlias: string;
        fromSubject: string;
        toSubject: string;
        bindingId: string;
      };
    } & Target)
  | ({ kind: "confirm-unbind"; confirmationId: string } & Target)
  | ({
      kind: "confirm-bind";
      confirmationId: string;
      verifyOnline: true;
    } & Target)
  | { kind: "discard"; confirmationId: string };
export interface DirectionReview {
  before: LocalGitIdentity;
  proposed: { alias: string; login: string; subject: string } | null;
  changed: boolean;
  requiresOnlineVerification: boolean;
  confirmationId: string | null;
  unavailableReason: string | null;
}
export type RouteReadout =
  | { kind: "preview"; data: DirectionReview }
  | { kind: "bound" | "unbound"; data: LocalGitIdentity }
  | { kind: "rejected"; data: string }
  | { kind: "discarded"; data: boolean }
  | { kind: "unknown" };
