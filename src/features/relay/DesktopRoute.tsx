import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type {
  DirectionReview,
  RouteDirection,
  RouteRequest,
} from "../../lib/ipc/route";
import type {
  IndexedProject,
  LocalGitRoute,
  VrWorkbenchPair,
} from "../../lib/ipc/types";
import { useReviewApproval } from "../../lib/ipc/useReviewApproval";
import { queryKeys } from "../../lib/query/keys";
import { readDesktop } from "./desktopReads";
import { useLocalWrites } from "./LocalWrites";

const call = async (request: RouteRequest) =>
  unwrapResult(await ipc.relay.route(request));
const discard = (confirmationId: string) =>
  call({ kind: "discard", confirmationId });
const directionLabel = { fetch: "Fetch", push: "Push" };
const person = (who: { name: string | null; email: string | null } | null) =>
  who
    ? [who.name, who.email && `<${who.email}>`].filter(Boolean).join(" ") ||
      "Not configured"
    : "Not bound";
const identity = (route: LocalGitRoute) =>
  route.account
    ? `${route.account.alias} (@${route.account.login}) · ${route.status}`
    : route.status;
const endpoint = (route: LocalGitRoute) =>
  route.endpoint
    ? `${route.endpoint.host}/${route.endpoint.owner}/${route.endpoint.repository}`
    : `${route.transport} · exact endpoint not shown`;

