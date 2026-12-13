import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type { RelayAccount } from "../../lib/ipc/relay";
import type {
  DirectionReview,
  RouteDirection,
  RouteRequest,
} from "../../lib/ipc/route";
import type {
  IndexedProject,
  LocalGitIdentity,
  VrWorkbenchPair,
} from "../../lib/ipc/types";
import { useReviewApproval } from "../../lib/ipc/useReviewApproval";
import { queryKeys } from "../../lib/query/keys";
import { readDesktop } from "./desktopReads";
import { RouteComparison } from "./DesktopRoute";
import { type MigrationStep, useLocalWrites } from "./LocalWrites";

const call = async (request: RouteRequest) =>
  unwrapResult(await ipc.relay.route(request));
const discard = (confirmationId: string) =>
  call({ kind: "discard", confirmationId });
const directions = ["fetch", "push"] as const;
const label = { fetch: "Fetch", push: "Push" };

type Target = MigrationStep & {
  bindingId: string;
  remote: string;
  direction: RouteDirection;
  endpoint: string;
};
type Draft = {
  id: string;
  at: number;
  from: RelayAccount;
  to: RelayAccount;
  steps: Target[];
};
type Props = {
  project: IndexedProject;
  pair: VrWorkbenchPair;
  identity: LocalGitIdentity;
  onRouteChanged: (identity: LocalGitIdentity) => void;
};

export function DesktopRouteMigration(props: Props) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? "Close direction migration" : "Plan direction migration"}
      </button>
      {open && <MigrationForm {...props} />}
    </>
  );
}

