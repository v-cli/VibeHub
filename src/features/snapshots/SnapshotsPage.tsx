import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { useProjectContext } from "../projects/useProjectContext";
import { useSyncContext } from "../sync/useSyncContext";
import { Page } from "../../app/pages/DashboardPage";
import { SafetySnapshotsPanel } from "./SafetySnapshotsPanel";
import { archiveStatus, VvCatalogStatus } from "./VvCatalogStatus";
import { VvSavePreviewPanel } from "./VvSavePreviewPanel";
import { useI18n } from "../../lib/i18n/I18nProvider";
import {
  Dialog,
  Drawer,
  PathDisplay,
  SearchField,
  StatusTag,
  Toast,
} from "../../app/components/Primitives";
import { ErrorState, LoadingState } from "../../app/components/AsyncStates";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import type { ApiError } from "../../types/contracts";
import type {
  HookAction,
  HookPlan,
  RestoreExecution,
  RestorePlan,
  SnapshotQuery,
  SnapshotRecord,
} from "./types";

function bytes(value: number | null) {
  if (value === null) return "—";
  const units = ["B", "KB", "MB", "GB"];
  let size = value;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return `${size.toFixed(unit ? 1 : 0)} ${units[unit]}`;
}

function errorCode(error: unknown) {
  return (error as ApiError | undefined)?.code ?? "INTERNAL_ERROR";
}

function RestoreDialog({
  plan,
  onClose,
  onComplete,
}: {
  plan: RestorePlan;
  onClose: () => void;
  onComplete: (value: RestoreExecution) => void;
}) {
  const { t } = useI18n();
  const [confirmation, setConfirmation] = useState("");
  const [rollback, setRollback] = useState(true);
  const mutation = useMutation({
    mutationFn: async () => {
      return unwrapResult(
        await ipc.snapshots.restore({
          planToken: plan.planToken,
          confirmationToken: confirmation,
          createRollbackSnapshot: rollback,
        }),
      );
    },
    onSuccess: onComplete,
  });
  const counts = plan.files.reduce(
    (all, file) => ({ ...all, [file.action]: all[file.action] + 1 }),
    { create: 0, overwrite: 0, delete: 0 },
  );
  return (
    <div className="restore-plan">
      <div className="restore-binding">
        <StatusTag tone="danger">{t("ui.critical")}</StatusTag>
        <code>{plan.planToken}</code>
        <small>
          {t("ui.expires")} {plan.expiresAt}
        </small>
      </div>
      <div className="snapshot-warning">
        <b>{t("ui.dryRunRequiredAndComplete")}</b>{" "}
        {t(
          "ui.thePlanIsBoundToTheCurrentWorkspaceVersionAnyLaterChangeMakesItStale",
        )}{" "}
      </div>
      <code className="command-preview">{plan.commandPreview.join(" ")}</code>
      <div className="impact-grid">
        <span>+ {counts.create}</span>
        <span>± {counts.overwrite}</span>
        <span>− {counts.delete}</span>
        <b>
          {plan.files.filter((x) => x.unsaved).length} {t("ui.unsaved")}
        </b>
      </div>
      <div className="restore-files">
        {plan.files.map((file) => (
          <div
            key={file.relativePath}
            className={file.sensitive ? "sensitive-file" : ""}
          >
            <StatusTag
              tone={
                file.action === "delete"
                  ? "danger"
                  : file.action === "overwrite"
                    ? "attention"
                    : "safe"
              }
            >
              {file.action}
            </StatusTag>
            <code>
              {file.sensitive ? "<REDACTED_SENSITIVE_FILE>" : file.relativePath}
            </code>
            {file.unsaved && (
              <StatusTag tone="danger">{t("ui.unsaved")}</StatusTag>
            )}
          </div>
        ))}
      </div>
      <label className="restore-option">
        <input
          type="checkbox"
          checked={rollback}
          onChange={(e) => setRollback(e.target.checked)}
        />{" "}
        {t("ui.createARollbackSnapshotOfTheCurrentStateFirst")}{" "}
      </label>
      <label className="form-field">
        {t("TasksPage.type")} <b>{plan.confirmationText}</b> {t("ui.toConfirm")}{" "}
        <input
          aria-label={t("ui.restoreConfirmationToken")}
          value={confirmation}
          onChange={(e) => setConfirmation(e.target.value)}
        />
      </label>
      {mutation.isError && (
        <div className="workspace-alert danger-alert" role="alert">
          <b>{errorCode(mutation.error)}</b>
          <span>
            {t("ui.thePlanMayBeStaleConflictedOrExpiredRunDryRunAgain")}{" "}
          </span>
        </div>
      )}
      <div className="dialog-actions">
        <button className="secondary-button" onClick={onClose}>
          {t("cancel")}{" "}
        </button>
        <button
          className="danger-button"
          disabled={
            confirmation !== plan.confirmationText || mutation.isPending
          }
          onClick={() => mutation.mutate()}
        >
          {mutation.isPending ? t("ui.restoring") : t("ui.restoreBoundPlan")}
        </button>
      </div>
    </div>
  );
}

