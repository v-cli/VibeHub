import {
  createContext,
  useContext,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type {
  ReviewedScope,
  WriteAttempt,
  WriteOutcome,
} from "../../lib/ipc/useReviewApproval";

export type LocalAction =
  | "exclude"
  | "archive"
  | "handoff"
  | "author"
  | "route"
  | "account-removal"
  | "account-save"
  | "route-migration";
export type MigrationStep = { id: string; label: string };
type MigrationState =
  "not-run" | "running" | "verified" | "not-applied" | "unknown";
type MigrationAttempt = { id: string; stepId: string; steps: MigrationStep[] };
type MigrationProgress = {
  id: string;
  steps: (MigrationStep & { state: MigrationState })[];
};
export interface LocalReceipt {
  id: number;
  projectId?: string;
  projectName: string;
  pairName?: string;
  action: LocalAction;
  scope: ReviewedScope;
  confirmedAt?: number;
  receivedAt?: number;
  outcome: "running" | WriteOutcome | "migration-pending" | "migration-stopped";
  migration?: MigrationProgress;
  evidence?: string;
  planId?: string;
  finalReviewedAt?: number;
  finalEvidence?: string;
}

const LocalWrites = createContext<{
  receipts: LocalReceipt[];
  blocked: (projectId?: string) => "running" | "verify" | "final" | undefined;
  recordFinal: (target: {
    projectId: string;
    projectName: string;
    pairName: string;
    planId: string;
    evidence: string;
  }) => void;
  begin: (
    target: Pick<
      LocalReceipt,
      "projectId" | "projectName" | "pairName" | "action" | "scope" | "planId"
    >,
    migration?: MigrationAttempt,
  ) => ReturnType<WriteAttempt>;
  stopMigration: (id: string) => void;
} | null>(null);

export function LocalWritesProvider({ children }: { children: ReactNode }) {
  const [receipts, setReceipts] = useState<LocalReceipt[]>([]);
  const sequence = useRef(0);
  const running = useRef<number | null>(null);
  const requiresReadback = useRef(new Set<string | undefined>());
  return (
    <LocalWrites.Provider
      value={{
        receipts,
        blocked(projectId) {
          if (running.current !== null) return "running";
          if (
            requiresReadback.current.has(projectId) ||
            requiresReadback.current.has(undefined)
          )
            return "verify";
          if (
            receipts.some(
              (row) =>
                row.projectId === projectId &&
                row.outcome === "awaiting-review",
            )
          )
            return "final";
        },
        recordFinal({ projectId, projectName, pairName, planId, evidence }) {
          const now = Date.now();
          const id = ++sequence.current;
          const pending = receipts.find(
            (row) => row.projectId === projectId && row.planId === planId,
          );
          if (pending?.outcome === "unknown")
            requiresReadback.current.delete(projectId);
          setReceipts((old) => {
            if (
              old.some(
                (row) => row.projectId === projectId && row.planId === planId,
              )
            )
              return old.map((row) =>
                row.projectId === projectId && row.planId === planId
                  ? {
                      ...row,
                      outcome: "verified",
                      finalReviewedAt: now,
                      finalEvidence: evidence,
                    }
                  : row,
              );
            return [
              {
                id,
                projectId,
                projectName,
                pairName,
                planId,
                action: "handoff",
                scope: {
                  reviewedAt: now,
                  description: "No copy applied by this review.",
                },
                outcome: "verified",
                finalReviewedAt: now,
                finalEvidence: evidence,
              } satisfies LocalReceipt,
              ...old,
            ].slice(0, 100);
          });
        },
        stopMigration(id) {
          setReceipts((old) =>
            old.map((item) =>
              item.migration?.id === id && item.outcome === "migration-pending"
                ? { ...item, outcome: "migration-stopped" }
                : item,
            ),
          );
        },
        begin(target, attempt) {
          if (
            running.current !== null ||
            requiresReadback.current.has(target.projectId) ||
            requiresReadback.current.has(undefined) ||
            receipts.some(
              (row) =>
                row.projectId === target.projectId &&
                row.outcome === "awaiting-review",
            )
          )
            return;
          const id = ++sequence.current;
          running.current = id;
          const confirmedAt = Date.now();
          setReceipts((old) => {
            const previous =
              attempt && old.find((row) => row.migration?.id === attempt.id);
            const migration = attempt && {
              id: attempt.id,
              steps: attempt.steps.map(
                (step): MigrationStep & { state: MigrationState } => ({
                  ...step,
                  state:
                    step.id === attempt.stepId
                      ? "running"
                      : (previous?.migration?.steps.find(
                          (row) => row.id === step.id,
                        )?.state ?? "not-run"),
                }),
              ),
            };
            return [
              {
                ...target,
                id,
                confirmedAt,
                outcome: "running" as const,
                migration,
              },
              ...old.filter(
                (row) => !attempt || row.migration?.id !== attempt.id,
              ),
            ].slice(0, 100);
          });
          return (outcome, evidence) => {
            if (running.current !== id) return;
            running.current = null;
            if (outcome === "unknown" || outcome === "partial")
              requiresReadback.current.add(target.projectId);
            const receivedAt = Date.now();
            setReceipts((old) =>
              old.map((receipt) => {
                if (receipt.id !== id) return receipt;
                if (!receipt.migration || !attempt)
                  return { ...receipt, outcome, evidence, receivedAt };
                const state: MigrationState =
                  outcome === "verified" || outcome === "not-applied"
                    ? outcome
                    : "unknown";
                const steps: MigrationProgress["steps"] =
                  receipt.migration.steps.map((step) =>
                    step.id === attempt.stepId ? { ...step, state } : step,
                  );
                const finished: LocalReceipt["outcome"] =
                  state === "unknown"
                    ? "unknown"
                    : state === "not-applied"
                      ? "migration-stopped"
                      : steps.every((step) => step.state === "verified")
                        ? "verified"
                        : "migration-pending";
                return {
                  ...receipt,
                  outcome: finished,
                  evidence,
                  receivedAt,
                  migration: { ...receipt.migration, steps },
                };
              }),
            );
          };
        },
      }}
    >
      {children}
    </LocalWrites.Provider>
  );
}

export function useLocalWrites() {
  const session = useContext(LocalWrites);
  if (!session) throw new Error("Missing LocalWritesProvider");
  return session;
}

export const operationLabel: Record<LocalAction, string> = {
  exclude: "Exclude a private directory",
  archive: "Save a local version",
  handoff: "Private → Git handoff",
  author: "Pair author change",
  route: "Remote direction change",
  "account-removal": "Local service account removal",
  "account-save": "GitHub service account review",
  "route-migration": "Directional account migration",
};
const status: Record<LocalReceipt["outcome"], string> = {
  running: "Confirmed · awaiting result",
  "awaiting-review": "Working tree read back · Final diff pending",
  verified: "Applied and verified",
  "not-applied": "Not applied by this request",
  partial: "Partially applied · independent check needed",
  unknown: "Result unknown · independent check needed",
  "migration-pending":
    "Partially completed · remaining directions not executed",
  "migration-stopped": "Stopped · remaining directions not executed",
};
export function ReceiptReadout({ entry }: { entry: LocalReceipt }) {
  const stepLabel: Record<MigrationState, string> = {
    "not-run": "Not executed",
    running: "Awaiting result",
    verified: "Completed",
    "not-applied": "Not applied",
    unknown: "Needs verification",
  };
  return (
    <div
      className="relay-readout"
      role={
        entry.outcome === "partial" || entry.outcome === "unknown"
          ? "alert"
          : "status"
      }
    >
      <strong>
        {operationLabel[entry.action]} ·{" "}
        {entry.finalReviewedAt ? "Final diff reviewed" : status[entry.outcome]}
      </strong>
      <p>
        {entry.projectName}
        {entry.pairName ? ` / ${entry.pairName}` : ""} ·{" "}
        {entry.confirmedAt
          ? `Confirmed ${new Date(entry.confirmedAt).toLocaleString()}`
          : "No copy confirmation needed"}
        {entry.receivedAt &&
          ` · Receipt ${new Date(entry.receivedAt).toLocaleTimeString()}`}
      </p>
      <p>
        Reviewed {new Date(entry.scope.reviewedAt).toLocaleTimeString()}:{" "}
        {entry.scope.description}
      </p>
      {entry.evidence && <p>{entry.evidence}</p>}
      {entry.migration && (
        <ul aria-label="Migration step results">
          {entry.migration.steps.map((step) => (
            <li key={step.id}>
              {step.label} — {stepLabel[step.state]}
            </li>
          ))}
        </ul>
      )}
      {entry.finalReviewedAt && (
        <p>
          Final diff recorded {new Date(entry.finalReviewedAt).toLocaleString()}
          : {entry.finalEvidence}
        </p>
      )}
      {(entry.outcome === "partial" || entry.outcome === "unknown") && (
        <p>
          {entry.projectId === undefined
            ? "Relay blocks more writes for this session. Inspect the service account directory independently before trying again."
            : "Relay blocks more writes to this project for this session. Inspect the affected Pair, archive or worktree independently before trying again."}
        </p>
      )}
    </div>
  );
}
