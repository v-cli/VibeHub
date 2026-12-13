import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type { AcfExplanation, AcfProjectStatus } from "../../lib/ipc/types";

export function AcfContextPanel({ projectId }: { projectId: string }) {
  const [status, setStatus] = useState<AcfProjectStatus | null>(null);
  const [goal, setGoal] = useState("");
  const [result, setResult] = useState<AcfExplanation | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function read(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    setResult(null);
    try {
      await action();
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="profile-section" aria-label="Agent Context Forge">
      <h2>Agent Context Forge</h2>
      <p>
        Inspect this project's existing local mount and source grants. Hub does
        not attach projects, change access, or send context to the assistant.
      </p>
      <button
        type="button"
        disabled={busy}
        onClick={() =>
          void read(async () => {
            setStatus(null);
            setStatus(unwrapResult(await ipc.acf.status(projectId)));
          })
        }
      >
        Inspect ACF access
      </button>{" "}
      <Link to="/tools">Open CLI Tools</Link>
      {error && <p role="alert">{error}</p>}
      {status && (
        <div>
          <p role="status">
            {status.mount?.active
              ? status.mount.external
                ? "Active external mount"
                : "Active project mount"
              : status.mount
                ? "Inactive ACF mount"
                : "No ACF mount for this project"}
            {status.declared
              ? " · Project declaration present"
              : " · No project declaration"}
          </p>
          {status.mount && (
            <>
              <h3>Granted sources</h3>
              {status.mount.grants.length ? (
                <ul>
                  {status.mount.grants.map((grant) => (
                    <li key={grant.path}>
                      <code>{grant.path}</code>
                      {grant.required ? " (required)" : ""}
                    </li>
                  ))}
                </ul>
              ) : (
                <p>No sources granted.</p>
              )}
            </>
          )}
          {status.mount?.active ? (
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (!busy && goal.trim())
                  void read(async () => {
                    setResult(
                      unwrapResult(
                        await ipc.acf.explain(projectId, goal.trim()),
                      ),
                    );
                  });
              }}
            >
              <label>
                Context goal{" "}
                <input
                  value={goal}
                  maxLength={2048}
                  disabled={busy}
                  onChange={(event) => {
                    setGoal(event.target.value);
                    setResult(null);
                    setError("");
                  }}
                />
              </label>
              <button type="submit" disabled={busy || !goal.trim()}>
                Explain source selection
              </button>
              <p>
                ACF reads granted sources locally to explain selection; no
                source text is returned to Hub.
              </p>
            </form>
          ) : (
            <p>
              Manage mounting explicitly in the ACF CLI. This panel does not
              initialize anything.
            </p>
          )}
        </div>
      )}
      {result && (
        <div aria-live="polite">
          <h3>Selected sources and reasons</h3>
          {!result.fragments.length && <p>No source selected for this goal.</p>}
          <ul>
            {result.fragments.map((fragment) => (
              <li key={fragment.source.path}>
                <code>{fragment.source.path}</code> — {fragment.reason}
                {fragment.required ? " (required)" : ""}
              </li>
            ))}
          </ul>
          {result.deferred.length > 0 && (
            <p>Deferred: {result.deferred.join(", ")}</p>
          )}
          {result.unavailable.length > 0 && (
            <p>Unavailable: {result.unavailable.join(", ")}</p>
          )}
        </div>
      )}
    </section>
  );
}