function SnapshotRemotePanel() {
  const { t } = useI18n();
  const {
    pairId,
    pairs,
    pair: selectedPair,
    selectPair: setPairId,
  } = useSyncContext();
  const remote = useQuery({
    queryKey: ["snapshot-remote", pairId],
    enabled: Boolean(selectedPair),
    queryFn: () => ipc.vibeRemote.overview(pairId).then(unwrapResult),
    retry: false,
  });

  return (
    <section className="profile-section">
      <div className="section-heading sync-relationship-heading">
        <h2>{t("SnapshotsPage.remoteSnapshotBackup")}</h2>
        <div className="sync-relationship-actions">
          <label className="sync-pair-selector">
            <span>{t("SnapshotsPage.relatedPair")}</span>
            <select
              aria-label={t("SnapshotsPage.remoteSnapshotBackupPair")}
              value={selectedPair?.id ?? ""}
              onChange={(event) => {
                const next = event.target.value;
                setPairId(next);
              }}
            >
              <option value="">{t("SnapshotsPage.selectAPair")}</option>
              {(pairs.data ?? []).map((pair) => (
                <option key={pair.id} value={pair.id}>
                  {pair.name}
                </option>
              ))}
            </select>
          </label>
          {remote.data && (
            <StatusTag
              tone={remote.data.doctor.warnings.length ? "attention" : "safe"}
            >
              {remote.data.doctor.warnings.length ? "warning" : "ready"}
            </StatusTag>
          )}
        </div>
      </div>
      <p className="muted">
        {t("SnapshotsPage.remoteSnapshotBackupDoesNotManageTheGitWorkspace")}
      </p>
      {remote.isLoading && (
        <small>{t("SnapshotsPage.loadingSnapshotBackupStatus")}</small>
      )}
      {remote.error && (
        <div className="workspace-alert danger-alert" role="alert">
          <b>{apiErrorLabel(remote.error)}</b>
          <span>
            {t(
              "SnapshotsPage.unableToReadRemoteSnapshotBackupStatusCheckVibeRemote",
            )}
          </span>
        </div>
      )}
      {remote.data && (
        <div className="git-live-grid">
          <div>
            <small>{t("SnapshotsPage.shadowRepository")}</small>
            <code>{remote.data.status.repository}</code>
          </div>
          <div>
            <small>{t("SnapshotsPage.backupRemotes")}</small>
            <b>{remote.data.status.remotes.length}</b>
            <p>
              {remote.data.status.remotes
                .map(
                  (item) =>
                    `${item.isDefault ? "★ " : ""}${item.name} · ${item.provider ?? "generic"} · ${item.defaultBranch ?? "main"}`,
                )
                .join(" / ") || t("SnapshotsPage.notConfigured")}
            </p>
          </div>
          <div>
            <small>{t("ui.doctor")}</small>
            <p>
              {remote.data.doctor.checks
                .map((check) => `${check.id}: ${check.status}`)
                .join(" · ")}
            </p>
          </div>
        </div>
      )}
      <div className="baseline-warning" role="status">
        <b>{t("SnapshotsPage.privacyBoundary")}</b>
        <span>
          {t(
            "SnapshotsPage.aSnapshotStoreMayContainCompletePrivateContentThis",
          )}
        </span>
      </div>
    </section>
  );
}