function MigrationForm({ project, pair, identity, onRouteChanged }: Props) {
  const [fromAlias, setFromAlias] = useState("");
  const [toAlias, setToAlias] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [plan, setPlan] = useState<Draft>();
  const [index, setIndex] = useState(0);
  const [review, setReview] = useState<DirectionReview>();
  const [consent, setConsent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [stopped, setStopped] = useState(false);
  const [error, setError] = useState("");
  const writes = useLocalWrites();
  const blocked = writes.blocked(project.id);
  const approval = useReviewApproval(discard);
  const queryClient = useQueryClient();
  const accounts = useQuery({
    queryKey: queryKeys.relay.directory(),
    queryFn: ({ signal }) => readDesktop({ kind: "accounts" }, signal),
    retry: false,
  });
  const from = accounts.data?.find((a) => a.alias === fromAlias);
  const to = accounts.data?.find((a) => a.alias === toAlias);
  const candidates = identity.remotes.flatMap(({ remote, ...routes }) =>
    directions.flatMap((direction): Target[] => {
      const route = routes[direction];
      return route.status === "bound" &&
        route.bindingId &&
        route.account?.alias === fromAlias &&
        route.endpoint
        ? [
            {
              id: JSON.stringify([remote, direction]),
              bindingId: route.bindingId,
              label: `${remote} / ${label[direction]}`,
              remote,
              direction,
              endpoint: `${route.endpoint.host}/${route.endpoint.owner}/${route.endpoint.repository}`,
            },
          ]
        : [];
    }),
  );
  const current = plan?.steps[index];
  const receipt =
    plan && writes.receipts.find((entry) => entry.migration?.id === plan.id);

  function clearReview() {
    approval.cancel();
    setReview(undefined);
    setConsent(false);
  }
  function stop(id: string, message: string) {
    setStopped(true);
    setError(message);
    writes.stopMigration(id);
  }
  function start() {
    const steps = candidates.filter((candidate) =>
      selected.includes(candidate.id),
    );
    if (
      !from ||
      !to ||
      from.subject === to.subject ||
      steps.length === 0 ||
      blocked ||
      accounts.isError
    )
      return;
    setPlan({ id: crypto.randomUUID(), at: Date.now(), from, to, steps });
  }
  async function reviewStep() {
    if (!plan || !current || busy || stopped || blocked) return;
    clearReview();
    setError("");
    const generation = approval.begin();
    setBusy(true);
    try {
      const result = await call({
        kind: "preview",
        projectId: project.id,
        pairId: pair.id,
        remote: current.remote,
        direction: current.direction,
        account: plan.to.alias,
        migration: {
          bindingId: current.bindingId,
          fromAlias: plan.from.alias,
          fromSubject: plan.from.subject,
          toSubject: plan.to.subject,
        },
      });
      if (result.kind !== "preview")
        throw new Error("Unexpected migration review.");
      const data = result.data;
      if (!approval.receive(generation, data.confirmationId)) return;
      const row = data.before.remotes[0];
      const endpoint = row?.[current.direction].endpoint;
      if (
        data.before.pairId !== pair.id ||
        data.before.remotes.length !== 1 ||
        row.remote !== current.remote ||
        !endpoint ||
        `${endpoint.host}/${endpoint.owner}/${endpoint.repository}` !==
          current.endpoint ||
        row[current.direction].bindingId !== current.bindingId ||
        row[current.direction].account?.alias !== plan.from.alias ||
        data.proposed?.alias !== plan.to.alias ||
        data.proposed.subject !== plan.to.subject ||
        !data.changed ||
        !data.requiresOnlineVerification
      ) {
        throw new Error(
          "The reviewed direction no longer matches this migration draft.",
        );
      }
      if (!data.confirmationId)
        throw new Error(
          data.unavailableReason ??
            "Reviewed direction migration is unavailable.",
        );
      setReview(data);
    } catch (e) {
      if (approval.current(generation)) {
        clearReview();
        stop(plan.id, apiErrorLabel(e));
      }
    } finally {
      setBusy(false);
    }
  }
  async function confirmStep() {
    if (
      !plan ||
      !current ||
      busy ||
      stopped ||
      blocked ||
      !consent ||
      !review?.confirmationId ||
      !approval.take(review.confirmationId)
    )
      return;
    const finish = writes.begin(
      {
        projectId: project.id,
        projectName: project.name,
        pairName: pair.name,
        action: "route-migration",
        scope: {
          reviewedAt: plan.at,
          description: `Migrate selected directions from ${plan.from.alias} to ${plan.to.alias}; separate approval for each direction. No Git transfer or repository permission check.`,
        },
      },
      {
        id: plan.id,
        steps: plan.steps.map(({ id, label: stepLabel, endpoint }) => ({
          id,
          label: `${stepLabel} · ${endpoint}`,
        })),
        stepId: current.id,
      },
    );
    setReview(undefined);
    setConsent(false);
    if (!finish) {
      void discard(review.confirmationId).catch(() => {});
      return;
    }
    setBusy(true);
    setError("");
    const invalidateReferences = () => {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.accounts(),
      });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.coverage(),
      });
    };
    try {
      const result = await call({
        kind: "confirm-bind",
        projectId: project.id,
        pairId: pair.id,
        confirmationId: review.confirmationId,
        verifyOnline: true,
      });
      if (result.kind === "rejected") {
        finish(
          "not-applied",
          "The selected direction was not applied. Later directions were not executed.",
        );
        stop(plan.id, result.data);
        return;
      }
      if (
        result.kind !== "bound" ||
        result.data.pairId !== pair.id ||
        result.data.remotes.length !== 1 ||
        result.data.remotes[0].remote !== current.remote ||
        result.data.remotes[0][current.direction].account?.alias !==
          plan.to.alias
      ) {
        throw new Error("Unconfirmed migration result.");
      }
      finish(
        "verified",
        "Completed directions were read back. No repository permissions were checked.",
      );
      invalidateReferences();
      onRouteChanged(result.data);
      setIndex((n) => n + 1);
    } catch {
      finish(
        "unknown",
        "This direction needs independent verification. Later directions were not executed.",
      );
      invalidateReferences();
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.pair(project.id, project.path, pair.id),
        refetchType: "none",
      });
      stop(
        plan.id,
        "Migration stopped: verify the current direction independently. Nothing else was scheduled or retried.",
      );
    } finally {
      setBusy(false);
    }
  }

  return (
    <section
      className="relay-approval"
      aria-label="Directional account migration"
    >
      <h4>
        {project.name} / {pair.name}
      </h4>
      <p>
        Only selected, currently bound directions in this Pair are eligible.
        Each direction requires its own preview, consent, and confirmation. No
        auto-run, rollback, account removal, or Git transfer.
      </p>
      {!plan && (
        <>
          {accounts.isPending && (
            <p role="status">Reading saved accounts offline…</p>
          )}
          {accounts.isError && (
            <p role="alert">{apiErrorLabel(accounts.error)}</p>
          )}
          <div className="relay-row">
            <label>
              Source account{" "}
              <select
                value={fromAlias}
                onChange={(e) => {
                  setFromAlias(e.target.value);
                  setToAlias("");
                  setSelected([]);
                }}
              >
                <option value="">Choose source account</option>
                {(accounts.data ?? []).map((a) => (
                  <option key={a.alias} value={a.alias}>
                    {a.alias} · @{a.login}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Destination account{" "}
              <select
                value={toAlias}
                disabled={!from}
                onChange={(e) => setToAlias(e.target.value)}
              >
                <option value="">Choose destination account</option>
                {(accounts.data ?? [])
                  .filter(
                    (a) => a.alias !== fromAlias && a.subject !== from?.subject,
                  )
                  .map((a) => (
                    <option key={a.alias} value={a.alias}>
                      {a.alias} · @{a.login}
                    </option>
                  ))}
              </select>
            </label>
          </div>
          {from && candidates.length === 0 && (
            <p>
              No eligible directions. Inspect stale or unbound routes
              separately.
            </p>
          )}
          {candidates.map((step) => (
            <label key={step.id} className="relay-field">
              <input
                type="checkbox"
                checked={selected.includes(step.id)}
                onChange={(e) =>
                  setSelected((old) =>
                    e.target.checked
                      ? [...old, step.id]
                      : old.filter((id) => id !== step.id),
                  )
                }
              />{" "}
              {step.label} · {step.endpoint}
            </label>
          ))}
          <button
            disabled={
              !from ||
              !to ||
              !candidates.some((step) => selected.includes(step.id)) ||
              !!blocked ||
              accounts.isError
            }
            onClick={start}
          >
            Review selected migration scope
          </button>
        </>
      )}
      {plan && (
        <>
          <p>
            {plan.from.alias} → {plan.to.alias} · {plan.steps.length} selected
            directions
          </p>
          {!receipt && (
            <ol>
              {plan.steps.map((step) => (
                <li key={step.id}>
                  {step.label} · {step.endpoint} — Not executed
                </li>
              ))}
            </ol>
          )}
          {receipt?.migration && (
            <p role="status">
              {
                receipt.migration.steps.filter(
                  (step) => step.state === "verified",
                ).length
              }{" "}
              of {plan.steps.length} directions completed. See the project
              receipts or Journal for the result of each direction.
            </p>
          )}
          {current && !stopped && (
            <>
              <h5>
                Step {index + 1} of {plan.steps.length}: {current.label}
              </h5>
              <button
                disabled={busy || !!blocked}
                onClick={() => void reviewStep()}
              >
                Preview migration direction offline
              </button>
              {review && (
                <>
                  <RouteComparison
                    direction={current.direction}
                    review={review}
                  />
                  <label className="relay-field">
                    <input
                      type="checkbox"
                      checked={consent}
                      disabled={busy || !!blocked}
                      onChange={(e) => setConsent(e.target.checked)}
                    />{" "}
                    Allow GitHub.com subject verification for this migration
                    direction only.
                  </label>
                  <div className="relay-row">
                    <button
                      className="relay-primary"
                      disabled={!consent || busy || !!blocked}
                      onClick={() => void confirmStep()}
                    >
                      Verify and migrate this direction
                    </button>
                    <button onClick={clearReview}>
                      Discard direction approval
                    </button>
                  </div>
                </>
              )}
            </>
          )}
        </>
      )}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
