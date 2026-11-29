import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import type { OperationRisk, TaskInfo, TaskStatus } from "../../lib/ipc/types";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { useUiStore } from "../../store/uiStore";
import {
  EmptyState,
  ErrorState,
  LoadingState,
} from "../components/AsyncStates";
import { ConfirmationDialog } from "../components/ConfirmationDialog";
import { StatusTag } from "../components/Primitives";
import { TaskCard } from "../components/TaskCard";
import { Page } from "./DashboardPage";

type TaskScope = "all" | "local_sync" | "git_remote" | "snapshot" | "other";

const filters: Array<TaskStatus | "all"> = [
  "all",
  "queued",
  "running",
  "waiting_confirmation",
  "succeeded",
  "failed",
  "cancelled",
];

export function TasksPage() {
  const { t } = useI18n();
  const filter = useUiStore((state) => state.taskFilter);
  const setFilter = useUiStore((state) => state.setTaskFilter);
  const [scope, setScope] = useState<TaskScope>("all");
  const [view, setView] = useState<"tasks" | "audit">("tasks");
  const [type, setType] = useState("all");
  const [project, setProject] = useState("all");
  const [risk, setRisk] = useState<OperationRisk | "all">("all");
  const [time, setTime] = useState("all");
  const [confirmationId, setConfirmationId] = useState<string | null>(null);
  const query = useQuery({
    queryKey: queryKeys.tasks.list(),
    queryFn: () => ipc.tasks.list().then(unwrapResult),
  });
  const auditQuery = useQuery({
    queryKey: ["tasks", "audit"],
    queryFn: () => ipc.tasks.listAudit({ limit: 200 }).then(unwrapResult),
    enabled: view === "audit",
  });
  const projects = useMemo(
    () =>
      Array.from(
        new Set(
          query.data
            ?.map((task) => task.projectName)
            .filter(Boolean) as string[],
        ),
      ),
    [query.data],
  );
  const filtered =
    query.data?.filter((task) => {
      const timestamp = task.startedAt
        ? new Date(task.startedAt).getTime()
        : Date.now();
      const recent =
        time === "all" ||
        Date.now() - timestamp <= Number(time) * 60 * 60 * 1000;
      const taskScope: Exclude<TaskScope, "all"> =
        task.type === "sync"
          ? "local_sync"
          : task.type === "git"
            ? "git_remote"
            : task.type === "snapshot"
              ? "snapshot"
              : "other";
      return (
        (scope === "all" || taskScope === scope) &&
        (filter === "all" || task.status === filter) &&
        (type === "all" || task.type === type) &&
        (project === "all" || task.projectName === project) &&
        (risk === "all" || task.risk === risk) &&
        recent
      );
    }) ?? [];

  return (
    <Page
      title={t("tasksAudit")}
      intro={t("tasksIntro")}
      tools={
        <>
          <div className="task-primary-filters">
            <div
              className="filter-bar"
              role="group"
              aria-label={t("ui.taskView")}
            >
              <button
                type="button"
                className={view === "tasks" ? "active" : ""}
                aria-pressed={view === "tasks"}
                onClick={() => setView("tasks")}
              >
                {t("TasksPage.tasks")}
              </button>
              <button
                type="button"
                className={view === "audit" ? "active" : ""}
                aria-pressed={view === "audit"}
                onClick={() => setView("audit")}
              >
                {t("TasksPage.audit")}
              </button>
            </div>
            <div className="task-filter-actions">
              <label className="task-status-filter">
                <span className="sr-only">{t("TasksPage.taskStatus")}</span>
                <select
                  aria-label={t("TasksPage.taskStatus")}
                  value={filter}
                  onChange={(event) =>
                    setFilter(event.target.value as TaskStatus | "all")
                  }
                >
                  {filters.map((value) => (
                    <option value={value} key={value}>
                      {value === "all" ? t("filterAll") : t(value)}
                    </option>
                  ))}
                </select>
              </label>
              <div
                className="filter-bar task-scope-filter"
                role="group"
                aria-label={t("ui.taskScopeFilter")}
              >
                {(
                  [
                    ["all", t("TasksPage.allScopes")],
                    ["local_sync", t("TasksPage.localSync")],
                    ["git_remote", t("TasksPage.remoteGit")],
                    ["snapshot", t("TasksPage.snapshot")],
                    ["other", t("TasksPage.toolsAutomation")],
                  ] as Array<[TaskScope, string]>
                ).map(([value, label]) => (
                  <button
                    type="button"
                    key={value}
                    className={scope === value ? "active" : ""}
                    aria-pressed={scope === value}
                    onClick={() => setScope(value)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          </div>
          <div
            className="task-advanced-filters"
            aria-label={t("ui.taskAdvancedFilters")}
          >
            <label>
              {t("TasksPage.type")}
              <select
                aria-label={t("ui.taskType")}
                value={type}
                onChange={(event) => setType(event.target.value)}
              >
                <option value="all">{t("filterAll")}</option>
                <option value="scan">{t("TasksPage.scan")}</option>
                <option value="sync">{t("TasksPage.sync")}</option>
                <option value="snapshot">{t("snapshots")}</option>
                <option value="git">{t("git")}</option>
                <option value="tool">CLI</option>
              </select>
            </label>
            <label>
              {t("project")}
              <select
                aria-label={t("ui.taskProject")}
                value={project}
                onChange={(event) => setProject(event.target.value)}
              >
                <option value="all">{t("filterAll")}</option>
                {projects.map((name) => (
                  <option key={name}>{name}</option>
                ))}
              </select>
            </label>
            <label>
              {t("TasksPage.risk")}
              <select
                aria-label={t("ui.taskRisk")}
                value={risk}
                onChange={(event) =>
                  setRisk(event.target.value as OperationRisk | "all")
                }
              >
                <option value="all">{t("filterAll")}</option>
                <option value="read_only">
                  {t("ConfirmationDialog.readOnly")}
                </option>
                <option value="reversible_write">
                  {t("ConfirmationDialog.reversibleWrite")}
                </option>
                <option value="remote_change">
                  {t("ConfirmationDialog.remoteChange")}
                </option>
                <option value="destructive">
                  {t("ConfirmationDialog.destructive")}
                </option>
              </select>
            </label>
            <label>
              {t("TasksPage.time")}
              <select
                aria-label={t("ui.taskTime")}
                value={time}
                onChange={(event) => setTime(event.target.value)}
              >
                <option value="all">{t("TasksPage.allTime")}</option>
                <option value="1">{t("TasksPage.lastHour")}</option>
                <option value="24">{t("TasksPage.last24Hours")}</option>
                <option value="168">{t("TasksPage.last7Days")}</option>
              </select>
            </label>
          </div>
        </>
      }
    >
      {query.isPending || (view === "audit" && auditQuery.isPending) ? (
        <LoadingState />
      ) : query.isError ? (
        <ErrorState error={query.error} onRetry={() => void query.refetch()} />
      ) : auditQuery.isError && view === "audit" ? (
        <ErrorState
          error={auditQuery.error}
          onRetry={() => void auditQuery.refetch()}
        />
      ) : view === "tasks" ? (
        filtered.length === 0 ? (
          <EmptyState />
        ) : (
          <div className="task-list">
            {filtered.map((task: TaskInfo) => (
              <TaskCard
                key={task.id}
                task={task}
                onConfirm={setConfirmationId}
              />
            ))}
          </div>
        )
      ) : auditQuery.data?.entries.length ? (
        <div className="task-list">
          {auditQuery.data.entries.map((entry) => {
            const eventType = entry.eventType ?? "unknown";
            const task = query.data?.find((item) => item.id === entry.taskId);
            return (
              <article className="task-card" key={entry.id}>
                <header>
                  <div>
                    <span className="tool-command">
                      {task?.type ?? "system"} · {task?.toolId ?? "VibeHub"}
                    </span>
                    <h2>{eventType}</h2>
                    <small>{entry.summary}</small>
                  </div>
                  <StatusTag
                    tone={eventType.includes("failed") ? "danger" : "safe"}
                  >
                    {eventType.includes("failed")
                      ? t("TasksPage.failed")
                      : t("TasksPage.recorded")}
                  </StatusTag>
                </header>
                <dl className="task-times">
                  <div>
                    <dt>{t("TasksPage.task")}</dt>
                    <dd>
                      {task?.title ?? entry.taskId ?? t("TasksPage.system")}
                    </dd>
                  </div>
                  <div>
                    <dt>{t("TasksPage.time")}</dt>
                    <dd>{new Date(entry.createdAt).toLocaleString()}</dd>
                  </div>
                </dl>
              </article>
            );
          })}
        </div>
      ) : (
        <EmptyState />
      )}
      <ConfirmationDialog
        confirmationId={confirmationId}
        onClose={() => setConfirmationId(null)}
      />
    </Page>
  );
}
