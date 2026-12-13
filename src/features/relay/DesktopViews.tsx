import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import type { RelayReadMap } from "../../lib/ipc/relay";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { Evidence, ReadFailure } from "./DesktopDesk";
import { ReceiptReadout, useLocalWrites } from "./LocalWrites";
import { DesktopAccountRemoval } from "./DesktopAccountRemoval";
import { DesktopAccountSave } from "./DesktopAccountSave";
import { AuthorTemplates } from "./AuthorTemplates";
import { readDesktop } from "./desktopReads";

export function DesktopTools() {
  const { t } = useI18n();
  const [scope, setScope] = useState(false);
  const [search, setSearch] = useState("");
  const query = useQuery({
    queryKey: queryKeys.relay.tools(),
    enabled: false,
    queryFn: ({ signal }) => readDesktop({ kind: "tools" }, signal),
  });
  const rows =
    query.data?.rows.filter((row) =>
      `${row.name} ${row.id}`
        .toLowerCase()
        .includes(search.trim().toLowerCase()),
    ) ?? [];
  const pathSource = {
    path: "PATH",
    explicit_config: "Approved configuration",
    known_location: "Known installation location",
  };
  return (
    <section className="relay-panel">
      <h2>{t("relay.tools")}</h2>
      <p>
        Discovery checks executable locations and displays the last saved health
        records. It does not run programs, check logins or change approvals.
      </p>
      <p>
        <Link to="/tools">Open CLI Tools and local tool inventory</Link>
      </p>
      <label className="relay-field">
        Search tools{" "}
        <input value={search} onChange={(e) => setSearch(e.target.value)} />
      </label>
      {scope ? (
        <div className="relay-panel">
          <p>
            Scope: Git, GitHub CLI and five v-cli tools, using approved, known
            and PATH locations.
          </p>
          <div className="relay-row">
            <button
              className="relay-primary"
              onClick={() => {
                setScope(false);
                void query.refetch();
              }}
            >
              Read tool inventory
            </button>
            <button onClick={() => setScope(false)}>
              Cancel inventory check
            </button>
          </div>
        </div>
      ) : (
        <button disabled={query.isFetching} onClick={() => setScope(true)}>
          Review discovery scope
        </button>
      )}
      {query.isFetching && <p role="status">Reading tool locations…</p>}
      {query.isError && (
        <>
          <ReadFailure error={query.error} />
          {query.data && (
            <p>The inventory below is from the previous complete read.</p>
          )}
        </>
      )}
      {query.data && (
        <p>
          <Evidence
            source="Local executable inventory"
            at={Date.parse(query.data.checkedAt)}
          />
        </p>
      )}
      <h3>Agent CLI</h3>
      <p>Claude Code and Codex: integration information only; not inspected.</p>
      {!query.data && !query.isFetching && !query.isError && (
        <p>No tool inventory read yet.</p>
      )}
      {(
        [
          ["Third-party CLI", true],
          ["v-cli", false],
        ] as const
      ).map(([group, thirdParty]) => {
        const items = rows.filter(
          (row) => (row.id === "git" || row.id === "gh") === thirdParty,
        );
        return (
          items.length > 0 && (
            <div key={group}>
              <h3>{group}</h3>
              <ul className="relay-list">
                {items.map((row) => {
                  const hasApproved = row.candidates.some(
                    (item) => item.trusted,
                  );
                  const currentProbe =
                    hasApproved &&
                    row.cached?.path &&
                    row.candidates.some(
                      (item) =>
                        item.trusted &&
                        item.executablePath === row.cached?.path,
                    )
                      ? row.cached
                      : undefined;
                  const state = hasApproved
                    ? "Approved candidate"
                    : row.candidates.length
                      ? "Untrusted candidate"
                      : "Not discovered";
                  return (
                    <li key={row.id}>
                      <details>
                        <summary>
                          {row.name} · {state}
                        </summary>
                        <ul>
                          {row.candidates.map((item) => (
                            <li key={item.executablePath}>
                              <code>{item.executablePath}</code> ·{" "}
                              {pathSource[item.source]} ·{" "}
                              {item.trusted
                                ? "Approved by registry policy"
                                : "Not approved; not probed"}
                            </li>
                          ))}
                        </ul>
                        {currentProbe ? (
                          <>
                            <p>
                              Cached health: {currentProbe.health} · Version:{" "}
                              {currentProbe.version ?? "Not reported"}
                            </p>
                            <p>
                              Capabilities:{" "}
                              {currentProbe.capabilities.join(", ") ||
                                "Not recorded"}
                            </p>
                            <Evidence
                              source="Last saved health record"
                              at={Date.parse(currentProbe.checkedAt)}
                            />
                          </>
                        ) : (
                          <p>
                            Version, health and capabilities not checked for an
                            approved current path.
                          </p>
                        )}
                      </details>
                    </li>
                  );
                })}
              </ul>
            </div>
          )
        );
      })}
    </section>
  );
}