function HookPanel({ projectId }: { projectId: string }) {
  const { t } = useI18n();
  const client = useQueryClient();
  const [plan, setPlan] = useState<HookPlan | null>(null);
  const status = useQuery({
    queryKey: queryKeys.snapshots.hooks(projectId),
    queryFn: async () => {
      return unwrapResult(await ipc.snapshots.hookStatus(projectId));
    },
  });
  const preview = useMutation({
    mutationFn: async (action: HookAction) => {
      return unwrapResult(await ipc.snapshots.previewHook(projectId, action));
    },
    onSuccess: setPlan,
  });
  const apply = useMutation({
    mutationFn: async () => {
      if (!plan) throw new Error("missing plan");
      return unwrapResult(
        await ipc.snapshots.applyHook(projectId, plan.planToken),
      );
    },
    onSuccess: async () => {
      setPlan(null);
      await client.invalidateQueries({
        queryKey: queryKeys.snapshots.hooks(projectId),
      });
    },
  });
  if (status.isLoading) return <LoadingState />;
  if (status.isError) return <ErrorState error={status.error} />;
  const value = status.data!;
  return (
    <section className="hook-panel">
      <div className="section-heading">
        <div>
          <h3>{t("ui.controlledHook")}</h3>
          <small>{t("ui.noArbitraryShellTextIsAccepted")}</small>
        </div>
        <div className="detail-status">
          <StatusTag tone={value.installed ? "safe" : "neutral"}>
            {value.installed ? t("ui.installed") : t("ui.notInstalled")}
          </StatusTag>
          <StatusTag tone={value.enabled ? "safe" : "attention"}>
            {value.enabled ? t("enabled") : t("disabled")}
          </StatusTag>
        </div>
      </div>
      <div className="hook-actions">
        {(!value.installed
          ? ["install"]
          : value.enabled
            ? ["disable", "uninstall"]
            : ["enable", "uninstall"]
        ).map((action) => (
          <button
            key={action}
            className="secondary-button"
            onClick={() => preview.mutate(action as HookAction)}
          >
            {t("ui.preview")} {action}
          </button>
        ))}
      </div>
      {plan && (
        <div className="hook-preview">
          <h4>{t("ui.exactFileAndCommandPreview")}</h4>
          {plan.files.map((file) => (
            <PathDisplay key={file} path={file} />
          ))}
          {plan.commands.map((command) => (
            <code key={command}>{command}</code>
          ))}
          <div className="dialog-actions">
            <button className="secondary-button" onClick={() => setPlan(null)}>
              {t("cancel")}{" "}
            </button>
            <button className="primary-button" onClick={() => apply.mutate()}>
              {t("ui.applyControlledPlan")}{" "}
            </button>
          </div>
        </div>
      )}
    </section>
  );
}

export function SnapshotsPage() {
  const location = useLocation();
  const id = new URLSearchParams(location.searchStr).get("projectId") ?? "";
  return id ? <ProjectSnapshots key={id} /> : <SnapshotBrowser key="all" />;
}

function ProjectSnapshots() {
  const { t } = useI18n();
  const { project, query } = useProjectContext();
  if (query.isPending) return <LoadingState />;
  if (query.isError)
    return (
      <ErrorState error={query.error} onRetry={() => void query.refetch()} />
    );
  if (!project) return <p role="status">{t("center.unavailable")}</p>;
  return <SnapshotBrowser key={project.id} scopedProject={project} />;
}

