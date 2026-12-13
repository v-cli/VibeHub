import { Link } from "@tanstack/react-router";
import { useState } from "react";
import {
  accounts,
  accountText,
  actions,
  finalDiff,
  identitySummary,
  inspect,
  pendingResult,
} from "./mock";
import { accountIds } from "./RelayViews";
import { useRelaySession } from "./RelaySession";
import type {
  AccountId,
  Action,
  Change,
  Direction,
  Draft,
  Result,
} from "./types";

export function Changes({
  changes,
  final = false,
}: {
  changes: Change[];
  final?: boolean;
}) {
  if (!changes.length) return <p>No differences in this mock readout.</p>;
  return (
    <ul className="relay-list">
      {changes.map((change) => (
        <li key={change.path}>
          <strong>
            {final
              ? change.before === undefined
                ? "Untracked: "
                : "Unstaged: "
              : ""}
            <code>{change.path}</code>
          </strong>
          <pre>
            {change.before === undefined ? "" : `− ${change.before}\n`}
            {change.after === undefined ? "" : `+ ${change.after}`}
          </pre>
        </li>
      ))}
    </ul>
  );
}
function Readout({ result }: { result: Result }) {
  return (
    <div className="relay-readout" role="status">
      <strong>{result.summary}</strong>
      {!!result.facts.length && (
        <ul>
          {result.facts.map((fact, i) => (
            <li key={i}>{fact}</li>
          ))}
        </ul>
      )}
    </div>
  );
}
function DraftFields({
  draft,
  update,
}: {
  draft: Draft;
  update: (draft: Draft) => void;
}) {
  if (draft.kind === "archive")
    return (
      <div className="relay-row">
        <label>
          Snapshot tag{" "}
          <input
            value={draft.tag}
            maxLength={64}
            onChange={(e) => update({ ...draft, tag: e.target.value })}
          />
        </label>
        <label>
          Note{" "}
          <input
            value={draft.note}
            maxLength={200}
            onChange={(e) => update({ ...draft, note: e.target.value })}
          />
        </label>
      </div>
    );
  if (draft.kind === "exclude" || draft.kind === "risk")
    return (
      <label className="relay-field">
        {draft.kind === "exclude" ? "Directory" : "Command text"}{" "}
        <input
          value={draft.value}
          maxLength={300}
          onChange={(e) => update({ ...draft, value: e.target.value })}
        />
      </label>
    );
  if (draft.kind === "bind")
    return (
      <div className="relay-row">
        <label>
          Direction{" "}
          <select
            value={draft.direction}
            onChange={(e) =>
              update({
                ...draft,
                direction: e.target.value as Direction,
                account: undefined,
              })
            }
          >
            <option value="push">Push</option>
            <option value="fetch">Fetch</option>
          </select>
        </label>
        <label>
          Account{" "}
          <select
            value={draft.account ?? ""}
            onChange={(e) =>
              update({
                ...draft,
                account: (e.target.value || undefined) as AccountId | undefined,
              })
            }
          >
            <option value="">Choose an account</option>
            {accountIds.map((id) => (
              <option key={id} value={id}>
                {accountText(id)}
              </option>
            ))}
          </select>
        </label>
      </div>
    );
  return null;
}

