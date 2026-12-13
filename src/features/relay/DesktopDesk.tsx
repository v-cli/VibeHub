import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { ipc } from "../../lib/ipc";
import type {
  IndexedProject,
  LocalGitRoute,
  VrWorkbenchPair,
} from "../../lib/ipc/types";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import type { VcAssessment } from "../extensions/types";
import { AcfContextPanel } from "../projects/AcfContextPanel";
import { VvCatalogStatus, archiveStatus } from "../snapshots/VvCatalogStatus";
import { VvSavePreviewPanel } from "../snapshots/VvSavePreviewPanel";
import { VrExcludePreview } from "../sync/VrExcludePreview";
import type { RelayReadMap } from "../../lib/ipc/relay";
import { ReceiptReadout, useLocalWrites } from "./LocalWrites";
import { DesktopHandoff } from "./DesktopHandoff";
import { DesktopAuthor } from "./DesktopAuthor";
import { DesktopRoute } from "./DesktopRoute";
import { DesktopRouteMigration } from "./DesktopRouteMigration";
import { readDesktop } from "./desktopReads";

export function Evidence({ source, at }: { source: string; at: number }) {
  if (!Number.isFinite(at))
    return <small>{source} · Timestamp unavailable</small>;
  return (
    <small>
      {source} ·{" "}
      <time dateTime={new Date(at).toISOString()}>
        {new Date(at).toLocaleString()}
      </time>
    </small>
  );
}
export function ReadFailure({ error }: { error: unknown }) {
  return <p role="alert">{apiErrorLabel(error)}</p>;
}

function RemoteRoute({
  label,
  route,
}: {
  label: string;
  route: LocalGitRoute;
}) {
  const endpoint = route.endpoint;
  return (
    <li>
      <strong>{label}</strong>: {route.status} · {route.transport}
      {endpoint
        ? ` · ${endpoint.host}/${endpoint.owner}/${endpoint.repository}`
        : ""}
      {route.account
        ? ` · ${route.account.alias} (@${route.account.login})`
        : " · No managed account reported"}
      .
    </li>
  );
}

