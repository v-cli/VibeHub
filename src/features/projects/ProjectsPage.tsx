import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import { Page } from "../../app/pages/DashboardPage";
import {
  Dialog,
  Drawer,
  PathDisplay,
  ProjectKindBadge,
  SearchField,
  StatusTag,
} from "../../app/components/Primitives";
import { useI18n } from "../../lib/i18n/I18nProvider";
import {
  ipc,
  type IndexedProject,
  type ProjectConfigurationInput,
  type ProjectQuery,
  type ProjectSort,
} from "../../lib/ipc";
import { queryKeys } from "../../lib/query/keys";
import type { ApiError } from "../../types/contracts";

const defaultPageSize = 25;
const projectTimestampFormatter = new Intl.DateTimeFormat("en-US", {
  month: "2-digit",
  day: "2-digit",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hour12: true,
});

function formatProjectTimestamp(value: string | null) {
  return value ? projectTimestampFormatter.format(new Date(value)) : "—";
}

type ProjectSortOption =
  "name_asc" | "name_desc" | "modified_desc" | "modified_asc";
type ProjectView = "all" | "star" | "historical" | "hidden";

const projectSorts: Record<
  ProjectSortOption,
  { sort: ProjectSort; descending: boolean }
> = {
  name_asc: { sort: "name", descending: false },
  name_desc: { sort: "name", descending: true },
  modified_desc: { sort: "last_modified", descending: true },
  modified_asc: { sort: "last_modified", descending: false },
};