export function Desk({
  start,
  configure,
  openAccounts,
  openJournal,
}: {
  start: (kind: Action) => void;
  configure: () => void;
  openAccounts: (id?: AccountId) => void;
  openJournal: () => void;
}) {
  const [state, send] = useRelaySession();
  const p = state.projects[state.selected];
  const s = state.sessions[state.selected];
  const remote = p.remotes[s.remote];
  const r = state.preview;
  const unknown = pendingResult(state);
  const [check, setCheck] = useState(false);
  const recommended =
    p.id === "Lumen" && p.rules.includes("scratch/") ? "handoff" : p.goal;
  return (
    <>
      <section className="relay-pass">
        <p className="relay-kicker">RELAY PASS · {p.id}</p>
        <h2>
          {unknown
            ? "Verify the last operation"
            : p.pending
              ? "Final diff awaits review"
              : s.draft
                ? actions[s.draft.kind]
                : actions[recommended]}
        </h2>
        <p>
          {p.domain} ·{" "}
          {unknown
            ? "No further writes until the result is verified."
            : p.pending
              ? "The worktree is not an approval to publish."
              : s.draft
                ? "Review the target and scope before using any approval."
                : p.id === "Lumen" && recommended === "exclude"
                  ? "Keep scratch notes private before handing off theme changes."
                  : identitySummary(p, s.remote)}
        </p>
        <div className="relay-row">
          {unknown || p.pending || s.draft ? (
            <a
              className="relay-primary"
              href="#relay-review"
              onClick={(e) => {
                e.preventDefault();
                const review = document.getElementById("relay-review");
                review?.scrollIntoView({ block: "start" });
                review?.focus({ preventScroll: true });
              }}
            >
              {unknown
                ? "See verification"
                : p.pending
                  ? "Open Final diff"
                  : "Continue draft"}
            </a>
          ) : (
            <button
              className="relay-primary"
              onClick={() => start(recommended)}
            >
              {actions[recommended]}
            </button>
          )}
          <button aria-expanded={check} onClick={() => setCheck(!check)}>
            Project check
          </button>
        </div>
      </section>
      {check && (
        <section className="relay-panel">
          <h3>Project check · Mock</h3>
          <ul>
            <li>
              Source authorization:{" "}
              {p.grant ? "One explicit file grant" : "No active mount"}
            </li>
            <li>
              Handoff:{" "}
              {p.pending
                ? "Final diff pending"
                : inspect(p, s.remote, { kind: "handoff" }).summary}
            </li>
            <li>
              Snapshots:{" "}
              {p.snapshots.some((s) => s.state === "missing")
                ? "ZIP missing"
                : "Local store available in mock"}
            </li>
            <li>
              Command assessment:{" "}
              {p.offlineAnalyze
                ? "Offline analyze available"
                : "Offline analyze unavailable"}
            </li>
            <li>
              Remote identity:{" "}
              {remote?.push && remote.push === "legacy"
                ? "Account needs re-verification"
                : identitySummary(p, s.remote)}
            </li>
            <li>
              Tool environment:{" "}
              {state.scannedAt === undefined
                ? "Not scanned"
                : "Mock inventory available"}
            </li>
          </ul>
        </section>
      )}
      <div className="relay-boundaries">
        <section className="relay-panel relay-boundary">
          <h3>Private workspace</h3>
          <code>Private/{p.id}</code>
          <p>{p.grant ? "ACF: existing file grant" : "ACF: no active mount"}</p>
          <button onClick={() => start("access")}>Check source access</button>
        </section>
        <section className="relay-panel relay-boundary">
          <h3>Git working tree</h3>
          {p.pair ? (
            <>
              <code>Git/{p.id}</code>
              <p>
                Pair: {p.pair} · Rules: {p.rules.join(", ") || "None"}
              </p>
              {p.id === "Orbit" && (
                <p>
                  Conflict: <code>routes/metro.json</code>
                </p>
              )}
            </>
          ) : (
            <p>
              No Pair · <Link to="/pairs">Existing Pair settings</Link>
            </p>
          )}
          <button onClick={() => start("handoff")}>Prepare handoff</button>
        </section>
        <section className="relay-panel relay-boundary">
          <h3>Local snapshots</h3>
          <code>Snapshots/{p.id}</code>
          <p>
            {p.snapshots.length} indexed ·{" "}
            {p.snapshots.filter((s) => s.state === "missing").length} missing
            ZIP
          </p>
          <button onClick={() => start("catalog")}>
            Inspect saved versions
          </button>
        </section>
        <section className="relay-panel relay-boundary">
          <h3>Remote repository</h3>
          {remote ? (
            <>
              <code>{remote.repo}</code>
              <p>
                Fetch: {accountText(remote.fetch)}
                <br />
                Push: {accountText(remote.push)}
              </p>
              <p>Permissions not checked online.</p>
              <button onClick={configure}>Configure identity</button>
            </>
          ) : (
            <p>No remote. A local version does not require Git.</p>
          )}
        </section>
      </div>
      <details className="relay-panel" open={s.draft ? true : undefined}>
        <summary>Browse all seven actions</summary>
        <div className="relay-row">
          {(
            [
              "handoff",
              "exclude",
              "archive",
              "catalog",
              "access",
              "risk",
              "identity",
            ] as const
          ).map((kind) => (
            <button key={kind} onClick={() => start(kind)}>
              {actions[kind]}
            </button>
          ))}
        </div>
      </details>
      <div id="relay-review" tabIndex={-1} className="relay-review">
        {unknown && (
          <section className="relay-panel">
            <h3>Readback needed · {unknown.project}</h3>
            <Readout result={unknown.result} />
            {unknown.project === p.id && (
              <button
                className="relay-primary"
                onClick={() => send({ type: "verify", now: Date.now() })}
              >
                Verify simulation result
              </button>
            )}
          </section>
        )}
        {p.pending && (
          <section className="relay-panel">
            <h3>Final diff · {p.id}</h3>
            <p>
              Git index → working tree, including untracked files. No staging,
              commit or push.
            </p>
            <Changes changes={finalDiff(p)} final />
            <button
              className="relay-primary"
              disabled={!!unknown}
              onClick={() => send({ type: "final", now: Date.now() })}
            >
              Record Final diff review
            </button>
          </section>
        )}
        {s.draft && (
          <section
            className="relay-panel"
            id="relay-draft"
            tabIndex={-1}
            aria-label="Draft and review"
          >
            <h3>Draft · {actions[s.draft.kind]}</h3>
            <p>
              {p.id} · Pair: {p.pair ?? "None"}
              {s.remote ? ` · Remote: ${s.remote}` : ""}
            </p>
            {s.draft.kind === "bind" && remote && (
              <>
                <p>
                  Target: {remote.repo} · {identitySummary(p, s.remote)}
                </p>
                <p>
                  Fetch: {accountText(remote.fetch)} · Push:{" "}
                  {accountText(remote.push)}
                </p>
                <p>
                  VR author: {p.author?.name} &lt;{p.author?.email}&gt;
                  <br />
                  Repository author: {p.localAuthor?.name} &lt;
                  {p.localAuthor?.email}&gt;
                </p>
                <button
                  onClick={() => openAccounts(remote.push ?? remote.fetch)}
                >
                  Manage accounts
                </button>
              </>
            )}
            <DraftFields
              draft={s.draft}
              update={(draft) => send({ type: "draft", draft })}
            />
            <div className="relay-row">
              {!r && (
                <button
                  className="relay-primary"
                  onClick={() => send({ type: "inspect", now: Date.now() })}
                >
                  Check scope
                </button>
              )}
              <button onClick={() => send({ type: "draft" })}>
                Discard draft
              </button>
            </div>
            {s.result && (
              <>
                <Readout result={s.result} />
                {!r && (
                  <p>
                    Evidence: in-memory demo
                    {state.entries.find((e) => e.project === p.id)?.at
                      ? ` · ${new Date(state.entries.find((e) => e.project === p.id)!.at).toLocaleTimeString()}`
                      : ""}
                    .
                  </p>
                )}
              </>
            )}
            {r && (
              <div className="relay-approval">
                <h4>
                  Review · {r.project}
                  {r.remote ? ` / ${r.remote}` : ""}
                </h4>
                {r.result.changes && <Changes changes={r.result.changes} />}
                {r.result.changes?.some((c) =>
                  c.path.startsWith("scratch/"),
                ) && (
                  <p>
                    Working notes are included. Add an exclusion first if these
                    should stay private.
                  </p>
                )}
                <p>Mock approval is single-use and expires in five minutes.</p>
                <div className="relay-row">
                  <button
                    className="relay-primary"
                    disabled={!!unknown}
                    onClick={() => send({ type: "confirm", now: Date.now() })}
                  >
                    Confirm simulated changes
                  </button>
                  <button onClick={() => send({ type: "cancel" })}>
                    Cancel review
                  </button>
                </div>
              </div>
            )}
            {s.draft.kind === "identity" && s.result && remote && (
              <button onClick={configure}>Configure identity</button>
            )}
          </section>
        )}
        {!s.draft && s.result && s.result.outcome !== "unknown" && (
          <section className="relay-panel">
            <h3>
              {s.result.outcome === "pending"
                ? "Execution readback"
                : "Latest receipt"}
            </h3>
            <Readout result={s.result} />
          </section>
        )}
      </div>
      <section className="relay-panel">
        <h3>Recent activity · {p.id}</h3>
        {state.entries.some((e) => e.project === p.id) ? (
          <ul>
            {state.entries
              .filter((e) => e.project === p.id)
              .slice(0, 3)
              .map((e) => (
                <li key={e.id}>
                  {actions[e.draft]} · {e.result.summary}
                </li>
              ))}
          </ul>
        ) : (
          <p>No activity in this session.</p>
        )}
        <button onClick={openJournal}>Open Journal</button>
      </section>
    </>
  );
}

