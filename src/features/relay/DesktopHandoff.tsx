import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { ipc } from "../../lib/ipc";
import type {
  HandoffDiff,
  HandoffIssue,
  HandoffPending,
  HandoffPlan,
  HandoffRequest,
} from "../../lib/ipc/handoff";
import type { IndexedProject, VrWorkbenchPair } from "../../lib/ipc/types";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import { useReviewApproval } from "../../lib/ipc/useReviewApproval";
import { queryKeys } from "../../lib/query/keys";
import { useLocalWrites } from "./LocalWrites";

async function request(input: HandoffRequest) {
  return unwrapResult(await ipc.relay.handoff(input));
}
const discard = (id: string) =>
  request({ kind: "discard", confirmationId: id });
const unexpected = () =>
  new Error("Unexpected Relay handoff response. Do not reuse this review.");

export function DesktopHandoff({
  project,
  pair,
}: {
  project: IndexedProject;
  pair: VrWorkbenchPair;
}) {
  const writes = useLocalWrites();
  const blocked = writes.blocked(project.id);
  const [open, setOpen] = useState(false);
  const [preview, setPreview] = useState<{
    plan: HandoffPlan;
    id: string | null;
    at: number;
  }>();
  const [final, setFinal] = useState<HandoffDiff>();
  const [untracked, setUntracked] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [completed, setCompleted] = useState(false);
  const applyApproval = useReviewApproval(discard);
  const finalApproval = useReviewApproval(discard);
  const scope = { projectId: project.id, pairId: pair.id };
  const state = useQuery({
    queryKey: queryKeys.relay.handoff(project.id, pair.id),
    enabled: open,
    retry: false,
    staleTime: 0,
    queryFn: async () => {
      const result = await request({ kind: "state", ...scope });
      if (result.kind !== "state") throw unexpected();
      return result.data;
    },
  });
  const [observed, setObserved] = useState<HandoffPending | null>();
  const pending = observed === undefined ? state.data : observed;

  function clear() {
    applyApproval.cancel();
    finalApproval.cancel();
    setPreview(undefined);
    setFinal(undefined);
    setUntracked(false);
    setError("");
    setCompleted(false);
  }
  async function prepare() {
    if (busy || blocked || pending) return;
    clear();
    const generation = applyApproval.begin();
    setBusy(true);
    try {
      const res = await request({ kind: "prepare", ...scope });
      if (res.kind !== "prepared") throw unexpected();
      if (!applyApproval.receive(generation, res.data.confirmationId)) return;
      setPreview({
        plan: res.data.preview,
        id: res.data.confirmationId,
        at: Date.now(),
      });
      if (res.data.pending) setObserved(res.data.pending);
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }
  async function copy() {
    if (busy || blocked || !preview?.id || !applyApproval.take(preview.id))
      return;
    const finish = writes.begin({
      projectId: project.id,
      projectName: project.name,
      pairName: pair.name,
      action: "handoff",
      planId: preview.plan.planId,
      scope: {
        reviewedAt: preview.at,
        description: `Private → Git · ${preview.plan.operations.length} planned copies · VR plan ${preview.plan.planId}`,
      },
    });
    if (!finish) {
      void discard(preview.id).catch(() => {});
      setPreview(undefined);
      return;
    }
    setBusy(true);
    setError("");
    setPreview(undefined);
    try {
      const res = await request({
        kind: "confirm",
        ...scope,
        confirmationId: preview.id,
      });
      if (res.kind === "rejected") {
        finish("not-applied", res.data);
        setError(res.data);
        return;
      }
      if (res.kind !== "pending") throw unexpected();
      setObserved(res.data);
      finish(
        res.data.phase === "unknown" ? "unknown" : "awaiting-review",
        res.data.phase === "read-back"
          ? `${res.data.copied} copies read back. No stage, commit or push.`
          : "Check the VR operation and recovery state independently before any retry.",
      );
    } catch (e) {
      finish("unknown");
      setError(apiErrorLabel(e));
      void state.refetch();
    } finally {
      setBusy(false);
    }
  }
  async function readFinal() {
    if (busy || !pending) return;
    const generation = finalApproval.begin();
    setFinal(undefined);
    setUntracked(false);
    setError("");
    setBusy(true);
    try {
      const res = await request({ kind: "read-final", ...scope });
      if (res.kind !== "final") throw unexpected();
      if (finalApproval.receive(generation, res.data.reviewId)) {
        setFinal(res.data);
        if (pending.phase === "unknown")
          setObserved({
            ...pending,
            phase: "read-back",
            copied: res.data.copied,
          });
      }
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }
  async function record() {
    if (
      busy ||
      !final?.reviewId ||
      (final.untracked.length > 0 && !untracked) ||
      !finalApproval.take(final.reviewId)
    )
      return;
    setBusy(true);
    setError("");
    setFinal(undefined);
    try {
      const res = await request({
        kind: "record-final",
        ...scope,
        reviewId: final.reviewId,
        untrackedReviewed: untracked,
      });
      if (res.kind !== "recorded") throw unexpected();
      writes.recordFinal({
        projectId: project.id,
        projectName: project.name,
        pairName: pair.name,
        planId: res.data.planId,
        evidence: `${res.data.copied} copied · ${res.data.unstaged} unstaged paths · ${res.data.untracked} untracked paths listed without bodies. No Git publication performed.`,
      });
      setObserved(null);
      setPreview(undefined);
      setCompleted(true);
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="relay-panel" aria-label="Desktop handoff">
      <h3>Private → Git handoff</h3>
      <p>
        Copy only after reviewing a saved VibeRemote plan. This never stages,
        commits, pushes, or creates a VV backup.
      </p>
      <button
        aria-expanded={open}
        disabled={busy}
        onClick={() => {
          clear();
          if (open) {
            setObserved(undefined);
          }
          setOpen(!open);
        }}
      >
        {open ? "Close handoff" : "Open handoff"}
      </button>
      {open && (
        <>
          {state.isPending && (
            <p role="status">Checking for a pending handoff…</p>
          )}
          {state.isError && !observed && (
            <div>
              <p role="alert">{apiErrorLabel(state.error)}</p>
              <button onClick={() => void state.refetch()}>
                Check handoff status
              </button>
            </div>
          )}
          {error && <p role="alert">{error}</p>}
          {busy && <p role="status">Checking the selected handoff…</p>}
          {completed && (
            <p role="status">
              Final diff recorded. No Git publication performed.
            </p>
          )}
          {!pending && (state.isSuccess || observed === null) && (
            <button
              className="relay-primary"
              disabled={!!blocked || busy || !!preview?.id}
              onClick={() => void prepare()}
            >
              Prepare Private → Git plan
            </button>
          )}
          {preview && (
            <>
              <p>
                Saved VR plan <code>{preview.plan.planId}</code> ·{" "}
                {preview.plan.branch ?? "Detached or not reported"}
              </p>
              <p>
                <code>{preview.plan.privateRoot}</code> →{" "}
                <code>{preview.plan.gitRoot}</code>
              </p>
              {preview.plan.conflicts.length > 0 && (
                <p role="alert">
                  Conflicts or deletion candidates block the entire handoff. No
                  copy attempted.
                </p>
              )}
              <h4>Planned copies</h4>
              {preview.plan.operations.length > 0 ? (
                <ul className="relay-list">
                  {preview.plan.operations.map((row) => (
                    <li key={row.path}>
                      <code>{row.path}</code> ·{" "}
                      {row.before
                        ? `Replace · ${row.before.size} bytes → ${row.after.size} bytes`
                        : `New file · ${row.after.size} bytes`}
                      {row.before &&
                        row.before.mode !== row.after.mode &&
                        ` · mode ${row.before.mode.toString(8)} → ${row.after.mode.toString(8)}`}
                    </li>
                  ))}
                </ul>
              ) : (
                <p>No copies planned.</p>
              )}
              <Issues
                title="Conflicts and blocked deletions"
                items={preview.plan.conflicts}
              />
              <Issues
                title="Deferred by VibeRemote"
                items={preview.plan.deferred}
              />
              {preview.id && (
                <div className="relay-row">
                  <button
                    className="relay-primary"
                    disabled={busy || !!blocked}
                    onClick={() => void copy()}
                  >
                    Confirm Private → Git copy
                  </button>
                  <button onClick={clear}>Discard approval</button>
                </div>
              )}
            </>
          )}
          {pending && (
            <section className="relay-approval">
              <h4>Final diff pending</h4>
              <p>
                {pending.phase === "unknown"
                  ? "Copy outcome not confirmed. Check the operation readback before reviewing."
                  : pending.phase === "no-copy"
                    ? "No copy needed. Review the current Git changes."
                    : `${pending.copied} copies read back. Review what the Git working tree actually contains.`}
              </p>
              <p>
                VR plan <code>{pending.planId}</code>
              </p>
              <button
                disabled={busy || blocked === "running"}
                onClick={() => void readFinal()}
              >
                Read Final diff
              </button>
              {final && (
                <FinalReadout
                  diff={final}
                  untracked={untracked}
                  setUntracked={setUntracked}
                  record={() => void record()}
                  busy={busy}
                />
              )}
            </section>
          )}
        </>
      )}
    </section>
  );
}

function Issues({ title, items }: { title: string; items: HandoffIssue[] }) {
  if (!items.length) return null;
  return (
    <>
      <h4>{title}</h4>
      <ul>
        {items.map((item) => (
          <li key={`${item.path}:${item.reason}`}>
            <code>{item.path}</code> · {item.reason}
          </li>
        ))}
      </ul>
    </>
  );
}
function FinalReadout({
  diff,
  untracked,
  setUntracked,
  record,
  busy,
}: {
  diff: HandoffDiff;
  untracked: boolean;
  setUntracked: (checked: boolean) => void;
  record: () => void;
  busy: boolean;
}) {
  return (
    <div className="relay-readout">
      <p>
        Git index → working tree · {diff.branch ?? "Detached or not reported"}
      </p>
      {diff.unavailable && (
        <p role="alert">{diff.unavailable} Final diff remains pending.</p>
      )}
      {diff.hiddenChanges > 0 && (
        <p>
          {diff.hiddenChanges} changes outside the review scope; paths and
          contents are not shown.
        </p>
      )}
      {diff.stagedOnly > 0 && (
        <p>
          {diff.stagedOnly} staged-only changes are outside this unstaged
          review.
        </p>
      )}
      {diff.unstaged.length > 0 && (
        <>
          <h4>Unstaged tracked paths</h4>
          <ul>
            {diff.unstaged.map((path) => (
              <li key={path}>
                <code>{path}</code>
              </li>
            ))}
          </ul>
        </>
      )}
      {diff.patch && (
        <ul className="relay-list">
          <li>
            <pre aria-label="Unstaged patch">{diff.patch}</pre>
          </li>
        </ul>
      )}
      {!diff.unavailable && !diff.untracked.length && !diff.unstaged.length && (
        <p>No unstaged or untracked changes were reported.</p>
      )}
      {diff.untracked.length > 0 && (
        <>
          <h4>Untracked paths</h4>
          <ul>
            {diff.untracked.map((path) => (
              <li key={path}>
                <code>{path}</code>
              </li>
            ))}
          </ul>
          <label>
            <input
              type="checkbox"
              checked={untracked}
              onChange={(e) => setUntracked(e.target.checked)}
            />{" "}
            I reviewed the listed untracked files separately. VR did not include
            their bodies in this patch.
          </label>
        </>
      )}
      <div>
        <button
          className="relay-primary"
          disabled={
            !diff.reviewId || busy || (diff.untracked.length > 0 && !untracked)
          }
          onClick={record}
        >
          Record Final diff review
        </button>
      </div>
    </div>
  );
}
