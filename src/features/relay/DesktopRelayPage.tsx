import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useEffect, useRef, useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useProjectContext } from "../projects/useProjectContext";
import { DesktopDesk, ReadFailure } from "./DesktopDesk";
import { DesktopAccounts, DesktopJournal, DesktopTools } from "./DesktopViews";
import "./relay.css";

const views = ["desk", "journal", "tools", "accounts"] as const;
type View = (typeof views)[number];

export function DesktopRelayPage({ openMock }: { openMock: () => void }) {
  const { t } = useI18n();
  const navigate = useNavigate({ from: "/relay" });
  const {
    requestedId,
    project,
    query: detail,
  } = useProjectContext({ routeOnly: true });
  const [view, setView] = useState<View>("desk");
  const [find, setFind] = useState("");
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(1);
  const [account, setAccount] = useState("");
  const [accountTab, setAccountTab] = useState<"accounts" | "authors">(
    "accounts",
  );
  const [assistant, setAssistant] = useState(true);
  const searchInput = useRef<HTMLInputElement>(null);
  const focusSearch = useRef(false);
  useEffect(() => {
    if (view === "desk" && focusSearch.current) {
      focusSearch.current = false;
      searchInput.current?.focus();
    }
  }, [view]);
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (searchInput.current) searchInput.current.focus();
        else {
          focusSearch.current = true;
          setView("desk");
        }
      }
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, []);
  const projectQuery = {
    page,
    pageSize: 25,
    search,
    hidden: false,
    sort: "name",
  } as const;
  const projects = useQuery({
    queryKey: queryKeys.projects.list(projectQuery),
    enabled: view === "desk",
    queryFn: () => ipc.projects.list(projectQuery).then(unwrapResult),
  });
  const items = projects.data?.items ?? [];
  const display =
    project && !items.some((item) => item.id === project.id)
      ? [project, ...items]
      : items;
  return (
    <div className="relay-page">
      <header className="relay-header">
        <div>
          <p className="relay-kicker">VIBEHUB / RELAY</p>
          <h1>Relay</h1>
          <p>
            Desktop · Registered local data · Reviewed local changes ·
            GitHub.com identity checks only with explicit consent
          </p>
        </div>
        <div className="relay-row">
          <button onClick={openMock}>Open offline simulation</button>
          <Link to="/settings">{t("settings")}</Link>
        </div>
      </header>
      <nav className="relay-row relay-tabs" aria-label="Relay navigation">
        {views.map((id) => (
          <button
            key={id}
            aria-pressed={id === view}
            onClick={() => setView(id)}
          >
            {t(`relay.${id}`)}
          </button>
        ))}
      </nav>
      {view === "desk" && (
        <section
          className="relay-panel relay-context"
          aria-label="Project context"
        >
          <form
            className="relay-row"
            onSubmit={(e) => {
              e.preventDefault();
              setSearch(find.trim());
              setPage(1);
            }}
          >
            <label>
              Find registered projects{" "}
              <input
                ref={searchInput}
                value={find}
                onChange={(e) => setFind(e.target.value)}
              />
            </label>
            <kbd>Ctrl/⌘ K</kbd>
            <button>{t("relay.search")}</button>
          </form>
          {projects.isPending && (
            <p role="status">Reading the registered project index…</p>
          )}
          {projects.isError && <ReadFailure error={projects.error} />}
          <div className="relay-row">
            <label>
              {t("relay.project")}{" "}
              <select
                value={
                  display.some((item) => item.id === requestedId)
                    ? requestedId
                    : ""
                }
                onChange={(e) => {
                  void navigate({
                    search: { projectId: e.target.value || undefined },
                  });
                }}
              >
                <option value="">Select a project</option>
                {display.map((item) => (
                  <option key={item.id} value={item.id}>
                    {item.favorite ? "★ " : ""}
                    {item.name} · {item.path}
                  </option>
                ))}
              </select>
            </label>
            <button
              disabled={page === 1 || projects.isPending}
              onClick={() => setPage(page - 1)}
            >
              Previous projects
            </button>
            <button
              disabled={
                !projects.data ||
                page * projectQuery.pageSize >= projects.data.total
              }
              onClick={() => setPage(page + 1)}
            >
              More projects
            </button>
          </div>
          {projects.isSuccess && projects.data.total === 0 && (
            <p>
              {search
                ? "No registered projects match this search."
                : "No visible registered projects. Open "}
              <Link to="/projects">Projects</Link> or{" "}
              <Link to="/workspaces">Workspaces</Link>.
            </p>
          )}
          {requestedId && detail.isPending && (
            <p role="status">Validating selected project…</p>
          )}
          {requestedId && detail.isError && (
            <ReadFailure error={detail.error} />
          )}
          {detail.isSuccess && !project && (
            <p role="alert">
              The requested project is hidden. Choose a visible project.
            </p>
          )}
        </section>
      )}
      <div className="relay-body">
        <div className="relay-main">
          {view === "desk" &&
            (project ? (
              <DesktopDesk
                key={`${project.id}:${project.path}`}
                project={project}
                showAccount={(alias) => {
                  setAccount(alias);
                  setAccountTab("accounts");
                  setView("accounts");
                }}
                manageTemplates={() => {
                  setAccountTab("authors");
                  setView("accounts");
                }}
              />
            ) : (
              <section className="relay-panel">
                <h2>Select a registered project</h2>
                <p>
                  Local archive and authorization diagnostics do not require a
                  Git Pair or service account.
                </p>
              </section>
            ))}
          {view === "tools" && <DesktopTools />}
          {view === "accounts" && (
            <DesktopAccounts
              initialTab={accountTab}
              selected={account}
              select={setAccount}
              back={() => setView("desk")}
            />
          )}
          {view === "journal" && <DesktopJournal projectId={project?.id} />}
        </div>
        <aside
          className="relay-panel relay-assistant"
          aria-label="Configuration assistant"
        >
          <button
            aria-expanded={assistant}
            onClick={() => setAssistant(!assistant)}
          >
            Configuration assistant {assistant ? "−" : "+"}
          </button>
          {assistant && (
            <>
              <p>
                Scope:{" "}
                {view === "desk"
                  ? (project?.name ?? "No project")
                  : view === "accounts"
                    ? account || "Local account directory"
                    : t(`relay.${view}`)}
                .
              </p>
              <p>
                Desktop diagnostics are triggered by the controls on this page,
                not by chat. Use the offline simulation to try draft
                suggestions.
              </p>
            </>
          )}
        </aside>
      </div>
    </div>
  );
}