export function Assistant({
  scope,
  account,
  adopt,
}: {
  scope: string;
  account?: AccountId;
  adopt: (draft: Draft) => void;
}) {
  const [state, send] = useRelaySession();
  const [open, setOpen] = useState(true);
  const [global, setGlobal] = useState<Record<string, string>>({});
  const [replies, setReplies] = useState<Record<string, string>>({});
  const s = state.sessions[state.selected];
  const project = scope === "desk" || scope === "journal";
  const remote = state.projects[state.selected].remotes[s.remote];
  const prompt = project ? s.prompt : (global[scope] ?? "");
  const reply = project ? s.reply : replies[scope];
  return (
    <aside
      className="relay-panel relay-assistant"
      aria-label="Configuration assistant"
    >
      <button onClick={() => setOpen(!open)} aria-expanded={open}>
        Configuration assistant {open ? "−" : "+"}
      </button>
      {open && (
        <>
          <p>
            {project
              ? `Project / ${state.selected}${s.remote ? ` / ${s.remote}` : ""}`
              : scope === "accounts"
                ? `Accounts / ${account ? accounts[account].label : "directory"}`
                : "Agents & Tools / inventory"}
          </p>
          {project && remote && (
            <p>
              Fetch: {accountText(remote.fetch)}
              <br />
              Push: {accountText(remote.push)}
            </p>
          )}
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (project) send({ type: "suggest" });
              else
                setReplies({
                  ...replies,
                  [scope]:
                    scope === "accounts"
                      ? "Check Used by for a service account. To change a direction, go back to its project and pick the Remote."
                      : "Review the scan scope to inspect the mock tool inventory. No programs will run.",
                });
            }}
          >
            <label className="relay-field">
              What would you like to do?{" "}
              <textarea
                value={prompt}
                maxLength={400}
                onChange={(e) => {
                  const value = e.target.value;
                  if (project) send({ type: "prompt", value });
                  else {
                    setGlobal({ ...global, [scope]: value });
                    setReplies({ ...replies, [scope]: "" });
                  }
                }}
              />
            </label>
            <button disabled={!prompt.trim()}>Suggest a next step</button>
          </form>
          {reply && <p role="status">{reply}</p>}
          {project && s.suggestion && (
            <button onClick={() => adopt(s.suggestion!)}>
              Use this brief: {actions[s.suggestion.kind]}
            </button>
          )}
          <small>Offline suggestions only. No action runs from chat.</small>
        </>
      )}
    </aside>
  );
}