export function DesktopAccounts({
  selected,
  select,
  back,
  initialTab,
}: {
  initialTab: "accounts" | "authors";
  selected: string;
  select: (alias: string) => void;
  back: () => void;
}) {
  const { t } = useI18n();
  const [tab, setTab] = useState<"accounts" | "authors" | "integrations">(
    initialTab,
  );
  const [filter, setFilter] = useState("");
  const [accountNotice, setAccountNotice] = useState("");
  const list = useQuery({
    queryKey: queryKeys.relay.directory(),
    enabled: false,
    queryFn: ({ signal }) => readDesktop({ kind: "accounts" }, signal),
  });
  const coverage = useQuery({
    queryKey: queryKeys.relay.coverage(),
    enabled: false,
    queryFn: ({ signal }) => readDesktop({ kind: "identity-coverage" }, signal),
  });
  return (
    <section className="relay-panel">
      <h2>{t("relay.accounts")}</h2>
      <p>
        Git author templates and service accounts are separate. Stored service
        accounts are not proof of online identity or repository permission.
      </p>
      <div className="relay-row">
        <button
          aria-pressed={tab === "accounts"}
          onClick={() => setTab("accounts")}
        >
          Service accounts
        </button>
        <button
          aria-pressed={tab === "authors"}
          onClick={() => setTab("authors")}
        >
          Git authors
        </button>
        <button
          aria-pressed={tab === "integrations"}
          onClick={() => setTab("integrations")}
        >
          Integrations
        </button>
        <button onClick={back}>Back to Desk</button>
      </div>
      {tab === "authors" && <AuthorTemplates />}
      {tab === "integrations" && (
        <p>
          GitHub.com HTTPS: local records and directional routes. GitLab and
          Agent CLI sessions are not integrated.
        </p>
      )}
      {tab === "accounts" && (
        <>
          <div className="relay-row">
            <button
              disabled={list.isFetching}
              onClick={() => void list.refetch()}
            >
              Read service accounts
            </button>
            <button
              disabled={coverage.isFetching}
              onClick={() => void coverage.refetch()}
            >
              Inspect route coverage offline
            </button>
          </div>
          <p>
            Coverage checks all registered VR Pairs locally, not only the
            selected Hub project. It never contacts their Remotes.
          </p>
          {(list.isFetching || coverage.isFetching) && (
            <p role="status">Reading local VR state…</p>
          )}
          {accountNotice && <p role="status">{accountNotice}</p>}
          {!selected && (
            <DesktopAccountSave
              onSaved={(account) => {
                select(account.alias);
                setAccountNotice(
                  "GitHub.com subject verified and account registered. No routes changed; repository permissions were not checked.",
                );
              }}
            />
          )}
          {list.isError && <ReadFailure error={list.error} />}
          {coverage.isError && <ReadFailure error={coverage.error} />}
          {!coverage.isError && !coverage.isFetching && coverage.data && (
            <div role="status">
              <p>
                {coverage.data.inspectedPairs} inspected Pairs ·{" "}
                {coverage.data.orphanedBindings} orphaned bindings in inspected
                Pairs.
              </p>
              {coverage.data.unavailablePairs.length > 0 && (
                <p>
                  Partial coverage. Unavailable Pairs:{" "}
                  {coverage.data.unavailablePairs.join(", ")}.
                </p>
              )}
              <Evidence
                source="VR offline identity list"
                at={coverage.dataUpdatedAt}
              />
            </div>
          )}
          {!list.isError && list.data && (
            <>
              <p>
                <Evidence
                  source="VR local account list"
                  at={list.dataUpdatedAt}
                />
              </p>
              {list.data.length === 0 && <p>No accounts recorded in VR.</p>}
            </>
          )}
          {!list.isError && !list.data && !list.isFetching && (
            <p>Account list not read.</p>
          )}
          <label className="relay-field">
            Filter accounts{" "}
            <input value={filter} onChange={(e) => setFilter(e.target.value)} />
          </label>
          <div className={`relay-split ${selected ? "has-detail" : ""}`}>
            <ul className="relay-list relay-directory">
              {!list.isError &&
                list.data
                  ?.filter((a) =>
                    `${a.alias} ${a.login}`
                      .toLowerCase()
                      .includes(filter.trim().toLowerCase()),
                  )
                  .map((a) => (
                    <li key={a.alias}>
                      <button
                        aria-pressed={selected === a.alias}
                        onClick={() => select(a.alias)}
                      >
                        {a.alias} · @{a.login}
                      </button>
                    </li>
                  ))}
            </ul>
            {selected && (
              <AccountDetail
                key={selected}
                alias={selected}
                close={() => select("")}
                onRemoved={() => {
                  select("");
                  setAccountNotice(
                    "Local account removed and directory read back. No GitHub authorization or CLI login changed.",
                  );
                }}
                onUpdated={(changed) =>
                  setAccountNotice(
                    changed
                      ? "Saved login source updated for the same GitHub.com subject. All routes remain unchanged."
                      : "GitHub.com subject reverified. The local record was unchanged.",
                  )
                }
              />
            )}
          </div>
        </>
      )}
    </section>
  );
}

