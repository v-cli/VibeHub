import type { Translate, MessageKey } from "../../lib/i18n/messages";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import { Page } from "../../app/pages/DashboardPage";
import {
  Dialog,
  PathDisplay,
  StatusTag,
  WorkspaceTypeBadge,
} from "../../app/components/Primitives";
import { useI18n } from "../../lib/i18n/I18nProvider";
import {
  ipc,
  type WorkspaceRootInput,
  type WorkspaceScan,
} from "../../lib/ipc";
import { queryKeys } from "../../lib/query/keys";
import type {
  ApiError,
  WorkspaceRoot,
  WorkspaceRootType,
} from "../../types/contracts";

import { defaultWorkspace, suggestedName } from "./defaults";

type WorkspaceTypeFilter = "all" | WorkspaceRootType;

const DEFAULT_EXCLUDE_PATTERNS = [
  "node_modules",
  "dist",
  "build",
  "target",
  ".next",
];

const emptyForm: WorkspaceRootInput = defaultWorkspace();

function errorLabel(error: ApiError, t: Translate) {
  const labels: Partial<Record<string, MessageKey>> = {
    PATH_INVALID: "workspaceError.PATH_INVALID",
    SECURITY_BLOCKED: "workspaceError.SECURITY_BLOCKED",
    CONFLICT: "workspaceError.CONFLICT",
    AUTH_REQUIRED: "workspaceError.AUTH_REQUIRED",
    NETWORK_ERROR: "workspaceError.NETWORK_ERROR",
    INVALID_ARGUMENT: "workspaceError.INVALID_ARGUMENT",
  };
  const key = labels[error.code];
  return key ? t(key) : `${error.code}: ${t("operationFailed")}`;
}