function PairDiagnostics({
  project,
  pair,
  showAccount,
}: {
  project: IndexedProject;
  pair: VrWorkbenchPair;
  showAccount: (alias: string) => void;
}) {
  const [remoteName, setRemoteName] = useState("");
  const queryClient = useQueryClient();
  const pairKey = queryKeys.relay.pair(project.id, project.path, pair.id);
  const query = useQuery({
    queryKey: pairKey,
    enabled: false,
    queryFn: ({ signal }) =>
      readDesktop(
        { kind: "pair", projectId: project.id, pairId: pair.id },
        signal,
      ),
    gcTime: 0,
  });
  const detail = query.isError || query.isFetching ? undefined : query.data;
  const identity = detail?.identity.ok ? detail.identity.data : undefined;
  const remotes = identity?.remotes ?? [];
  const remote =
    remotes.find((r) => r.remote === remoteName) ??
    (remotes.length === 1 ? remotes[0] : undefined);
  const worktree = detail?.worktree.ok ? detail.worktree.data : undefined;
  const mergeRoute = (after: NonNullable<typeof identity>) => {
    queryClient.setQueryData<RelayReadMap["pair"]>(pairKey, (previous) => {
      if (previous !== detail || !previous?.identity.ok) return previous;
      const current = previous.identity.data;
      return {
        ...previous,
        identity: {
          ...previous.identity,
          data: {
            ...current,
            author: after.author,
            remotes: current.remotes.map(
              (item) =>
                after.remotes.find((row) => row.remote === item.remote) ?? item,
            ),
          },
        },
      };
    });
  };
  const references = remote
    ? [
        ...new Set(
          [remote.fetch.account?.alias, remote.push.account?.alias].filter(
            (id) => id !== undefined,
          ),
        ),
      ]
    : [];
  return (
    <>
      <section className="relay-panel relay-context">
        <p>
          Pair: <strong>{pair.name}</strong> · Profile:{" "}
          <code>{pair.profileId}</code>
        </p>
        <button
          disabled={query.isFetching}
          onClick={() => void query.refetch()}
        >
          Inspect worktree and identity
        </button>
        {query.isFetching && (
          <p role="status">Reading the selected Pair offline…</p>
        )}
        {query.isError && <ReadFailure error={query.error} />}
        {detail && (
          <p>
            <Evidence
              source="VR offline Pair inspection"
              at={query.dataUpdatedAt}
            />
          </p>
        )}
      </section>
      <div className="relay-boundaries">
        <section className="relay-panel relay-boundary">
          <h3>Git working tree</h3>
          <code>{pair.gitRoot}</code>
          {worktree ? (
            <p>
              Branch:{" "}
              <strong>{worktree.branch ?? "Detached or not reported"}</strong> ·{" "}
              {worktree.clean ? "Clean" : `${worktree.changed} changed entries`}
            </p>
          ) : detail ? (
            !detail.worktree.ok && <ReadFailure error={detail.worktree.error} />
          ) : (
            <p>Worktree not checked.</p>
          )}
        </section>
        <section className="relay-panel relay-boundary">
          <h3>Remote repository</h3>
          {detail && !detail.identity.ok && (
            <ReadFailure error={detail.identity.error} />
          )}
          {!detail && <p>Remote identity not checked.</p>}
          {identity && (
            <>
              {remotes.length > 0 ? (
                <label>
                  Remote{" "}
                  <select
                    value={remote?.remote ?? ""}
                    onChange={(e) => setRemoteName(e.target.value)}
                  >
                    {!remote && <option value="">Select a Remote</option>}
                    {remotes.map((item) => (
                      <option key={item.remote} value={item.remote}>
                        {item.remote}
                      </option>
                    ))}
                  </select>
                </label>
              ) : (
                <p>No remotes reported for this Pair.</p>
              )}
              {remote && (
                <>
                  <ul>
                    <RemoteRoute label="Fetch" route={remote.fetch} />
                    <RemoteRoute label="Push" route={remote.push} />
                  </ul>
                  {remote.fetch.status === "bound" &&
                    remote.push.status === "bound" &&
                    remote.fetch.account?.alias !==
                      remote.push.account?.alias && <p>Split identities</p>}
                  {remote.push.status === "unbound" && (
                    <p>Push is unbound; Fetch is not a fallback.</p>
                  )}
                  {references.map((alias) => (
                    <button key={alias} onClick={() => showAccount(alias)}>
                      View {alias} in Accounts
                    </button>
                  ))}
                  <DesktopRoute
                    key={remote.remote}
                    project={project}
                    pair={pair}
                    remote={remote.remote}
                    onRouteChanged={mergeRoute}
                  />
                </>
              )}
              {remotes.some((r) =>
                [r.fetch, r.push].some(
                  (route) =>
                    route.status === "bound" &&
                    route.bindingId &&
                    route.endpoint,
                ),
              ) && (
                <DesktopRouteMigration
                  project={project}
                  pair={pair}
                  identity={identity}
                  onRouteChanged={mergeRoute}
                />
              )}
              <p>
                This inspection did not check online authentication or
                repository permissions.
              </p>
            </>
          )}
        </section>
      </div>
      {identity && (
        <section className="relay-panel">
          <h3>Local identity evidence</h3>
          <p>
            Repository author:{" "}
            {identity.author.repositoryLocal.name ?? "Not configured"}{" "}
            {identity.author.repositoryLocal.email &&
              `<${identity.author.repositoryLocal.email}>`}
          </p>
          <p>
            VR author:{" "}
            {identity.author.binding
              ? `${identity.author.binding.name ?? "Unknown"} <${identity.author.binding.email ?? "unknown"}>`
              : "Not bound"}
          </p>
          <p>
            Local gh record:{" "}
            {identity.gh.state === "recorded"
              ? `@${identity.gh.login}`
              : identity.gh.state === "unavailable"
                ? "Unavailable (approved gh required)"
                : "No local login reported"}
            .
          </p>
          {identity.orphanedBindings.length > 0 && (
            <>
              <h4>Orphaned bindings</h4>
              <ul>
                {identity.orphanedBindings.map((r) => (
                  <li key={`${r.remote}/${r.direction}/${r.account}`}>
                    {r.remote} · {r.direction} · {r.account}
                  </li>
                ))}
              </ul>
            </>
          )}
        </section>
      )}
    </>
  );
}

function DesktopCatalog({ projectId }: { projectId: string }) {
  const [show, setShow] = useState(false);
  const list = useQuery({
    queryKey: queryKeys.snapshots.list({ projectId }),
    enabled: show,
    queryFn: () => ipc.snapshots.list({ projectId }).then(unwrapResult),
  });
  return (
    <>
      <VvCatalogStatus
        projectId={projectId}
        onRefresh={() => {
          if (show) void list.refetch();
        }}
      />
      <button disabled={show} onClick={() => setShow(true)}>
        Read indexed versions
      </button>
      {show && list.isPending && <p role="status">Reading index…</p>}
      {show && list.isError && <ReadFailure error={list.error} />}
      {show && list.data && (
        <>
          {list.data.length ? (
            <ul>
              {list.data.map((item) => (
                <li key={item.id}>
                  {item.label ?? item.id} · {archiveStatus(item)}
                </li>
              ))}
            </ul>
          ) : (
            <p>
              No indexed versions returned. See the catalog diagnosis for
              coverage.
            </p>
          )}
          <Evidence source="VV local catalog" at={list.dataUpdatedAt} />
        </>
      )}
    </>
  );
}

