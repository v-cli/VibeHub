import { useEffect, useRef, useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import {
  defaultDraft,
  accounts,
  actions,
  identitySummary,
  projectIds,
  tools,
} from "./mock";
import { Assistant, Desk } from "./RelayDesk";
import { useRelaySession } from "./RelaySession";
import { Accounts, accountIds, includes, Journal, Tools } from "./RelayViews";
import type { AccountId, Action, Draft, ProjectId } from "./types";
import { RelayHeader, RelayHeading, type RelayView } from "./RelayWorkbench";
const actionIds = [
  "handoff",
  "exclude",
  "archive",
  "catalog",
  "access",
  "risk",
  "identity",
] as const;

export function RelayPage({ closeMock }: { closeMock?: () => void }) {
  const { t } = useI18n();
  const [state, send] = useRelaySession();
  const [view, setView] = useState<RelayView>("desk");
  const [account, setAccount] = useState<AccountId>();
  const [replacement, setReplacement] = useState<Draft>();
  const [favorites, setFavorites] = useState<ProjectId[]>(["Lumen"]);
  const [recent, setRecent] = useState<ProjectId[]>(["Lumen"]);
  const [query, setQuery] = useState("");
  const [toolQuery, setToolQuery] = useState("");
  const [assistantKey, setAssistantKey] = useState(0);
  const dialog = useRef<HTMLDialogElement>(null);
  const p = state.projects[state.selected];
  const s = state.sessions[state.selected];
  function show(next: RelayView) {
    if (next !== "desk") {
      send({ type: "cancel" });
      setReplacement(undefined);
    }
    setView(next);
  }
  function openProject(project: ProjectId, remote?: string) {
    send({ type: "select", project, remote });
    setReplacement(undefined);
    setRecent((old) => [project, ...old.filter((id) => id !== project)]);
    show("desk");
  }
  function openAccounts(id?: AccountId) {
    setAccount(id);
    show("accounts");
  }
  function focusOn(id: string) {
    window.requestAnimationFrame(() => document.getElementById(id)?.focus());
  }
  function adopt(draft: Draft) {
    show("desk");
    if (s.draft) {
      setReplacement(draft);
      focusOn("relay-replacement");
      return;
    }
    send({ type: "draft", draft });
    focusOn("relay-draft");
  }
  function start(kind: Action) {
    adopt(defaultDraft(kind, p));
  }
  function configure() {
    adopt({ kind: "bind", direction: "push" });
  }
  function matchesProject(id: ProjectId) {
    const candidate = state.projects[id];
    return includes(
      query,
      id,
      candidate.domain,
      actions[candidate.goal],
      ...Object.entries(candidate.remotes).flatMap(([name, r]) => [
        r.repo,
        name,
        identitySummary(candidate, name),
        ...[r.fetch, r.push].flatMap((a) =>
          a ? [accounts[a].label, accounts[a].login, accounts[a].status] : [],
        ),
      ]),
      ...{
        Lumen: ["scratch", "ready for review"],
        Orbit: ["conflict", "metro"],
        Tern: ["scoped access", "grant"],
        Ember: ["missing zip"],
        Quartz: ["capability missing", "analyze"],
        Harbor: ["push unbound"],
        Sprout: ["private only", "no pair"],
      }[id],
    );
  }
  const sortedProjects = [...new Set([...favorites, ...recent, ...projectIds])];
  function openFind() {
    setQuery("");
    if (!dialog.current?.open) dialog.current?.showModal();
  }
  function choose(run: () => void) {
    dialog.current?.close();
    run();
  }
  useEffect(() => {
    function onShortcut(event: KeyboardEvent) {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (!dialog.current?.open) {
          setQuery("");
          dialog.current?.showModal();
        }
      }
    }
    window.addEventListener("keydown", onShortcut);
    return () => {
      window.removeEventListener("keydown", onShortcut);
      send({ type: "cancel" });
    };
  }, [send]);
  return (
    <div className="relay-page">
      <RelayHeader
        view={view}
        select={show}
        actions={
          <>
            <button onClick={openFind}>
              {t("relay.find")} <kbd>Ctrl/⌘ K</kbd>
            </button>
            {closeMock && (
              <button onClick={closeMock}>Return to desktop Relay</button>
            )}
          </>
        }
      />
      <div className="relay-body">
        <main key={view} className="relay-main relay-content">
          <RelayHeading
            title={
              view === "desk" ? t("relay.handoffDesk") : t(`relay.${view}`)
            }
            mode={t("relay.demo")}
          >
            {view === "desk" && t("relay.deskDescription")}
          </RelayHeading>
          {(view === "desk" || view === "journal") && (
            <section
              className="relay-panel relay-context"
              aria-label="Project context"
            >
              <div className="relay-row">
                <label>
                  {t("relay.project")}{" "}
                  <select
                    value={p.id}
                    onChange={(e) => {
                      const project = e.target.value as ProjectId;
                      if (view === "journal") {
                        send({ type: "select", project });
                        setRecent((old) => [
                          project,
                          ...old.filter((id) => id !== project),
                        ]);
                      } else openProject(project);
                    }}
                  >
                    {sortedProjects.map((id) => (
                      <option key={id} value={id}>
                        {favorites.includes(id) ? "★ " : ""}
                        {id}
                      </option>
                    ))}
                  </select>
                </label>
                <button
                  aria-pressed={favorites.includes(p.id)}
                  onClick={() =>
                    setFavorites((old) =>
                      old.includes(p.id)
                        ? old.filter((id) => id !== p.id)
                        : [...old, p.id],
                    )
                  }
                >
                  {t("relay.favorite")}
                </button>
                <span>
                  Pair: <strong>{p.pair ?? "—"}</strong> · {t("relay.branch")}:{" "}
                  <strong>{p.branch ?? "—"}</strong>
                </span>
                {Object.keys(p.remotes).length > 0 ? (
                  <label>
                    Remote{" "}
                    <select
                      value={s.remote}
                      onChange={(e) => {
                        setReplacement(undefined);
                        send({ type: "remote", remote: e.target.value });
                      }}
                    >
                      {Object.keys(p.remotes).map((name) => (
                        <option key={name}>{name}</option>
                      ))}
                    </select>
                  </label>
                ) : (
                  <span>Remote: —</span>
                )}
                {s.remote && view === "desk" ? (
                  <button onClick={configure}>
                    {identitySummary(p, s.remote)}
                  </button>
                ) : (
                  <strong>{identitySummary(p, s.remote)}</strong>
                )}
              </div>
            </section>
          )}
          {replacement && (
            <section
              className="relay-panel"
              id="relay-replacement"
              tabIndex={-1}
              role="alert"
            >
              <p>
                Replace the unfinished {p.id} draft with “
                {actions[replacement.kind]}”?
              </p>
              <div className="relay-row">
                <button
                  onClick={() => {
                    send({ type: "draft", draft: replacement });
                    setReplacement(undefined);
                    focusOn("relay-draft");
                  }}
                >
                  Replace draft
                </button>
                <button onClick={() => setReplacement(undefined)}>
                  Keep current draft
                </button>
              </div>
            </section>
          )}
          {view === "desk" && (
            <Desk
              key={p.id}
              start={start}
              configure={configure}
              openAccounts={openAccounts}
              openJournal={() => show("journal")}
            />
          )}
          {view === "journal" && <Journal state={state} />}
          {view === "tools" && (
            <Tools
              key={toolQuery}
              initialQuery={toolQuery}
              state={state}
              scan={() => send({ type: "scan", now: Date.now() })}
            />
          )}
          {view === "accounts" && (
            <Accounts
              state={state}
              selected={account}
              onSelect={setAccount}
              back={() => show("desk")}
              openProject={openProject}
            />
          )}
          <details className="relay-panel relay-demo">
            <summary>{t("relay.controls")}</summary>
            <p>These controls modify only the memory of this demo.</p>
            <div className="relay-row">
              <button onClick={() => send({ type: "drift" })}>
                Simulate dependency drift
              </button>
              <button
                aria-pressed={state.fault === "readback"}
                onClick={() => send({ type: "fault" })}
              >
                Fail next readback
              </button>
              <button
                onClick={() => {
                  send({ type: "reset" });
                  setView("desk");
                  setReplacement(undefined);
                  setAccount(undefined);
                  setToolQuery("");
                  setAssistantKey((key) => key + 1);
                  setFavorites(["Lumen"]);
                  setRecent(["Lumen"]);
                }}
              >
                Reset simulation
              </button>
            </div>
          </details>
        </main>
        <Assistant
          key={assistantKey}
          scope={view}
          account={account}
          adopt={adopt}
        />
      </div>
      <dialog
        className="relay-panel relay-find"
        ref={dialog}
        aria-labelledby="relay-find-title"
      >
        <div className="relay-row">
          <h2 id="relay-find-title">{t("relay.find")}</h2>
          <button onClick={() => dialog.current?.close()}>
            {t("relay.close")}
          </button>
        </div>
        <label className="relay-field">
          {t("relay.search")}{" "}
          <input value={query} onChange={(e) => setQuery(e.target.value)} />
        </label>
        <h3>{t("projects")}</h3>
        <div className="relay-row">
          {sortedProjects.filter(matchesProject).map((id) => (
            <button key={id} onClick={() => choose(() => openProject(id))}>
              {favorites.includes(id) ? "★ " : ""}
              {id}
            </button>
          ))}
        </div>
        <h3>{t("relay.accounts")}</h3>
        <div className="relay-row">
          {accountIds
            .filter((id) =>
              includes(query, accounts[id].label, accounts[id].login),
            )
            .map((id) => (
              <button key={id} onClick={() => choose(() => openAccounts(id))}>
                {accounts[id].label}
              </button>
            ))}
        </div>
        <h3>{t("relay.actions")}</h3>
        <div className="relay-row">
          {actionIds
            .filter((kind) => includes(query, actions[kind]))
            .map((kind) => (
              <button key={kind} onClick={() => choose(() => start(kind))}>
                {actions[kind]}
              </button>
            ))}
        </div>
        <h3>{t("tools")}</h3>
        <div className="relay-row">
          {tools
            .filter((tool) => includes(query, tool.name, tool.capability))
            .map((tool) => (
              <button
                key={tool.name}
                onClick={() =>
                  choose(() => {
                    show("tools");
                    setToolQuery(tool.name);
                  })
                }
              >
                {tool.name}
              </button>
            ))}
        </div>
      </dialog>
    </div>
  );
}