export function WorkspacesPage() {
  const { t, locale } = useI18n();
  const client = useQueryClient();
  const [editing, setEditing] = useState<WorkspaceRoot | null | undefined>(
    undefined,
  );
  const [form, setForm] = useState(emptyForm);
  const [impact, setImpact] = useState<string | null>(null);
  const [error, setError] = useState<ApiError | null>(null);
  const [scan, setScan] = useState<WorkspaceScan | null>(null);
  const [typeFilter, setTypeFilter] = useState<WorkspaceTypeFilter>("all");
  const roots = useQuery({
    queryKey: queryKeys.workspaces.list(),
    queryFn: async () => {
      const result = await ipc.workspaces.list();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const save = useMutation({
    mutationFn: async () => {
      const preview = await ipc.workspaces.preview(form, editing?.id);
      if (!preview.ok) throw preview.error;
      const result = editing
        ? await ipc.workspaces.update(editing.id, form)
        : await ipc.workspaces.create(form);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: async () => {
      setEditing(undefined);
      setImpact(null);
      setError(null);
      await client.invalidateQueries({ queryKey: queryKeys.workspaces.all });
    },
    onError: (value) => setError(value as unknown as ApiError),
  });
  const remove = useMutation({
    mutationFn: async (root: WorkspaceRoot) => {
      const result = await ipc.workspaces.remove(root.id);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: async (result) => {
      setImpact(
        t("ui.projectsAffected", {
          value1: result.summary,
          value2: result.affectedProjects,
        }),
      );
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.workspaces.all }),
        client.invalidateQueries({ queryKey: queryKeys.projects.all }),
      ]);
    },
    onError: (value) => setError(value as unknown as ApiError),
  });

  function openEditor(root: WorkspaceRoot | null) {
    setEditing(root);
    setImpact(null);
    setError(null);
    setForm(
      root
        ? {
            name: root.name,
            type: root.type,
            path: root.path,
            platform: root.platform,
            scanDepth: root.scanDepth,
            followSymlinks: root.followSymlinks,
            excludePatterns: root.excludePatterns,
            enabled: root.enabled,
          }
        : {
            ...emptyForm,
            excludePatterns: [...DEFAULT_EXCLUDE_PATTERNS],
          },
    );
  }
  async function browseForRoot() {
    const folder = await openFolderDialog({
      directory: true,
      multiple: false,
      defaultPath: form.path || undefined,
      title: editing
        ? t("ui.selectTheWorkspaceRootFolder")
        : t("ui.addWorkspaceRoot"),
    });
    if (typeof folder === "string") {
      setForm((current) => ({
        ...current,
        path: folder,
        name: current.name || suggestedName(folder),
      }));
    }
  }
  async function startScan(id: string) {
    const result = await ipc.workspaces.scan(id);
    if (result.ok) {
      setScan(result.data);
      setError(null);
      // A successful scan commits the project index and updates lastScannedAt
      // in the backend. Invalidate both domains so inactive project queries do
      // not keep serving their still-fresh pre-scan cache when revisited.
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.workspaces.all }),
        client.invalidateQueries({ queryKey: queryKeys.projects.all }),
      ]);
    } else setError(result.error);
  }
  async function cancelScan() {
    if (!scan) return;
    const result = await ipc.workspaces.cancelScan(scan.taskId);
    if (result.ok) setScan(result.data);
    else setError(result.error);
  }

  const filteredRoots =
    roots.data?.filter(
      (root) => typeFilter === "all" || root.type === typeFilter,
    ) ?? [];

  return (
    <Page
      title={t("workspaces")}
      intro={t("workspacesIntro")}
      tools={
        <div className="section-heading">
          <div>
            <h2>{t("ui.workspaceRoots")}</h2>
            <small>{t("ui.repositoryQueryIsTheSourceOfTruth")}</small>
          </div>
          <div className="workspace-heading-actions">
            <select
              className="workspace-type-select"
              aria-label={t("ui.workspaceTypeFilter")}
              value={typeFilter}
              onChange={(event) =>
                setTypeFilter(event.target.value as WorkspaceTypeFilter)
              }
            >
              <option value="all">{t("filterAll")}</option>
              <option value="private">{t("privateWorkspace")}</option>
              <option value="git">{t("gitWorkspace")}</option>
              <option value="snapshot">{t("snapshotStore")}</option>
              <option value="archive">{t("archive")}</option>
            </select>
            <button
              className="primary-button"
              type="button"
              onClick={() => openEditor(null)}
            >
              + {t("addWorkspace")}
            </button>
          </div>
        </div>
      }
    >
      {error && (
        <div className="workspace-alert danger-alert" role="alert">
          <b>{error.code}</b>
          <span>{errorLabel(error, t)}</span>
          <button onClick={() => setError(null)}>×</button>
        </div>
      )}
      {impact && (
        <div className="workspace-alert">
          <b>{t("ui.impact")}</b>
          <span>{impact}</span>
          <button onClick={() => setImpact(null)}>×</button>
        </div>
      )}
      {scan && (
        <section className="scan-panel" aria-label={t("taskProgress")}>
          <div>
            <b>
              {t("ui.scanning")}{" "}
              {
                roots.data?.find((root) => root.id === scan.workspaceRootId)
                  ?.name
              }
            </b>
            <StatusTag tone={scan.status === "cancelled" ? "neutral" : "info"}>
              {scan.status}
            </StatusTag>
          </div>
          <progress
            value={scan.progress}
            max="100"
            aria-label={`${t("taskProgress")} ${scan.progress}%`}
          />
          <div className="scan-stats">
            <span>
              {t("ui.discovered")} <b>{scan.discovered}</b>
            </span>
            <span>
              {t("indexed")} <b>{scan.indexed}</b>
            </span>
            <span>
              {t("ui.skipped")} <b>{scan.skipped}</b>
            </span>
            {scan.status === "running" && (
              <button
                className="secondary-button"
                onClick={() => void cancelScan()}
              >
                {t("cancel")}
              </button>
            )}
          </div>
          {scan.warnings.map((warning) => (
            <p className="warning-text" key={warning.code}>
              ⚠ {warning.code} · {warning.message}
            </p>
          ))}
        </section>
      )}
      {roots.isLoading ? (
        <p>{t("loading")}</p>
      ) : roots.isError ? (
        <div className="workspace-alert danger-alert">
          {(roots.error as unknown as ApiError).code}
        </div>
      ) : (
        <div className="workspace-grid">
          {filteredRoots.map((root) => (
            <article className="workspace-card" key={root.id}>
              <header>
                <h2>{root.name}</h2>
                <WorkspaceTypeBadge type={root.type} />
              </header>
              <PathDisplay path={root.path} />
              <dl>
                <div>
                  <dt>{t("ui.platform")}</dt>
                  <dd>{root.platform}</dd>
                </div>
                <div>
                  <dt>{t("TasksPage.scan")}</dt>
                  <dd>
                    {t("ui.depth")} {root.scanDepth} {t("ui.symlinks")}{" "}
                    {root.followSymlinks ? t("ui.on") : t("ui.off")}
                  </dd>
                </div>
                <div>
                  <dt>{t("ui.exclude")}</dt>
                  <dd>{root.excludePatterns.join(", ") || "—"}</dd>
                </div>
                <div>
                  <dt>{t("ui.lastScan")}</dt>
                  <dd>
                    {root.lastScannedAt
                      ? new Date(root.lastScannedAt).toLocaleString(locale)
                      : t("ui.never")}
                  </dd>
                </div>
              </dl>
              <footer>
                <StatusTag tone={root.enabled ? "safe" : "neutral"}>
                  {root.enabled ? t("enabled") : t("disabled")}
                </StatusTag>
                <div className="workspace-card-actions">
                  <button
                    className="secondary-button"
                    onClick={() => void startScan(root.id)}
                  >
                    {t("TasksPage.scan")}{" "}
                  </button>
                  <button
                    className="secondary-button"
                    onClick={() => openEditor(root)}
                  >
                    {t("PairsPage.edit")}{" "}
                  </button>
                  <button
                    className="text-danger"
                    onClick={() => void remove.mutateAsync(root)}
                  >
                    {t("GitAccountManager.delete")}{" "}
                  </button>
                </div>
              </footer>
            </article>
          ))}
          {filteredRoots.length === 0 && (
            <div className="state-card workspace-empty-state">
              <span aria-hidden="true">◇</span>
              {t("noWorkspaces")}
            </div>
          )}
        </div>
      )}
      <Dialog
        open={editing !== undefined}
        title={editing ? t("ui.editWorkspaceRoot") : t("ui.addWorkspaceRoot")}
        onClose={() => setEditing(undefined)}
      >
        <form
          className="workspace-form"
          onSubmit={(event) => {
            event.preventDefault();
            save.mutate();
          }}
        >
          <label>
            {t("name")}{" "}
            <input
              autoFocus
              required
              value={form.name}
              onChange={(e) => setForm({ ...form, name: e.target.value })}
            />
          </label>
          <label>
            {t("ui.approvedAbsolutePath")}{" "}
            <span className="workspace-path-picker">
              <input
                required
                value={form.path}
                onBlur={() =>
                  setForm((current) => ({
                    ...current,
                    name: current.name || suggestedName(current.path),
                  }))
                }
                onChange={(e) =>
                  setForm((current) => ({
                    ...current,
                    path: e.target.value,
                  }))
                }
              />
              <button
                className="secondary-button"
                type="button"
                onClick={() => void browseForRoot()}
              >
                {t("ui.browse")}{" "}
              </button>
            </span>
          </label>
          <div className="form-columns">
            <label>
              {t("TasksPage.type")}{" "}
              <select
                value={form.type}
                onChange={(e) =>
                  setForm({
                    ...form,
                    type: e.target.value as WorkspaceRoot["type"],
                  })
                }
              >
                <option value="private">{t("privateWorkspace")}</option>
                <option value="git">{t("git")}</option>
                <option value="snapshot">{t("TasksPage.snapshot")}</option>
                <option value="archive">{t("archive")}</option>
              </select>
            </label>
          </div>
          <details>
            <summary>{t("start.advancedFields")}</summary>
            <div className="form-columns">
              <label>
                {t("ui.platform")}{" "}
                <select
                  value={form.platform}
                  onChange={(e) =>
                    setForm({
                      ...form,
                      platform: e.target.value as WorkspaceRoot["platform"],
                    })
                  }
                >
                  <option value="macos">macOS</option>
                  <option value="windows">Windows</option>
                  <option value="linux">Linux</option>
                  <option value="other">{t("ui.other")}</option>
                </select>
              </label>
              <label>
                {t("ui.scanDepth")}{" "}
                <input
                  type="number"
                  min="1"
                  max="12"
                  value={form.scanDepth}
                  onChange={(e) =>
                    setForm({ ...form, scanDepth: Number(e.target.value) })
                  }
                />
              </label>
            </div>
            <label>
              {t("ui.excludePatterns")}{" "}
              <input
                value={form.excludePatterns.join(", ")}
                onChange={(e) =>
                  setForm({
                    ...form,
                    excludePatterns: e.target.value
                      .split(",")
                      .map((x) => x.trim())
                      .filter(Boolean),
                  })
                }
              />
            </label>
            <label className="check-row">
              <input
                type="checkbox"
                checked={form.followSymlinks}
                onChange={(e) =>
                  setForm({ ...form, followSymlinks: e.target.checked })
                }
              />{" "}
              {t("ui.followSymbolicLinks")}{" "}
            </label>
          </details>
          <label className="check-row">
            <input
              type="checkbox"
              checked={form.enabled}
              onChange={(e) => setForm({ ...form, enabled: e.target.checked })}
            />{" "}
            {t("enabled")}{" "}
          </label>
          {error && (
            <p className="warning-text" role="alert">
              {errorLabel(error, t)}
            </p>
          )}
          <div className="dialog-actions">
            <button
              className="secondary-button"
              type="button"
              onClick={() => setEditing(undefined)}
            >
              {t("cancel")}
            </button>
            <button className="primary-button" disabled={save.isPending}>
              {save.isPending ? t("loading") : t("ux.saveConfiguration")}
            </button>
          </div>
        </form>
      </Dialog>
    </Page>
  );
}