function DesktopRisk() {
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ data: VcAssessment; at: number }>();
  const [error, setError] = useState<unknown>();
  return (
    <section className="relay-panel">
      <h3>Assess command risk</h3>
      <p>
        Requires approved VC and advertised offline analyze. The command text is
        assessed, never executed; no fallback to explain.
      </p>
      <form
        onSubmit={async (e) => {
          e.preventDefault();
          if (busy || !input.trim()) return;
          setBusy(true);
          setError(undefined);
          setResult(undefined);
          try {
            setResult({
              data: unwrapResult(
                await ipc.extensions.analyzeCommand(input.trim()),
              ),
              at: Date.now(),
            });
          } catch (e) {
            setError(e);
          } finally {
            setBusy(false);
          }
        }}
      >
        <label className="relay-field">
          Command text{" "}
          <input
            value={input}
            disabled={busy}
            maxLength={2048}
            onChange={(e) => {
              setInput(e.target.value);
              setResult(undefined);
              setError(undefined);
            }}
          />
        </label>
        <button disabled={busy || !input.trim()}>
          {busy ? "Assessing offline…" : "Assess offline"}
        </button>
      </form>
      {error !== undefined && <ReadFailure error={error} />}
      {result && (
        <div role="status">
          <p>
            {result.data.risk} · {result.data.summary}
          </p>
          <ul>
            {result.data.impact.map((item, i) => (
              <li key={i}>{item}</li>
            ))}
          </ul>
          <Evidence source="VC local heuristic (not executed)" at={result.at} />
        </div>
      )}
    </section>
  );
}