export function ProjectsPage() {
  const { t } = useI18n();
  const client = useQueryClient();
  const [search, setSearch] = useState("");
  const [root, setRoot] = useState("");
  const [projectView, setProjectView] = useState<ProjectView>("all");
  const [sortOption, setSortOption] = useState<ProjectSortOption>("name_asc");
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(defaultPageSize);
  const [selected, setSelected] = useState<IndexedProject | null>(null);
  const [tab, setTab] = useState("Overview");
  const [refreshSummary, setRefreshSummary] = useState<string | null>(null);
  const [editing, setEditing] = useState<IndexedProject | "add" | null>(null);
  const [projectForm, setProjectForm] = useState<ProjectConfigurationInput>({
    workspaceRootId: "",
    name: "",
    path: "",
  });
  const [projectError, setProjectError] = useState<string | null>(null);
  useEffect(
    () => setPage(1),
    [search, root, projectView, sortOption, pageSize],
  );
  const query: ProjectQuery = useMemo(
    () => ({
      search: search || undefined,
      workspaceRootId: root || undefined,
      favorite: projectView === "star" ? true : undefined,
      hidden: projectView === "hidden" ? true : undefined,
      status: projectView === "historical" ? "missing" : "ready",
      ...projectSorts[sortOption],
      page,
      pageSize,
    }),
    [search, root, projectView, sortOption, page, pageSize],
  );
  const roots = useQuery({
    queryKey: queryKeys.workspaces.list(),
    queryFn: async () => {
      const result = await ipc.workspaces.list();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const projects = useQuery({
    queryKey: queryKeys.projects.list(query),
    queryFn: async () => {
      const result = await ipc.projects.list(query);
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const pages = Math.max(1, Math.ceil((projects.data?.total ?? 0) / pageSize));
  const fullRefresh = useMutation({
    mutationFn: async () => {
      // Fetch roots directly instead of trusting the query cache: this action
      // must use the latest saved depth/excludes/symlink configuration.
      const rootResult = await ipc.workspaces.list();
      if (!rootResult.ok) throw rootResult.error;
      const enabledRoots = rootResult.data.filter((item) => item.enabled);
      const scans = [];
      const failures: ApiError[] = [];
      for (const workspace of enabledRoots) {
        const result = await ipc.workspaces.scan(workspace.id);
        if (result.ok) scans.push(result.data);
        else failures.push(result.error);
      }
      if (failures.length > 0) {
        const first = failures[0];
        throw {
          ...first,
          message: t("ui.workspaceScanSFailed", {
            value1: failures.length,
            value2: first.message,
          }),
        } satisfies ApiError;
      }
      return {
        roots: enabledRoots.length,
        discovered: scans.reduce((total, scan) => total + scan.discovered, 0),
        indexed: scans.reduce((total, scan) => total + scan.indexed, 0),
      };
    },
    onMutate: () => setRefreshSummary(null),
    onSuccess: (result) => {
      setRefreshSummary(
        t("ui.refreshedWorkspaceSDiscoveredIndexed", {
          value1: result.roots,
          value2: result.discovered,
          value3: result.indexed,
        }),
      );
    },
    onError: (error) => {
      const value = error as unknown as ApiError;
      setRefreshSummary(`${value.code}: ${value.message}`);
    },
    onSettled: async () => {
      setPage(1);
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.workspaces.all }),
        client.invalidateQueries({ queryKey: queryKeys.projects.all }),
      ]);
    },
  });
  const favoriteMutation = useMutation({
    mutationFn: ({ id, value }: { id: string; value: boolean }) =>
      ipc.projects.setFavorite(id, value),
    onSuccess: async (result) => {
      if (result.ok) {
        setSelected((old) => (old?.id === result.data.id ? result.data : old));
        await client.invalidateQueries({ queryKey: queryKeys.projects.all });
      }
    },
  });
  const relocate = useMutation({
    mutationFn: ({
      id,
      workspaceRootId,
    }: {
      id: string;
      workspaceRootId: string;
    }) => ipc.projects.relocate(id, workspaceRootId),
    onSuccess: async (result) => {
      if (result.ok) {
        setSelected(result.data);
        await client.invalidateQueries({ queryKey: queryKeys.projects.all });
      }
    },
  });
  const saveProject = useMutation({
    mutationFn: async () => {
      const result =
        editing === "add"
          ? await ipc.projects.add(projectForm)
          : await ipc.projects.update(editing!.id, projectForm);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onMutate: () => setProjectError(null),
    onSuccess: async (value) => {
      setEditing(null);
      setSelected((old) => (old?.id === value.id ? value : old));
      await client.invalidateQueries({ queryKey: queryKeys.projects.all });
    },
    onError: (error) => {
      const value = error as unknown as ApiError;
      setProjectError(`${value.code}: ${value.message}`);
    },
  });
  const initializeProject = useMutation({
    mutationFn: async ({
      project,
      target,
    }: {
      project: IndexedProject;
      target: "git" | "vibeversion";
    }) => {
      const result = await ipc.projects.initialize(project.id, target);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onMutate: () => setProjectError(null),
    onSuccess: async (value) => {
      setEditing(value);
      setSelected((old) => (old?.id === value.id ? value : old));
      await client.invalidateQueries({ queryKey: queryKeys.projects.all });
    },
    onError: (error) => {
      const value = error as unknown as ApiError;
      setProjectError(`${value.code}: ${value.message}`);
    },
  });
  const projectVisibility = useMutation({
    mutationFn: async ({
      project,
      hidden,
    }: {
      project: IndexedProject;
      hidden: boolean;
    }) => {
      const result = hidden
        ? await ipc.projects.hide(project.id)
        : await ipc.projects.restore(project.id);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: async (value) => {
      setSelected((old) => (old?.id === value.id ? null : old));
      await client.invalidateQueries({ queryKey: queryKeys.projects.all });
    },
  });
  function openProjectForm(project?: IndexedProject) {
    setProjectError(null);
    setEditing(project ?? "add");
    setProjectForm(
      project
        ? {
            workspaceRootId: project.workspaceRootId,
            name: project.name,
            path: project.path,
          }
        : {
            workspaceRootId: roots.data?.[0]?.id ?? "",
            name: "",
            path: "",
          },
    );
  }
  const selectedRoot = roots.data?.find(
    (item) => item.id === projectForm.workspaceRootId,
  );
  const canInitializeGit = editing !== "add" && selectedRoot?.type === "git";
  const canInitializeVibeVersion =
    editing !== "add" && selectedRoot?.type === "private";
  const tone = (value: IndexedProject["status"]) =>
    value === "ready" ? "safe" : value === "offline" ? "attention" : "danger";
  return (
    <Page
      title={t("projects")}
      intro={t("projectsIntro")}
      tools={
        <>
          <div className="section-heading project-index-heading">
            <div>
              <h2>{t("ui.projectIndex")}</h2>
              <small>
                {t(
                  "ui.forceRefreshRescansEveryEnabledWorkspaceWithItsLatestSavedConfiguration",
                )}{" "}
              </small>
            </div>
            <div className="project-heading-actions">
              <select
                className="project-view-select"
                aria-label={t("ui.projectView")}
                value={projectView}
                onChange={(event) => {
                  const view = event.target.value as ProjectView;
                  setProjectView(view);
                }}
              >
                <option value="all">{t("filterAll")}</option>
                <option value="star">{t("ui.starred")}</option>
                <option value="historical">{t("ui.missingHistorical")}</option>
                <option value="hidden">{t("ui.hidden")}</option>
              </select>
              <button
                className="secondary-button"
                type="button"
                disabled={fullRefresh.isPending}
                onClick={() => fullRefresh.mutate()}
              >
                {fullRefresh.isPending ? t("ui.refreshing") : t("ui.refresh")}
              </button>
              <button
                className="primary-button"
                type="button"
                onClick={() => openProjectForm()}
              >
                {t("ui.addProject")}{" "}
              </button>
            </div>
          </div>
          <div className="project-filters">
            <div className="project-search-sort">
              <SearchField
                value={search}
                onChange={setSearch}
                label={t("search")}
              />
              <div className="project-filter-selects">
                <select
                  aria-label={t("ProjectsPage.projectSort")}
                  value={sortOption}
                  onChange={(event) =>
                    setSortOption(event.target.value as ProjectSortOption)
                  }
                >
                  <option value="name_asc">{t("ProjectsPage.nameAZ")}</option>
                  <option value="name_desc">{t("ProjectsPage.nameZA")}</option>
                  <option value="modified_desc">
                    {t("ProjectsPage.modifiedNewest")}
                  </option>
                  <option value="modified_asc">
                    {t("ProjectsPage.modifiedOldest")}
                  </option>
                </select>
                <select
                  className="project-workspace-select"
                  aria-label={t("ui.rootFilter")}
                  value={root}
                  onChange={(e) => setRoot(e.target.value)}
                >
                  <option value="">{t("ui.allWorkspaces")}</option>
                  {roots.data?.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>
          </div>
          <div className="project-summary">
            <span>
              {t("ui.showing")} <b>{projects.data?.items.length ?? 0}</b>{" "}
              {t("ui.of")} <b>{projects.data?.total ?? 0}</b>{" "}
              {t("ui.results")}{" "}
            </span>
            <span>
              {t("ui.page")} <b>{page}</b> / {pages}
            </span>
            <span>
              {t("ProjectsPage.sortedBy")}
              {
                {
                  name_asc: t("ProjectsPage.nameAZ"),
                  name_desc: t("ProjectsPage.nameZA"),
                  modified_desc: t("ProjectsPage.modifiedNewest"),
                  modified_asc: t("ProjectsPage.modifiedOldest"),
                }[sortOption]
              }
            </span>
            <label className="project-page-size">
              {t("ui.perPage")}{" "}
              <select
                aria-label={t("ui.projectsPerPage")}
                value={pageSize}
                onChange={(event) => setPageSize(Number(event.target.value))}
              >
                <option value={10}>10</option>
                <option value={25}>25</option>
                <option value={50}>50</option>
                <option value={100}>100</option>
              </select>
            </label>
          </div>
        </>
      }
    >
      {refreshSummary && (
        <div
          className={`workspace-alert ${fullRefresh.isError ? "danger-alert" : ""}`}
          role={fullRefresh.isError ? "alert" : "status"}
        >
          <b>
            {fullRefresh.isError
              ? t("ui.refreshFailed")
              : t("ui.refreshCompleted")}
          </b>
          <span>{refreshSummary}</span>
          <button onClick={() => setRefreshSummary(null)}>×</button>
        </div>
      )}
      {projects.isLoading ? (
        <p>{t("loading")}</p>
      ) : (
        <div className="project-list">
          {projects.data?.items.map((project) => (
            <article className="project-row" key={project.id}>
              <button
                className="favorite-button"
                aria-label={`${project.favorite ? t("ui.unfavorite") : t("ui.favorite")} ${project.name}`}
                onClick={() =>
                  favoriteMutation.mutate({
                    id: project.id,
                    value: !project.favorite,
                  })
                }
              >
                {project.favorite ? "★" : "☆"}
              </button>
              <button
                className="project-main"
                onClick={() => {
                  setSelected(project);
                  setTab("Overview");
                }}
              >
                <span className="project-name">
                  <b>{project.name}</b>
                  <ProjectKindBadge kind={project.kind} />
                  <StatusTag tone={tone(project.status)}>
                    {project.status}
                  </StatusTag>
                </span>
                <PathDisplay path={project.path} />
                <span className="label-row">
                  {project.labels.map((item) => (
                    <small key={item}>{item}</small>
                  ))}
                </span>
              </button>
              <div className="project-times">
                <div className="project-time-labels">
                  <span>{t("modified")}</span>
                  <span>{t("indexed")}</span>
                </div>
                <div className="project-time-values">
                  <time>{formatProjectTimestamp(project.lastModifiedAt)}</time>
                  <time>{formatProjectTimestamp(project.lastIndexedAt)}</time>
                </div>
              </div>
              <div className="project-row-actions">
                <Link
                  className="secondary-button"
                  to="/project-center"
                  search={{ projectId: project.id }}
                >
                  {t("center.open")}
                </Link>
                <button
                  className="secondary-button"
                  type="button"
                  onClick={() => openProjectForm(project)}
                >
                  {t("PairsPage.edit")}{" "}
                </button>
                {project.hidden ? (
                  <button
                    className="secondary-button"
                    type="button"
                    disabled={projectVisibility.isPending}
                    onClick={() =>
                      projectVisibility.mutate({ project, hidden: false })
                    }
                  >
                    {t("ui.restore")}{" "}
                  </button>
                ) : (
                  <button
                    className="danger-button"
                    type="button"
                    disabled={projectVisibility.isPending}
                    onClick={() => {
                      if (
                        window.confirm(
                          t("ui.hideFromProjectsLocalFilesWillNotBeDeleted", {
                            value1: project.name,
                          }),
                        )
                      )
                        projectVisibility.mutate({ project, hidden: true });
                    }}
                  >
                    {t("ui.hide")}{" "}
                  </button>
                )}
              </div>
            </article>
          ))}
        </div>
      )}
      <nav className="pagination" aria-label={t("pagination")}>
        <button disabled={page === 1} onClick={() => setPage(page - 1)}>
          ← {t("previous")}
        </button>
        <span>{t("pageOf", { page, pages })}</span>
        <button disabled={page === pages} onClick={() => setPage(page + 1)}>
          {t("next")} →
        </button>
      </nav>
      <Dialog
        open={editing !== null}
        title={editing === "add" ? t("ui.addProject") : t("ui.editProject")}
        className="project-editor-dialog"
        onClose={() => setEditing(null)}
      >
        <form
          className="workspace-form project-editor"
          onSubmit={(event) => {
            event.preventDefault();
            saveProject.mutate();
          }}
        >
          <label>
            {t("ui.workspace")}{" "}
            <select
              value={projectForm.workspaceRootId}
              disabled={editing !== "add"}
              onChange={(event) =>
                setProjectForm((old) => ({
                  ...old,
                  workspaceRootId: event.target.value,
                  path: "",
                }))
              }
              required
            >
              <option value="">{t("ui.selectWorkspace")}</option>
              {roots.data?.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.name} — {item.path}
                </option>
              ))}
            </select>
          </label>
          <label>
            {t("ui.projectName")}{" "}
            <input
              value={projectForm.name}
              onChange={(event) =>
                setProjectForm((old) => ({ ...old, name: event.target.value }))
              }
              required
            />
          </label>
          <label>
            {t("ui.projectFolder")}{" "}
            <span className="project-path-picker">
              <input
                value={projectForm.path}
                onChange={(event) =>
                  setProjectForm((old) => ({
                    ...old,
                    path: event.target.value,
                  }))
                }
                placeholder={
                  selectedRoot
                    ? `${selectedRoot.path}/specific-subfolder`
                    : t("ui.selectAWorkspaceFirst")
                }
                required
              />
              <button
                className="secondary-button"
                type="button"
                disabled={!selectedRoot}
                onClick={async () => {
                  const folder = await open({
                    directory: true,
                    multiple: false,
                    defaultPath: selectedRoot?.path,
                    title: t("ui.selectAProjectFolderInsideTheWorkspace"),
                  });
                  if (typeof folder === "string")
                    setProjectForm((old) => ({ ...old, path: folder }));
                }}
              >
                {t("ui.browse")}{" "}
              </button>
            </span>
          </label>
          <small className="project-path-hint">
            {t("ui.onlyAnExistingChildFolderUnder")}{" "}
            <b>{selectedRoot?.path ?? t("ui.theSelectedWorkspace")}</b>{" "}
            {t("ui.isAcceptedTheWorkspaceRootItselfNeverChanges")}{" "}
          </small>
          {projectError && (
            <p className="form-error" role="alert">
              {projectError}
            </p>
          )}
          <div className="dialog-actions project-dialog-actions">
            {editing !== "add" &&
              editing &&
              (canInitializeGit || canInitializeVibeVersion) && (
                <span className="project-init-actions">
                  {canInitializeGit && (
                    <button
                      className="secondary-button"
                      type="button"
                      disabled={
                        initializeProject.isPending || saveProject.isPending
                      }
                      title={t(
                        "ui.initializeOrRepairEveryDirectFolderUnderThisProjectSRepositoriesDirectory",
                      )}
                      onClick={() =>
                        initializeProject.mutate({
                          project: editing,
                          target: "git",
                        })
                      }
                    >
                      {initializeProject.isPending &&
                      initializeProject.variables?.target === "git"
                        ? t("ui.initializingGit")
                        : editing.kind.includes("git")
                          ? t("ui.repairGit")
                          : t("ui.initGit")}
                    </button>
                  )}
                  {canInitializeVibeVersion && (
                    <button
                      className="secondary-button"
                      type="button"
                      disabled={
                        editing.kind === "vv" ||
                        editing.kind === "git_and_vv" ||
                        initializeProject.isPending ||
                        saveProject.isPending
                      }
                      title={
                        editing.kind === "vv" || editing.kind === "git_and_vv"
                          ? t("ui.vibeversionInitializationIsAlreadyComplete")
                          : t("ui.initializeVibeVersionForThisProject")
                      }
                      onClick={() =>
                        initializeProject.mutate({
                          project: editing,
                          target: "vibeversion",
                        })
                      }
                    >
                      {initializeProject.isPending &&
                      initializeProject.variables?.target === "vibeversion"
                        ? t("ui.initializingVibeVersion")
                        : t("ui.initVibeVersion")}
                    </button>
                  )}
                </span>
              )}
            <button type="button" onClick={() => setEditing(null)}>
              {t("cancel")}{" "}
            </button>
            <button className="primary-button" disabled={saveProject.isPending}>
              {saveProject.isPending
                ? t("ui.saving")
                : editing === "add"
                  ? t("ui.addProject")
                  : t("ui.saveChanges")}
            </button>
          </div>
        </form>
      </Dialog>
      <Drawer
        open={selected !== null}
        title={selected?.name ?? t("project")}
        onClose={() => setSelected(null)}
      >
        {selected && (
          <>
            <div className="detail-status">
              <ProjectKindBadge kind={selected.kind} />
              <StatusTag tone={tone(selected.status)}>
                {selected.status}
              </StatusTag>
              {selected.favorite && (
                <StatusTag tone="attention">{t("ui.favorite")}</StatusTag>
              )}
            </div>
            <PathDisplay path={selected.path} />
            {selected.status !== "ready" && (
              <section className="relocate-panel">
                <h3>
                  {selected.status === "missing"
                    ? t("ui.projectPathIsMissing")
                    : t("ui.workspaceIsOffline")}
                </h3>
                <p>
                  {t(
                    "ui.relocateOnlyToARegisteredRootTheFrontendNeverAcceptsAnArbitraryDestinationPath",
                  )}{" "}
                </p>
                <select
                  aria-label={t("ui.relocateWorkspace")}
                  defaultValue=""
                  onChange={(e) =>
                    e.target.value &&
                    relocate.mutate({
                      id: selected.id,
                      workspaceRootId: e.target.value,
                    })
                  }
                >
                  <option value="">{t("ui.selectRegisteredRoot")}</option>
                  {roots.data?.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name}
                    </option>
                  ))}
                </select>
              </section>
            )}
            <div className="detail-tabs" role="tablist">
              {[
                "Overview",
                "Pairing",
                "VibeVersion",
                "Git",
                "Tasks",
                "Settings",
              ].map((item) => (
                <button
                  role="tab"
                  aria-selected={tab === item}
                  className={tab === item ? "active" : ""}
                  key={item}
                  onClick={() => setTab(item)}
                >
                  {item}
                </button>
              ))}
            </div>
            <section className="detail-body">
              <h3>{tab}</h3>
              {tab === "Overview" ? (
                <dl>
                  <div>
                    <dt>{t("ui.root")}</dt>
                    <dd>
                      {
                        roots.data?.find(
                          (item) => item.id === selected.workspaceRootId,
                        )?.name
                      }
                    </dd>
                  </div>
                  <div>
                    <dt>{t("ui.labels")}</dt>
                    <dd>{selected.labels.join(", ") || "—"}</dd>
                  </div>
                  <div>
                    <dt>{t("ui.lastModified")}</dt>
                    <dd>{selected.lastModifiedAt ?? "—"}</dd>
                  </div>
                  <div>
                    <dt>{t("ui.lastIndexed")}</dt>
                    <dd>{selected.lastIndexedAt ?? "—"}</dd>
                  </div>
                </dl>
              ) : (
                <p>
                  {t(
                    "ui.thisModuleIsReservedForItsOwningFeatureAndWillBeConnectedByTheIntegrationRoute",
                  )}{" "}
                </p>
              )}
            </section>
          </>
        )}
      </Drawer>
    </Page>
  );
}
