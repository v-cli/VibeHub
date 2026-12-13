import { useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { accounts, actions, authors, tools, uses } from "./mock";
import type { AccountId, Entry, ProjectId, RelayState } from "./types";

export const accountIds = Object.keys(accounts) as AccountId[];
export const includes = (needle: string, ...haystack: string[]) =>
  haystack.join(" ").toLowerCase().includes(needle.trim().toLowerCase());
const outcomes = [
  "checked",
  "blocked",
  "pending",
  "done",
  "stale",
  "unknown",
] as const;
const readableOutcome: Record<Entry["result"]["outcome"], string> = {
  ready: "Ready",
  checked: "Checked",
  blocked: "Blocked",
  pending: "Pending review",
  done: "Completed",
  stale: "Invalidated",
  unknown: "Result unknown",
};

export function Journal({ state }: { state: RelayState }) {
  const { t } = useI18n();
  const [all, setAll] = useState(false);
  const [account, setAccount] = useState("");
  const [direction, setDirection] = useState("");
  const [category, setCategory] = useState("");
  const [outcome, setOutcome] = useState("");
  const entries = state.entries.filter(
    (e) =>
      (all || e.project === state.selected) &&
      (!account || e.accounts.includes(account as AccountId)) &&
      (!direction || e.direction === direction) &&
      (!category || e.draft === category) &&
      (!outcome || e.result.outcome === outcome),
  );
  return (
    <section className="relay-panel">
      <h2>{t("relay.journal")}</h2>
      <p>
        Session only · Complete coverage of this simulation, not of real
        projects.
      </p>
      <div className="relay-row">
        <label>
          Scope{" "}
          <select
            value={all ? "all" : "current"}
            onChange={(e) => setAll(e.target.value === "all")}
          >
            <option value="current">Current project</option>
            <option value="all">All projects</option>
          </select>
        </label>
        <label>
          Account{" "}
          <select value={account} onChange={(e) => setAccount(e.target.value)}>
            <option value="">All accounts</option>
            {accountIds.map((id) => (
              <option key={id} value={id}>
                {accounts[id].label}
              </option>
            ))}
          </select>
        </label>
        <label>
          Direction{" "}
          <select
            value={direction}
            onChange={(e) => setDirection(e.target.value)}
          >
            <option value="">Any direction</option>
            <option value="fetch">Fetch</option>
            <option value="push">Push</option>
          </select>
        </label>
        <label>
          Category{" "}
          <select
            value={category}
            onChange={(e) => setCategory(e.target.value)}
          >
            <option value="">Any category</option>
            {Object.entries(actions).map(([key, label]) => (
              <option key={key} value={key}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label>
          Result{" "}
          <select value={outcome} onChange={(e) => setOutcome(e.target.value)}>
            <option value="">Any result</option>
            {outcomes.map((o) => (
              <option key={o} value={o}>
                {readableOutcome[o]}
              </option>
            ))}
          </select>
        </label>
      </div>
      {entries.length ? (
        <ul className="relay-list">
          {entries.map((e) => (
            <li key={e.id}>
              <details>
                <summary>
                  {e.project ?? "Device"}
                  {e.remote ? ` / ${e.remote}` : ""} · {actions[e.draft]} ·{" "}
                  {readableOutcome[e.result.outcome]}
                </summary>
                <p>{e.result.summary}</p>
                <p>
                  Mock readout ·{" "}
                  <time dateTime={new Date(e.at).toISOString()}>
                    {new Date(e.at).toLocaleString()}
                  </time>
                  {e.previewAt === undefined
                    ? ""
                    : ` · Preview: ${new Date(e.previewAt).toLocaleTimeString()}`}
                  {e.reviewedAt === undefined
                    ? ""
                    : ` · Final review: ${new Date(e.reviewedAt).toLocaleTimeString()}`}
                </p>
                {!!e.accounts.length && (
                  <p>
                    {e.direction === "push"
                      ? "Push"
                      : e.direction === "fetch"
                        ? "Fetch"
                        : "Accounts"}
                    :{" "}
                    {e.accounts
                      .map((id) => accounts[id].label)
                      .join(e.direction ? " → " : ", ")}
                  </p>
                )}
                {e.previewFacts && (
                  <details>
                    <summary>Reviewed scope</summary>
                    <ul>
                      {e.previewFacts.map((fact, i) => (
                        <li key={i}>{fact}</li>
                      ))}
                    </ul>
                  </details>
                )}
                <ol>
                  {e.steps.map((step) => (
                    <li key={step}>{step}</li>
                  ))}
                </ol>
                <ul>
                  {e.result.facts.map((fact, i) => (
                    <li key={i}>{fact}</li>
                  ))}
                </ul>
              </details>
            </li>
          ))}
        </ul>
      ) : (
        <p>No matching session events.</p>
      )}
    </section>
  );
}

export function Accounts({
  state,
  selected,
  onSelect,
  back,
  openProject,
}: {
  state: RelayState;
  selected?: AccountId;
  onSelect: (id?: AccountId) => void;
  back: () => void;
  openProject: (project: ProjectId, remote: string) => void;
}) {
  const { t } = useI18n();
  const [tab, setTab] = useState<"service" | "authors" | "integrations">(
    "service",
  );
  const [query, setQuery] = useState("");
  const references = selected ? uses(state, selected) : [];
  const tally = (id: AccountId) => {
    const refs = uses(state, id);
    return `${new Set(refs.map((r) => r.project)).size} projects / ${new Set(refs.map((r) => `${r.project}/${r.remote}`)).size} remotes / ${refs.length} directions`;
  };
  return (
    <section className="relay-panel">
      <h2>{t("relay.accounts")}</h2>
      <p>
        Shared mock directory · Account bindings do not grant repository
        permission.
      </p>
      <div className="relay-row">
        {(["service", "authors", "integrations"] as const).map((id, i) => (
          <button
            key={id}
            aria-pressed={tab === id}
            onClick={() => {
              setTab(id);
              setQuery("");
            }}
          >
            {["Service accounts", "Git authors", "Integrations"][i]}
          </button>
        ))}
        <button onClick={back}>Back to {state.selected}</button>
      </div>
      {tab !== "integrations" && (
        <label className="relay-field">
          Search directory{" "}
          <input value={query} onChange={(e) => setQuery(e.target.value)} />
        </label>
      )}
      {tab === "service" && (
        <div className={`relay-split ${selected ? "has-detail" : ""}`}>
          <ul
            className="relay-list relay-directory"
            aria-label="Service accounts"
          >
            {accountIds
              .filter((id) =>
                includes(
                  query,
                  accounts[id].label,
                  accounts[id].login,
                  "github.com",
                ),
              )
              .map((id) => (
                <li key={id}>
                  <button
                    aria-pressed={selected === id}
                    onClick={() => onSelect(id)}
                  >
                    {accounts[id].label} · @{accounts[id].login}
                    <small>{tally(id)}</small>
                  </button>
                </li>
              ))}
          </ul>
          {selected && (
            <div className="relay-detail">
              <button onClick={() => onSelect(undefined)}>
                Back to directory
              </button>
              <h3>
                {accounts[selected].label} · @{accounts[selected].login}
              </h3>
              <p>
                GitHub.com HTTPS · Mock subject: <code>gh-demo-{selected}</code>
              </p>
              <p>
                {accounts[selected].status} · No online repository or
                write-permission check.
              </p>
              <h4>Used by</h4>
              <p>{tally(selected)}</p>
              <ul className="relay-list">
                {references.map((r) => (
                  <li key={`${r.project}/${r.remote}/${r.direction}`}>
                    <button onClick={() => openProject(r.project, r.remote)}>
                      {r.project} / {state.projects[r.project].pair} /{" "}
                      {r.remote} · {r.direction === "push" ? "Push" : "Fetch"}
                    </button>
                  </li>
                ))}
              </ul>
              <p>
                {references.length
                  ? "Removal blocked while referenced."
                  : "No references in this simulation."}{" "}
                Account lifecycle is not enabled.
              </p>
            </div>
          )}
        </div>
      )}
      {tab === "authors" && (
        <ul className="relay-list">
          {Object.entries(authors)
            .filter(([, a]) => includes(query, a.label, a.name, a.email))
            .map(([id, a]) => (
              <li key={id}>
                <strong>{a.label}</strong> · {a.name} &lt;{a.email}&gt;
              </li>
            ))}
        </ul>
      )}
      {tab === "integrations" && (
        <ul>
          <li>
            GitHub.com HTTPS · Simulated records and per-direction binding only.
          </li>
          <li>GitLab · Not integrated.</li>
          <li>
            Claude Code and Codex · Sessions managed externally; no bindings.
          </li>
        </ul>
      )}
    </section>
  );
}

export function Tools({
  state,
  scan,
  initialQuery,
}: {
  state: RelayState;
  scan: () => void;
  initialQuery: string;
}) {
  const { t } = useI18n();
  const [query, setQuery] = useState(initialQuery);
  const [review, setReview] = useState(false);
  const statusLabel = {
    approved: "Approved sample path",
    candidate: "PATH candidate",
    missing: "Not discovered",
    unchecked: "Not checked",
  };
  return (
    <section className="relay-panel">
      <h2>{t("relay.tools")}</h2>
      <p>
        Discovery is not login or project authorization. No real environment is
        read.
      </p>
      <label className="relay-field">
        Search tools{" "}
        <input value={query} onChange={(e) => setQuery(e.target.value)} />
      </label>
      {review ? (
        <div className="relay-panel">
          <p>
            Scope: nine in-memory inventory entries. Nothing will run or access
            PATH.
          </p>
          <div className="relay-row">
            <button
              className="relay-primary"
              onClick={() => {
                scan();
                setReview(false);
              }}
            >
              Scan tool samples
            </button>
            <button onClick={() => setReview(false)}>Cancel scan</button>
          </div>
        </div>
      ) : (
        <button onClick={() => setReview(true)}>Review scan scope</button>
      )}
      <p role="status">
        {state.scannedAt === undefined
          ? "Inventory not checked"
          : `Last complete mock scan: ${new Date(state.scannedAt).toLocaleString()}`}
      </p>
      {["Agent CLI", "Third-party CLI", "v-cli"].map((group) => {
        const items = tools.filter(
          (tool) =>
            tool.group === group && includes(query, tool.name, tool.capability),
        );
        return items.length ? (
          <div key={group}>
            <h3>{group}</h3>
            <ul className="relay-list">
              {items.map((tool) => (
                <li key={tool.name}>
                  <details>
                    <summary>
                      {tool.name} ·{" "}
                      {state.scannedAt === undefined
                        ? "Not checked"
                        : statusLabel[tool.status]}
                    </summary>
                    <p>{tool.capability}</p>
                    {state.scannedAt !== undefined &&
                    tool.status === "approved" ? (
                      <p>
                        Approved fixture · <code>Mock/bin/{tool.name}</code> ·
                        Version: fixture 1.0 · Health: not run
                      </p>
                    ) : (
                      <p>Version and runtime health not probed.</p>
                    )}
                    <p>
                      {tool.status === "candidate"
                        ? "Approve a trusted path in the existing Tools page before real use."
                        : "See the existing Tools page for local configuration."}
                    </p>
                  </details>
                </li>
              ))}
            </ul>
          </div>
        ) : null;
      })}
    </section>
  );
}
