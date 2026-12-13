import { useState } from "react";
import { ipc } from "../../lib/ipc";
import type {
  AuthorChange,
  AuthorRequest,
  AuthorReview,
  PairAuthor,
} from "../../lib/ipc/author";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type { IndexedProject, VrWorkbenchPair } from "../../lib/ipc/types";
import { useReviewApproval } from "../../lib/ipc/useReviewApproval";
import { useTemplates, validAuthorFields } from "./AuthorTemplates";
import { useLocalWrites } from "./LocalWrites";

async function request(input: AuthorRequest) {
  return unwrapResult(await ipc.relay.author(input));
}
const discard = (id: string) =>
  request({ kind: "discard", confirmationId: id });
const unreadable = () =>
  new Error("Unexpected author report. Do not reuse this review.");
export function DesktopAuthor({
  project,
  pair,
  manageTemplates,
  onApplied,
}: {
  project: IndexedProject;
  pair: VrWorkbenchPair;
  manageTemplates: () => void;
  onApplied: () => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <section className="relay-panel" aria-label="Pair author">
      <h3>Git Pair author</h3>
      <p>
        Change the VR default author for future commits only. This does not
        change the repository's own author, global Git settings, service
        accounts, Fetch / Push routes, or history.
      </p>
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? "Close Pair author" : "Open Pair author"}
      </button>
      {open && (
        <AuthorForm
          project={project}
          pair={pair}
          manageTemplates={manageTemplates}
          onApplied={onApplied}
        />
      )}
    </section>
  );
}
function AuthorForm({
  project,
  pair,
  manageTemplates,
  onApplied,
}: {
  project: IndexedProject;
  pair: VrWorkbenchPair;
  manageTemplates: () => void;
  onApplied: () => void;
}) {
  const [state, setState] = useState<PairAuthor>();
  const [review, setReview] = useState<AuthorReview & { at: number }>();
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const { items } = useTemplates();
  const writes = useLocalWrites();
  const blocked = !!writes.blocked(project.id);
  const approval = useReviewApproval(discard);
  const scope = { projectId: project.id, pairId: pair.id };
  const context = () => {
    approval.cancel();
    setReview(undefined);
    setError("");
    setNotice("");
  };
  async function inspect() {
    context();
    setBusy(true);
    try {
      const result = await request({ kind: "inspect", ...scope });
      if (result.kind !== "state") throw unreadable();
      setState(result.data);
    } catch (e) {
      setError(apiErrorLabel(e));
      setState(undefined);
    } finally {
      setBusy(false);
    }
  }
  async function prepare(change: AuthorChange) {
    if (busy || blocked) return;
    context();
    const generation = approval.begin();
    setBusy(true);
    try {
      const result = await request({ kind: "prepare", ...scope, change });
      if (result.kind !== "prepared") throw unreadable();
      if (!approval.receive(generation, result.data.confirmationId)) return;
      setState(result.data.before);
      if (result.data.confirmationId)
        setReview({ ...result.data, at: Date.now() });
      else
        setNotice(
          "The Pair already has the requested author state. No change to confirm.",
        );
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }
  async function confirm() {
    if (
      busy ||
      blocked ||
      !review?.confirmationId ||
      !approval.take(review.confirmationId)
    )
      return;
    setReview(undefined);
    const finish = writes.begin({
      projectId: project.id,
      projectName: project.name,
      pairName: pair.name,
      action: "author",
      scope: {
        reviewedAt: review.at,
        description: review.after
          ? "Set the VR default author for one Pair (values not logged)."
          : "Remove the VR default author for one Pair.",
      },
    });
    if (!finish) {
      void discard(review.confirmationId).catch(() => {});
      return;
    }
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const result = await request({
        kind: "confirm",
        ...scope,
        confirmationId: review.confirmationId,
      });
      if (result.kind === "rejected") {
        finish("not-applied");
        setError(result.data);
        return;
      }
      if (result.kind !== "applied") throw unreadable();
      finish(
        "verified",
        "Read back the VR author, separately from the unchanged repository-local author.",
      );
      setState(result.data);
      setNotice("Pair author change read back in VibeRemote.");
      if (approval.active()) onApplied();
    } catch {
      finish("unknown");
      setState(undefined);
      setError(
        "Author outcome is unknown. Inspect the Pair author independently; Relay will not retry.",
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <div>
      <p>
        {project.name} / {pair.name} · <code>{pair.gitRoot}</code>
      </p>
      <button disabled={busy} onClick={() => void inspect()}>
        Inspect Pair authors
      </button>{" "}
      <button onClick={manageTemplates}>Manage author templates</button>
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {state && (
        <dl>
          <dt>Repository-local author (unchanged)</dt>
          <dd>
            <AuthorText author={state.repositoryLocal} />
          </dd>
          <dt>Current VR author</dt>
          <dd>
            <AuthorText author={state.bound} />
          </dd>
        </dl>
      )}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (validAuthorFields(name.trim(), email.trim()))
            void prepare({
              kind: "bind",
              name: name.trim(),
              email: email.trim(),
            });
        }}
      >
        {items.length > 0 && (
          <label className="relay-field">
            Copy author template{" "}
            <select
              disabled={busy || blocked}
              value=""
              onChange={(e) => {
                const entry = items.find((item) => item.id === e.target.value);
                if (entry) {
                  context();
                  setName(entry.name);
                  setEmail(entry.email);
                }
              }}
            >
              <option value="">Select a template to copy</option>
              {items.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.label} · {item.name} &lt;{item.email}&gt;
                </option>
              ))}
            </select>
          </label>
        )}
        <label className="relay-field">
          Proposed author name{" "}
          <input
            value={name}
            maxLength={256}
            disabled={busy || blocked}
            onChange={(e) => {
              context();
              setName(e.target.value);
            }}
          />
        </label>
        <label className="relay-field">
          Proposed author email{" "}
          <input
            value={email}
            maxLength={256}
            disabled={busy || blocked}
            onChange={(e) => {
              context();
              setEmail(e.target.value);
            }}
          />
        </label>
        <button
          disabled={
            busy || blocked || !validAuthorFields(name.trim(), email.trim())
          }
        >
          Review author binding
        </button>{" "}
        <button
          type="button"
          disabled={busy || blocked || !state?.bound}
          onClick={() => void prepare({ kind: "unbind" })}
        >
          Review author removal
        </button>
      </form>
      {review && (
        <section className="relay-approval" aria-label="Review Pair author">
          <h4>Review one Pair author</h4>
          <dl>
            <dt>Before · VR author</dt>
            <dd>
              <AuthorText author={review.before.bound} />
            </dd>
            <dt>After · VR author</dt>
            <dd>
              <AuthorText author={review.after} />
            </dd>
          </dl>
          <p>
            Repository-local author stays unchanged. Removing the VR default
            does not remove the repository-local author; future VR commits
            require explicit author fields.
          </p>
          <div className="relay-row">
            <button
              className="relay-primary"
              disabled={busy || blocked}
              onClick={() => void confirm()}
            >
              Confirm Pair author change
            </button>
            <button onClick={context}>Cancel author review</button>
          </div>
        </section>
      )}
    </div>
  );
}
function AuthorText({
  author,
}: {
  author: PairAuthor["repositoryLocal"] | null;
}) {
  if (!author || (!author.name && !author.email)) return <>Not configured</>;
  return (
    <>
      {author.name ?? "No name"}
      {author.email && ` <${author.email}>`}
    </>
  );
}