function AccountDetail({
  alias,
  close,
  onRemoved,
  onUpdated,
}: {
  alias: string;
  close: () => void;
  onRemoved: () => void;
  onUpdated: (changed: boolean) => void;
}) {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: queryKeys.relay.account(alias),
    enabled: false,
    queryFn: ({ signal }) => readDesktop({ kind: "account", alias }, signal),
    gcTime: 0,
  });
  const item = query.isError || query.isFetching ? undefined : query.data;
  return (
    <div className="relay-detail">
      <button onClick={close}>Back to directory</button>
      <h3>{alias}</h3>
      <button disabled={query.isFetching} onClick={() => void query.refetch()}>
        Read stored references
      </button>
      {query.isFetching && <p role="status">Reading references…</p>}
      {query.isError && <ReadFailure error={query.error} />}
      {item && (
        <>
          <p>
            @{item.account.login} · github.com subject {item.account.subject} ·
            not checked online
          </p>
          <h4>Used by</h4>
          <p>
            {new Set(item.bindings.map((b) => b.pairId)).size} registered Pairs
            /{" "}
            {new Set(item.bindings.map((b) => `${b.pairId}/${b.remote}`)).size}{" "}
            remotes / {item.bindings.length} recorded directions.
          </p>
          <p>
            These are recorded references, not proof of valid routes. Inspect
            route coverage for unavailable Pairs.
          </p>
          <ul>
            {item.bindings.map((b) => (
              <li key={`${b.pairId}/${b.remote}/${b.direction}`}>
                {b.pairName} / {b.remote} ·{" "}
                {b.direction === "fetch" ? "Fetch" : "Push"}
              </li>
            ))}
          </ul>
          <Evidence
            source="VR local account details"
            at={query.dataUpdatedAt}
          />
          <DesktopAccountSave
            account={item.account}
            onSaved={(account, changed) => {
              queryClient.setQueryData<RelayReadMap["account"]>(
                queryKeys.relay.account(alias),
                (current) => (current ? { ...current, account } : current),
              );
              onUpdated(changed);
            }}
          />
          <DesktopAccountRemoval alias={alias} onRemoved={onRemoved} />
        </>
      )}
    </div>
  );
}

export function DesktopJournal({ projectId }: { projectId?: string }) {
  const { t } = useI18n();
  const [all, setAll] = useState(false);
  const [status, setStatus] = useState("");
  const { receipts } = useLocalWrites();
  const local = receipts.filter(
    (item) => all || (!!projectId && item.projectId === projectId),
  );
  const tasks = useQuery({
    queryKey: queryKeys.tasks.list(),
    queryFn: () => ipc.tasks.list().then(unwrapResult),
  });
  const entries = tasks.isError
    ? undefined
    : tasks.data?.filter(
        (task) =>
          (all || (projectId && task.projectId === projectId)) &&
          (!status || task.status === status),
      );
  return (
    <section className="relay-panel">
      <h2>{t("relay.journal")}</h2>
      <p>
        Relay receipts are kept in memory for this app session. Existing Hub
        task history is separate; external CLI operations and Relay reads are
        not covered.
      </p>
      <div className="relay-row">
        <label>
          Scope{" "}
          <select
            value={all ? "all" : "current"}
            onChange={(e) => setAll(e.target.value === "all")}
          >
            <option value="current">Current project</option>
            <option value="all">All projects and device</option>
          </select>
        </label>
        <label>
          Task result{" "}
          <select value={status} onChange={(e) => setStatus(e.target.value)}>
            <option value="">Any result</option>
            {[
              "queued",
              "running",
              "waiting_confirmation",
              "succeeded",
              "failed",
              "cancelled",
            ].map((value) => (
              <option key={value}>{value}</option>
            ))}
          </select>
        </label>
      </div>
      {!all && !projectId && <p>Select a project or switch to all projects.</p>}
      {(all || projectId) && (
        <>
          <h3>Relay local receipts</h3>
          {local.length ? (
            <ul className="relay-list">
              {local.map((item) => (
                <li key={item.id}>
                  <ReceiptReadout entry={item} />
                </li>
              ))}
            </ul>
          ) : (
            <p>No Relay writes for this scope in the current session.</p>
          )}
        </>
      )}
      <h3>Hub task history</h3>
      {tasks.isPending && <p role="status">Reading Hub tasks…</p>}
      {tasks.isError && <ReadFailure error={tasks.error} />}
      {(all || projectId) &&
        entries &&
        (entries.length ? (
          <ul className="relay-list">
            {entries.map((item) => (
              <li key={item.id}>
                {item.projectName ??
                  (item.projectId
                    ? "Indexed project"
                    : "Device / unspecified")}{" "}
                · {item.title} · {item.status}
                {item.finishedAt
                  ? ` · ${new Date(item.finishedAt).toLocaleString()}`
                  : ""}
              </li>
            ))}
          </ul>
        ) : (
          <p>No matching Hub tasks in this readout.</p>
        ))}
      <Link to="/tasks">Open Tasks &amp; Audit</Link>
    </section>
  );
}
