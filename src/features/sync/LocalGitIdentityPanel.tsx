import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type { LocalGitIdentity, LocalGitRoute } from "../../lib/ipc/types";

function author(value: { name: string | null; email: string | null }) {
  return (
    [value.name, value.email].filter(Boolean).join(" · ") || "Not configured"
  );
}

function routeLabel(route: LocalGitRoute) {
  const label = route.status.replaceAll("-", " ");
  return route.account
    ? `${label} · ${route.account.alias} (${route.account.login}) · ${route.transport}`
    : `${label} · ${route.transport}`;
}

export function LocalGitIdentityPanel({ pairId }: { pairId: string }) {
  const [result, setResult] = useState<LocalGitIdentity | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function inspect() {
    setBusy(true);
    setError("");
    setResult(null);
    try {
      const diagnostic = unwrapResult(
        await ipc.vibeRemote.diagnoseLocalIdentity(pairId),
      );
      if (diagnostic.pairId !== pairId)
        throw new Error("VR returned a different Pair.");
      setResult(diagnostic);
    } catch (error) {
      setError(apiErrorLabel(error));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section
      className="profile-section"
      aria-label="Local Git identity diagnostics"
    >
      <h3>Local Git identity diagnostics</h3>
      <p>
        Read-only. No login, token refresh, or remote authentication or
        permission check.
      </p>
      <button type="button" disabled={busy} onClick={() => void inspect()}>
        {busy ? "Inspecting local identity…" : "Inspect local Git identity"}
      </button>{" "}
      <Link to="/tools">Open CLI Tools</Link>
      {error && <p role="alert">{error}</p>}
      {result && (
        <div aria-live="polite">
          <h4>Git commit author metadata</h4>
          <dl>
            <dt>Repository-local Git author</dt>
            <dd>{author(result.author.repositoryLocal)}</dd>
            <dt>VR commit author binding</dt>
            <dd>
              {result.author.binding
                ? author(result.author.binding)
                : "Not bound — VR requires an explicit author"}
            </dd>
          </dl>
          {result.author.differsFromRepositoryLocal && (
            <p>The VR author differs from the repository-local Git author.</p>
          )}
          <p>
            Global Git settings and session author overrides are not included.
          </p>
          <h4>GitHub CLI local account record</h4>
          <p>
            {result.gh.state === "recorded"
              ? `github.com: ${result.gh.login}`
              : result.gh.state === "not_reported"
                ? "gh did not report a configured github.com username."
                : "No approved or readable gh installation. Check CLI Tools."}
          </p>
          <p>
            This is a local record, not login verification. It may differ from
            the account VR has bound for a direction.
          </p>
          <h4>VR remote bindings (not verified online)</h4>
          {result.remotes.length ? (
            <table>
              <thead>
                <tr>
                  <th scope="col">Remote</th>
                  <th scope="col">Fetch</th>
                  <th scope="col">Push</th>
                </tr>
              </thead>
              <tbody>
                {result.remotes.map(({ remote, fetch, push }) => (
                  <tr key={remote}>
                    <th scope="row">{remote}</th>
                    <td>{routeLabel(fetch)}</td>
                    <td>{routeLabel(push)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p>No configured remotes in this Pair.</p>
          )}
          {result.orphanedBindings.length > 0 && (
            <>
              <h4>Bindings for missing remotes</h4>
              <ul>
                {result.orphanedBindings.map(
                  ({ remote, direction, account }) => (
                    <li key={`${remote}:${direction}`}>
                      {remote} · {direction} · {account}
                    </li>
                  ),
                )}
              </ul>
            </>
          )}
        </div>
      )}
    </section>
  );
}