type Props = {
  project: IndexedProject;
  pair: VrWorkbenchPair;
  remote: string;
  onRouteChanged: (identity: DirectionReview["before"]) => void;
};
export function DesktopRoute(props: Props) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? "Close route review" : "Review direction change"}
      </button>
      {open && <RouteForm {...props} />}
    </>
  );
}
function RouteForm({ project, pair, remote, onRouteChanged }: Props) {
  const [direction, setDirection] = useState<RouteDirection>();
  const [mode, setMode] = useState<"bind" | "unbind">();
  const [alias, setAlias] = useState("");
  const [review, setReview] = useState<DirectionReview & { at: number }>();
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [consent, setConsent] = useState(false);
  const queryClient = useQueryClient();
  const writes = useLocalWrites();
  const blocked = writes.blocked(project.id);
  const approval = useReviewApproval(discard);
  const directory = useQuery({
    queryKey: queryKeys.relay.directory(),
    enabled: mode === "bind",
    queryFn: ({ signal }) => readDesktop({ kind: "accounts" }, signal),
    retry: false,
  });
  const scope = { projectId: project.id, pairId: pair.id };
  const invalidateReferences = () => {
    void queryClient.invalidateQueries({
      queryKey: queryKeys.relay.accounts(),
    });
    void queryClient.invalidateQueries({
      queryKey: queryKeys.relay.coverage(),
    });
  };
  const invalidate = () => {
    approval.cancel();
    setConsent(false);
    setReview(undefined);
    setError("");
    setNotice("");
  };
  async function preview() {
    if (!direction || !mode || busy || (mode === "bind" && !alias)) return;
    invalidate();
    const generation = approval.begin();
    setBusy(true);
    try {
      const result = await call({
        kind: "preview",
        ...scope,
        remote,
        direction,
        ...(mode === "bind" ? { account: alias } : {}),
      });
      if (result.kind !== "preview")
        throw new Error("Unexpected route preview.");
      if (!approval.receive(generation, result.data.confirmationId)) return;
      if (
        result.data.before.pairId !== pair.id ||
        result.data.before.remotes.length !== 1 ||
        result.data.before.remotes[0].remote !== remote ||
        result.data.proposed?.alias !== (mode === "bind" ? alias : undefined) ||
        result.data.requiresOnlineVerification !==
          (mode === "bind" && result.data.changed) ||
        (!result.data.changed && !!result.data.confirmationId)
      ) {
        invalidate();
        throw new Error("Route preview did not match the requested scope.");
      }
      setReview({ ...result.data, at: Date.now() });
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }
  async function confirm() {
    const bind = mode === "bind";
    if (
      !direction ||
      !mode ||
      (bind && !consent) ||
      busy ||
      blocked ||
      !review?.confirmationId ||
      !approval.take(review.confirmationId)
    )
      return;
    const finish = writes.begin({
      projectId: project.id,
      projectName: project.name,
      pairName: pair.name,
      action: "route",
      scope: {
        reviewedAt: review.at,
        description: bind
          ? `Bind ${remote} / ${directionLabel[direction]} only; separately consented to GitHub.com subject verification. No repository permission check.`
          : `Unlink ${remote} / ${directionLabel[direction]} only. No CLI logout or permission check.`,
      },
    });
    setReview(undefined);
    setConsent(false);
    if (!finish) {
      void discard(review.confirmationId).catch(() => {});
      return;
    }
    setError("");
    setNotice("");
    setBusy(true);
    try {
      const target = { ...scope, confirmationId: review.confirmationId };
      const result = await call(
        bind
          ? { kind: "confirm-bind", ...target, verifyOnline: true }
          : { kind: "confirm-unbind", ...target },
      );
      if (result.kind === "rejected") {
        finish("not-applied");
        setError(result.data);
        return;
      }
      if (
        (result.kind !== "bound" && result.kind !== "unbound") ||
        (result.kind === "bound") !== bind
      )
        throw new Error("Unconfirmed route result");
      const evidence = bind
        ? "Route bound after GitHub.com subject verification. Other direction and author were read back unchanged. No repository or push permissions verified."
        : "Local reference removed. Other direction and author were read back unchanged. No permissions checked.";
      finish("verified", evidence);
      invalidateReferences();
      // Merge only the reviewed Remote into the original scoped Pair cache.
      onRouteChanged(result.data);
      if (approval.active()) {
        setNotice(
          bind
            ? "Route bound and read back. No repository or push permissions verified."
            : "Local route unlinked. No repository permissions were checked.",
        );
      }
    } catch {
      finish("unknown");
      invalidateReferences();
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.pair(project.id, project.path, pair.id),
        refetchType: "none",
      });
      setError(
        "Route outcome is unknown. Inspect both routes independently before retrying.",
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <section
      className="relay-approval"
      aria-label="Review one Remote direction"
    >
      <h4>
        {project.name} / {pair.name} / {remote}
      </h4>
      <p>
        Choose one direction. Preview stays offline. Binding requires separate
        consent to verify the saved GitHub.com login. Unlinking stays local.
      </p>
      <div className="relay-row">
        <label>
          Direction{" "}
          <select
            value={direction ?? ""}
            disabled={busy}
            onChange={(e) => {
              invalidate();
              setDirection(
                e.target.value === "fetch"
                  ? "fetch"
                  : e.target.value === "push"
                    ? "push"
                    : undefined,
              );
            }}
          >
            <option value="">Choose direction</option>
            <option value="fetch">Fetch</option>
            <option value="push">Push</option>
          </select>
        </label>
        <label>
          Route action{" "}
          <select
            value={mode ?? ""}
            disabled={busy}
            onChange={(e) => {
              invalidate();
              setAlias("");
              setMode(
                e.target.value === "bind"
                  ? "bind"
                  : e.target.value === "unbind"
                    ? "unbind"
                    : undefined,
              );
            }}
          >
            <option value="">Choose action</option>
            <option value="bind">Bind a service account</option>
            <option value="unbind">Remove local binding</option>
          </select>
        </label>
      </div>
      {mode === "bind" && (
        <>
          {directory.isError ? (
            <p role="alert">{apiErrorLabel(directory.error)}</p>
          ) : directory.isPending ? (
            <p role="status">Reading local account records…</p>
          ) : (
            <label className="relay-field">
              Proposed account{" "}
              <select
                value={alias}
                disabled={busy}
                onChange={(e) => {
                  invalidate();
                  setAlias(e.target.value);
                }}
              >
                <option value="">Choose registered account</option>
                {directory.data?.map((item) => (
                  <option key={item.alias} value={item.alias}>
                    {item.alias} · @{item.login}
                  </option>
                ))}
              </select>
            </label>
          )}
        </>
      )}
      <button
        disabled={
          busy ||
          !direction ||
          !mode ||
          (mode === "bind" && (!alias || directory.isError))
        }
        onClick={() => void preview()}
      >
        Preview selected direction
      </button>
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {review && direction && (
        <>
          <RouteComparison review={review} direction={direction} />
          {!review.changed && (
            <p role="status">No change for the selected direction.</p>
          )}
          {review.requiresOnlineVerification &&
            (review.confirmationId ? (
              <label className="relay-field">
                <input
                  type="checkbox"
                  checked={consent}
                  disabled={busy || !!blocked}
                  onChange={(e) => setConsent(e.target.checked)}
                />{" "}
                Allow VibeRemote to use the saved gh login for the selected
                account to verify its subject at GitHub.com before changing this
                route. No Git transfer or repository permission check.
              </label>
            ) : (
              <p role="status">
                Preview only.{" "}
                {review.unavailableReason ??
                  "Reviewed account verification is unavailable."}
              </p>
            ))}
          {review.confirmationId && (
            <div className="relay-row">
              <button
                disabled={busy || !!blocked || (mode === "bind" && !consent)}
                className="relay-primary"
                onClick={() => void confirm()}
              >
                {mode === "bind"
                  ? "Verify account and bind"
                  : "Confirm local unlink"}
              </button>
              <button onClick={invalidate}>Discard route review</button>
            </div>
          )}
        </>
      )}
    </section>
  );
}
export function RouteComparison({
  review,
  direction,
}: {
  review: DirectionReview;
  direction: RouteDirection;
}) {
  const remote = review.before.remotes[0];
  const proposed = review.proposed
    ? `${review.proposed.alias} (@${review.proposed.login}) · subject ${review.proposed.subject}`
    : "No managed binding";
  return (
    <>
      <dl>
        {(["fetch", "push"] as const).map((key) => (
          <div key={key}>
            <dt>
              {directionLabel[key]} · {endpoint(remote[key])}
            </dt>
            <dd>
              {identity(remote[key])}{" "}
              {direction === key && review.changed
                ? `→ ${proposed}`
                : "(unchanged)"}
            </dd>
          </div>
        ))}
      </dl>
      <p>
        Repository-local author: {person(review.before.author.repositoryLocal)}{" "}
        · VR author: {person(review.before.author.binding)}. Both unchanged.
      </p>
      <p>
        Git configuration, other Remotes and Pairs stay unchanged. No repository
        access or push permission verified.
      </p>
    </>
  );
}