function SnapshotBrowser({
  scopedProject,
}: {
  scopedProject?: { id: string; name: string; path: string };
}) {
  const { t } = useI18n();
  const [search, setSearch] = useState("");
  const [projectId, setProjectId] = useState(scopedProject?.id ?? "");
  const [tag, setTag] = useState("");
  const [createdAfter, setCreatedAfter] = useState("");
  const [selected, setSelected] = useState<SnapshotRecord | null>(null);
  const [restorePlan, setRestorePlan] = useState<RestorePlan | null>(null);
  const [execution, setExecution] = useState<RestoreExecution | null>(null);
  const [toast, setToast] = useState("");
  const query: SnapshotQuery = useMemo(
    () => ({
      search: search || undefined,
      projectId: projectId || undefined,
      tag: tag || undefined,
      createdAfter: createdAfter || undefined,
    }),
    [search, projectId, tag, createdAfter],
  );
  const snapshots = useQuery({
    queryKey: queryKeys.snapshots.list(query),
    queryFn: async () => {
      const result = await ipc.snapshots.list(query);
      return { rows: unwrapResult(result), warnings: result.warnings };
    },
  });
  const detail = useQuery({
    queryKey: queryKeys.snapshots.detail(
      selected?.projectId ?? "",
      selected?.id ?? "",
    ),
    enabled:
      !!selected &&
      (selected.integrity === "not_checked" ||
        selected.storeState === "available"),
    queryFn: async () => {
      return unwrapResult(
        await ipc.snapshots.get(selected!.projectId, selected!.id),
      );
    },
  });
  const restorePreview = useMutation({
    mutationFn: async (snapshot: SnapshotRecord) => {
      return unwrapResult(
        await ipc.snapshots.previewRestore(snapshot.projectId, snapshot.id),
      );
    },
    onSuccess: setRestorePlan,
  });
  const projects = Array.from(
    new Map(
      (snapshots.data?.rows ?? []).map((x) => [x.projectId, x.projectName]),
    ),
  );
  const tags = Array.from(
    new Set((snapshots.data?.rows ?? []).flatMap((x) => x.tags)),
  );
  return (
    <Page
      title={t("snapshots")}
      intro={t(
        "SnapshotsPage.filterAndInspectVibeVersionSnapshotsThenRestoreSafelyWith",
      )}
      tools={
        <div className="snapshot-filters">
          <SearchField
            value={search}
            onChange={setSearch}
            label={t("SnapshotsPage.searchSnapshotsOrTags")}
          />
          <div className="snapshot-filter-controls">
            <select
              aria-label={t("ui.snapshotProject")}
              value={projectId}
              disabled={Boolean(scopedProject)}
              onChange={(e) => setProjectId(e.target.value)}
            >
              <option value="">{t("ui.allProjects")}</option>
              {(scopedProject
                ? [[scopedProject.id, scopedProject.name]]
                : projects
              ).map(([id, name]) => (
                <option key={id} value={id}>
                  {name}
                </option>
              ))}
            </select>
            <select
              aria-label={t("ui.snapshotTag")}
              value={tag}
              onChange={(e) => setTag(e.target.value)}
            >
              <option value="">{t("ui.allTags")}</option>
              {tags.map((x) => (
                <option key={x}>{x}</option>
              ))}
            </select>
            <input
              aria-label={t("ui.createdAfter")}
              type="date"
              value={createdAfter}
              onChange={(e) => setCreatedAfter(e.target.value)}
            />
          </div>
        </div>
      }
    >
      {scopedProject ? (
        <section className="profile-section">
          <h2>{scopedProject.name}</h2>
          <PathDisplay path={scopedProject.path} />
          <p>{t("center.backupBoundary")}</p>
          <Link to="/project-center" search={{ projectId: scopedProject.id }}>
            {t("center.title")}
          </Link>
          <p>
            <Link to="/snapshots">{t("center.allBackups")}</Link>
          </p>
        </section>
      ) : (
        <>
          <SafetySnapshotsPanel />
          <SnapshotRemotePanel />
        </>
      )}
      {projectId && (
        <VvSavePreviewPanel key={projectId} projectId={projectId} />
      )}
      {projectId && (
        <VvCatalogStatus
          key={projectId}
          projectId={projectId}
          onRefresh={() => {
            void snapshots.refetch();
            setSelected(null);
          }}
        />
      )}
      {!projectId && !!snapshots.data?.warnings.length && (
        <section aria-label="VibeVersion catalog warnings">
          <h2>Archive catalog warnings</h2>
          <ul>
            {snapshots.data.warnings.map((warning, i) => (
              <li key={`${warning.code}:${i}`}>{warning.message}</li>
            ))}
          </ul>
        </section>
      )}
      {snapshots.isLoading ? (
        <LoadingState />
      ) : snapshots.isError ? (
        <ErrorState
          error={snapshots.error}
          onRetry={() => void snapshots.refetch()}
        />
      ) : (
        <div className="snapshot-list">
          {snapshots.data?.rows.length === 0 && (
            <p>No indexed VV versions match this view.</p>
          )}
          {snapshots.data?.rows.map((snapshot) => (
            <button
              className={
                selected?.id === snapshot.id &&
                selected.projectId === snapshot.projectId
                  ? "snapshot-card active"
                  : "snapshot-card"
              }
              key={`${snapshot.projectId}:${snapshot.id}`}
              onClick={() => setSelected(snapshot)}
            >
              <span className="snapshot-card-title">
                <b>
                  {snapshot.id}
                  {snapshot.label ? ` ｜ ${snapshot.label}` : ""}
                </b>
                {snapshot.tags.length > 0 && (
                  <span className="label-row">
                    {snapshot.tags.map((x) => (
                      <small key={x}>{x}</small>
                    ))}
                  </span>
                )}
              </span>
              <StatusTag
                tone={
                  snapshot.storeState === "available" ? "neutral" : "danger"
                }
              >
                {archiveStatus(snapshot)}
              </StatusTag>
              <span className="snapshot-card-footer">
                <small>
                  {snapshot.projectName} ·{" "}
                  {new Date(snapshot.createdAt).toLocaleString()}
                </small>
                <small>
                  {bytes(snapshot.totalBytes)} · {snapshot.fileCount ?? "—"}{" "}
                  {t("files")}{" "}
                </small>
              </span>
            </button>
          ))}
        </div>
      )}
      <Drawer
        open={selected !== null}
        title={selected?.label ?? selected?.id ?? t("TasksPage.snapshot")}
        onClose={() => setSelected(null)}
      >
        {selected && (
          <>
            <p>{archiveStatus(detail.data ?? selected)}</p>
            {selected.storeState !== "available" &&
            selected.integrity !== "not_checked" ? (
              <div className="workspace-alert danger-alert">
                <b>DEPENDENCY_MISSING</b>
                <span>
                  {t(
                    "ui.configuredSnapshotStorageIsOfflineReconnectItBeforeReadingDetailsOrRestoring",
                  )}{" "}
                </span>
              </div>
            ) : detail.isLoading ? (
              <LoadingState />
            ) : detail.isError ? (
              <ErrorState error={detail.error} />
            ) : (
              detail.data && (
                <>
                  <div className="snapshot-metadata">
                    <dl>
                      <div>
                        <dt>{t("project")}</dt>
                        <dd>{detail.data.projectName}</dd>
                      </div>
                      <div>
                        <dt>{t("ui.created")}</dt>
                        <dd>{detail.data.createdAt}</dd>
                      </div>
                      <div>
                        <dt>{t("ui.size")}</dt>
                        <dd>{bytes(detail.data.totalBytes)}</dd>
                      </div>
                      <div>
                        <dt>{t("ui.store")}</dt>
                        <dd>{detail.data.storeLabel}</dd>
                      </div>
                      {detail.data.integrity !== "not_checked" && (
                        <>
                          <div>
                            <dt>{t("ui.hook")}</dt>
                            <dd>
                              {detail.data.hooksEnabled
                                ? t("enabled")
                                : t("disabled")}
                            </dd>
                          </div>
                          <div>
                            <dt>{t("remote")}</dt>
                            <dd>{detail.data.remoteState}</dd>
                          </div>
                        </>
                      )}
                    </dl>
                  </div>
                  {detail.data.integrity === "not_checked" ? (
                    <p>
                      This view only reads index metadata. It cannot verify,
                      restore, or determine whether a ZIP has been uploaded.
                    </p>
                  ) : (
                    <>
                      <div className="snapshot-detail-actions">
                        <button
                          className="danger-button"
                          onClick={() => restorePreview.mutate(detail.data)}
                          disabled={restorePreview.isPending}
                        >
                          {t("ui.runRestoreDryRun")}{" "}
                        </button>
                      </div>
                      <HookPanel projectId={detail.data.projectId} />
                    </>
                  )}
                </>
              )
            )}
          </>
        )}
      </Drawer>
      <Dialog
        open={restorePlan !== null}
        title={t("ui.confirmedSnapshotRestore")}
        onClose={() => setRestorePlan(null)}
      >
        {restorePlan && (
          <RestoreDialog
            plan={restorePlan}
            onClose={() => setRestorePlan(null)}
            onComplete={(value) => {
              setRestorePlan(null);
              setExecution(value);
              setToast(t("ui.restoreCompletedAndVerified"));
            }}
          />
        )}
      </Dialog>
      {execution && (
        <section className="restore-result">
          <div>
            <b>
              {t("ui.restoreTask")} {execution.taskId}
            </b>
            <StatusTag tone={execution.verified ? "safe" : "danger"}>
              {execution.status} ·{" "}
              {execution.verified ? t("ui.verified") : t("ui.unverified")}
            </StatusTag>
          </div>
          <progress value={execution.progress} max="100" />
          {execution.rollbackSnapshotId && (
            <small>
              {t("ui.rollbackSnapshot")}{" "}
              <code>{execution.rollbackSnapshotId}</code>
            </small>
          )}
          <div className="restore-logs">
            {execution.logs.map((log, index) => (
              <code key={index}>
                {log.timestamp} · {log.message}
                {log.redacted ? t("ui.redacted") : ""}
              </code>
            ))}
          </div>
        </section>
      )}
      {restorePreview.isError && (
        <div className="workspace-alert danger-alert">
          <b>{errorCode(restorePreview.error)}</b>
          <span>{t("ui.restoreDryRunFailedNoFilesWereChanged")}</span>
        </div>
      )}
      {toast && <Toast message={toast} onDismiss={() => setToast("")} />}
    </Page>
  );
}