export function DesktopDesk({
  project,
  showAccount,
  manageTemplates,
}: {
  project: IndexedProject;
  showAccount: (alias: string) => void;
  manageTemplates: () => void;
}) {
  const [pairId, setPairId] = useState("");
  const [catalog, setCatalog] = useState(false);
  const [access, setAccess] = useState(false);
  const [risk, setRisk] = useState(false);
  const [save, setSave] = useState(false);
  const [excludeFor, setExcludeFor] = useState("");
  const writes = useLocalWrites();
  const blocked = writes.blocked(project.id);
  const receipt = writes.receipts.find((item) => item.projectId === project.id);
  const queryClient = useQueryClient();
  const ready = project.status === "ready";
  const pairsKey = queryKeys.relay.pairs(project.id, project.path);
  const matches = useQuery({
    queryKey: pairsKey,
    enabled: false,
    queryFn: ({ signal }) =>
      readDesktop({ kind: "pairs", projectId: project.id }, signal),
    gcTime: 0,
  });
  const available =
    matches.isError || matches.isFetching ? undefined : matches.data;
  const pairs = available?.pairs ?? [];
  const pair =
    pairs.find((item) => item.id === pairId) ??
    (pairs.length === 1 ? pairs[0] : undefined);
  return (
    <div className="relay-main">
      <section className="relay-pass">
        <p className="relay-kicker">RELAY PASS · DESKTOP</p>
        <h2>{project.name}</h2>
        <p>
          Check for a paired Git worktree before a handoff, or work with local
          archives without a Pair. Relay does not stage, commit, or push a
          handoff.
        </p>
        <div className="relay-row">
          <button
            className="relay-primary"
            disabled={!ready || matches.isFetching}
            onClick={() => {
              setPairId("");
              void matches.refetch();
            }}
          >
            Check Pair registry
          </button>
        </div>
      </section>
      {receipt && (
        <section className="relay-panel" aria-label="Latest local receipt">
          <ReceiptReadout entry={receipt} />
        </section>
      )}
      {blocked === "running" && (
        <p role="status">
          Wait for the current local write receipt before starting another
          write.
        </p>
      )}
      {blocked === "final" && (
        <p role="status">
          Finish the pending Final diff before starting another local write.
        </p>
      )}
      {blocked === "verify" &&
        receipt?.outcome !== "partial" &&
        receipt?.outcome !== "unknown" && (
          <p role="alert">
            Independent verification is needed before writing to this project
            again.
          </p>
        )}
      <div className="relay-boundaries">
        <section className="relay-panel relay-boundary">
          <h3>Private workspace</h3>
          <code>{project.path}</code>
          <p>Project index: {project.status}.</p>
          <button
            aria-expanded={access}
            disabled={!ready}
            onClick={() => setAccess(!access)}
          >
            Check source access
          </button>
        </section>
        <section className="relay-panel relay-boundary">
          <h3>Local snapshots</h3>
          <p>
            Read the configured archive directory and index; no ZIP extraction
            or verification.
          </p>
          <button
            aria-expanded={catalog}
            disabled={!ready}
            onClick={() => setCatalog(!catalog)}
          >
            Inspect saved versions
          </button>{" "}
          <button
            aria-expanded={save}
            disabled={!ready}
            onClick={() => setSave(!save)}
          >
            Save a local version
          </button>
        </section>
      </div>
      <section className="relay-panel">
        <h3>Match VR Pairs</h3>
        <p>
          Matches the canonical registered private root only. Pair names and
          legacy Hub IDs are not used.
        </p>
        {matches.isFetching && (
          <p role="status">Matching the selected project…</p>
        )}
        {matches.isError && <ReadFailure error={matches.error} />}
        {available && (
          <>
            {!pairs.length && (
              <p>
                {available.unavailableRoots
                  ? "No confirmed Pair match; some VR roots could not be resolved."
                  : "Not paired in VR. Local version diagnostics are still available."}
              </p>
            )}
            {available.unavailableRoots > 0 && (
              <p role="status">
                Partial registry coverage: {available.unavailableRoots}{" "}
                unresolved private roots.
              </p>
            )}
            {pairs.length > 1 && (
              <label className="relay-field">
                Pair{" "}
                <select
                  value={pair?.id ?? ""}
                  onChange={(e) => setPairId(e.target.value)}
                >
                  <option value="">Select a Pair</option>
                  {pairs.map((item) => (
                    <option value={item.id} key={item.id}>
                      {item.name} · {item.gitRoot}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <Evidence
              source="VR local Pair registry"
              at={matches.dataUpdatedAt}
            />
          </>
        )}
      </section>
      {ready && pair ? (
        <div className="relay-main" key={pair.id}>
          <PairDiagnostics
            project={project}
            pair={pair}
            showAccount={showAccount}
          />
          <DesktopHandoff project={project} pair={pair} />
          <DesktopAuthor
            project={project}
            pair={pair}
            manageTemplates={manageTemplates}
            onApplied={() => {
              void queryClient.resetQueries({
                queryKey: queryKeys.relay.pair(
                  project.id,
                  project.path,
                  pair.id,
                ),
                exact: true,
              });
            }}
          />
          <section className="relay-panel">
            <button
              aria-expanded={excludeFor === pair.id}
              onClick={() =>
                setExcludeFor(excludeFor === pair.id ? "" : pair.id)
              }
            >
              Exclude a private directory
            </button>
            {excludeFor === pair.id && (
              <VrExcludePreview
                pair={pair}
                relayProjectId={project.id}
                writeBlocked={!!blocked}
                writeAttempt={(scope) =>
                  writes.begin({
                    projectId: project.id,
                    projectName: project.name,
                    pairName: pair.name,
                    action: "exclude",
                    scope,
                  })
                }
                onApplied={(profile) => {
                  queryClient.setQueryData<RelayReadMap["pairs"]>(
                    pairsKey,
                    (old) =>
                      old && {
                        ...old,
                        pairs: old.pairs.map((item) =>
                          item.id === pair.id
                            ? { ...item, profileId: profile.id }
                            : item,
                        ),
                      },
                  );
                }}
              />
            )}
          </section>
        </div>
      ) : (
        <div className="relay-boundaries">
          <section className="relay-panel relay-boundary relay-git">
            <h3>Git working tree</h3>
            <p>No confirmed Pair selected.</p>
          </section>
          <section className="relay-panel relay-boundary relay-remote">
            <h3>Remote repository</h3>
            <p>Remote identity not checked.</p>
          </section>
        </div>
      )}
      {ready && access && (
        <section className="relay-panel">
          <AcfContextPanel projectId={project.id} />
        </section>
      )}
      {ready && catalog && (
        <section className="relay-panel">
          <DesktopCatalog projectId={project.id} />
        </section>
      )}
      {ready && save && (
        <section className="relay-panel">
          <VvSavePreviewPanel
            projectId={project.id}
            projectPath={project.path}
            writeBlocked={!!blocked}
            writeAttempt={(scope) =>
              writes.begin({
                projectId: project.id,
                projectName: project.name,
                action: "archive",
                scope,
              })
            }
          />
        </section>
      )}
      <section className="relay-panel">
        <button aria-expanded={risk} onClick={() => setRisk(!risk)}>
          Open command assessment
        </button>
      </section>
      {risk && <DesktopRisk />}
      <p>
        Existing entries remain separate:{" "}
        <Link to="/project-center" search={{ projectId: project.id }}>
          Project Center
        </Link>{" "}
        · <Link to="/pairs">Pair settings</Link>.
      </p>
    </div>
  );
}
