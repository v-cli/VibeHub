import { useQuery } from "@tanstack/react-query";
import { Link, useLocation, useNavigate } from "@tanstack/react-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useProjectContext } from "../projects/useProjectContext";
import { DesktopDesk, ReadFailure } from "./DesktopDesk";
import { DesktopAccounts, DesktopJournal, DesktopTools } from "./DesktopViews";
import { RelayHeader, RelayHeading, type RelayView } from "./RelayWorkbench";

export function DesktopRelayPage({ openMock }: { openMock: () => void }) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const relayPath = useLocation({
    select: ({ pathname }) =>
      pathname.replace(/\/+$/, "") === "/relay" ? "/relay" : "/",
  });
  const {
    requestedId,
    project,
    query: detail,
  } = useProjectContext({ routeOnly: true });
  const [view, setView] = useState<RelayView>("desk");
  const [find, setFind] = useState("");
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(1);
  const [account, setAccount] = useState("");
  const [accountTab, setAccountTab] = useState<"accounts" | "authors">(
    "accounts",
  );
  const [contextOpen, setContextOpen] = useState(true);
  const searchInput = useRef<HTMLInputElement>(null);
  const focusSearch = useRef(false);
  const findProjects = useCallback(() => {
    if (searchInput.current) searchInput.current.focus();
    else {
      focusSearch.current = true;
      setView("desk");
    }
  }, []);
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
        findProjects();
      }
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [findProjects]);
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
      <RelayHeader
        view={view}
        select={setView}
        actions={
          <button onClick={findProjects}>
            {t("relay.findProjects")} <kbd>Ctrl/⌘ K</kbd>
          </button>
        }
      />
      <div className="relay-body">
        <main key={view} className="relay-main relay-content">
          <RelayHeading
            title={
              view === "desk" ? t("relay.handoffDesk") : t(`relay.${view}`)
            }
            mode="VibeHub / Relay"
          >
            {view === "desk" && t("relay.deskDescription")}
          </RelayHeading>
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
                  {t("relay.findProjects")}{" "}
                  <input
                    ref={searchInput}
                    value={find}
                    onChange={(e) => setFind(e.target.value)}
                  />
                </label>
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
                        to: relayPath,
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
                  {search ? (
                    "No registered projects match this search."
                  ) : (
                    <>
                      No visible registered projects. Open{" "}
                      <Link to="/projects">{t("projects")}</Link> or{" "}
                      <Link to="/workspaces">{t("workspaces")}</Link>.
                    </>
                  )}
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
              <section className="relay-pass">
                <p className="relay-kicker">Relay Pass · Desktop</p>
                <h2>Select a registered project</h2>
                <p>
                  Start with a registered local project. A Git Pair or service
                  account is not required to inspect local archives or source
                  access.
                </p>
                <Link className="relay-primary" to="/projects">
                  {t("relay.manageProjects")}
                </Link>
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
        </main>
        <aside
          className="relay-assistant"
          aria-label={t("relay.workspaceContext")}
        >
          <button
            aria-expanded={contextOpen}
            onClick={() => setContextOpen(!contextOpen)}
          >
            {t("relay.workspaceContext")} {contextOpen ? "−" : "+"}
          </button>
          {contextOpen && (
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
                Desktop · Registered local data · Reviewed local changes ·
                GitHub.com identity checks only with explicit consent
              </p>
              <button onClick={openMock}>Open offline simulation</button>
            </>
          )}
        </aside>
      </div>
    </div>
  );
}
