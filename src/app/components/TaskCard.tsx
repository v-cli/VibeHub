import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import type { OperationRisk, TaskInfo, TaskStatus } from "../../lib/ipc/types";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { RiskBadge, type RiskLevel } from "./RiskBadge";

const riskByStatus: Record<TaskStatus, RiskLevel> = {
  queued: "neutral",
  running: "safe",
  waiting_confirmation: "attention",
  succeeded: "safe",
  failed: "blocked",
  cancelled: "neutral",
};
const operationRiskLevel: Record<OperationRisk, RiskLevel> = {
  read_only: "safe",
  reversible_write: "attention",
  remote_change: "attention",
  destructive: "blocked",
};

export function TaskCard({
  task,
  compact = false,
  onConfirm,
}: {
  task: TaskInfo;
  compact?: boolean;
  onConfirm?: (confirmationId: string) => void;
}) {
  const { t, locale } = useI18n();
  const queryClient = useQueryClient();
  const update = (updated: TaskInfo) =>
    queryClient.setQueryData<TaskInfo[]>(queryKeys.tasks.list(), (current) =>
      current?.map((item) => (item.id === updated.id ? updated : item)),
    );
  const cancel = useMutation({
    mutationFn: () => ipc.tasks.cancel(task.id).then(unwrapResult),
    onSuccess: update,
  });
  const retry = useMutation({
    mutationFn: () => ipc.tasks.retry(task.id).then(unwrapResult),
    onSuccess: (created) =>
      queryClient.setQueryData<TaskInfo[]>(
        queryKeys.tasks.list(),
        (current) => [created, ...(current ?? [])],
      ),
  });
  const canCancel = ["queued", "running", "waiting_confirmation"].includes(
    task.status,
  );
  const canRetry = ["failed", "cancelled"].includes(task.status);
  const formatDate = (value: string | null) =>
    value
      ? new Intl.DateTimeFormat(locale, {
          dateStyle: "short",
          timeStyle: "medium",
        }).format(new Date(value))
      : "—";

  return (
    <article
      className={`task-card ${compact ? "compact" : ""}`}
      data-status={task.status}
    >
      <header>
        <div>
          <span className="tool-command">
            {task.type ?? "tool"} · {task.toolId}
          </span>
          <h2>{task.title}</h2>
          {task.projectName && (
            <small className="task-project">{task.projectName}</small>
          )}
        </div>
        <div className="task-badges">
          {task.risk && (
            <RiskBadge
              level={operationRiskLevel[task.risk]}
              label={
                {
                  read_only: t("ConfirmationDialog.readOnly"),
                  reversible_write: t("ConfirmationDialog.reversibleWrite"),
                  remote_change: t("ConfirmationDialog.remoteChange"),
                  destructive: t("ConfirmationDialog.destructive"),
                }[task.risk]
              }
            />
          )}
          <RiskBadge level={riskByStatus[task.status]} label={t(task.status)} />
        </div>
      </header>
      <div className="progress-label">
        <span>{t("taskProgress")}</span>
        <b>{task.progress}%</b>
      </div>
      <progress
        value={task.progress}
        max="100"
        aria-label={`${t("taskProgress")}: ${task.progress}%`}
      >
        {task.progress}%
      </progress>
      {!compact && (
        <>
          <dl className="task-times">
            <div>
              <dt>{t("startedAt")}</dt>
              <dd>{formatDate(task.startedAt)}</dd>
            </div>
            <div>
              <dt>{t("finishedAt")}</dt>
              <dd>{formatDate(task.finishedAt)}</dd>
            </div>
          </dl>
          {task.error && (
            <p className="inline-error">
              {t("errorCode")}: <code>{task.error.code}</code>
            </p>
          )}
          {task.retrySuggestion && (
            <p className="retry-suggestion">
              {t("TaskCard.suggestion")}
              {task.retrySuggestion}
            </p>
          )}
          <section className="logs" aria-label={t("ui.logs")}>
            <p>
              🔒 {t("redactedNotice")}{" "}
              {task.logsTruncated && t("TaskCard.logsWereTruncated")}
            </p>
            {task.logs.length === 0 ? (
              <span>—</span>
            ) : (
              <ol>
                {task.logs.map((log) => (
                  <li key={log.id} data-level={log.level}>
                    <time>
                      {new Date(log.timestamp).toLocaleTimeString(locale)}
                    </time>
                    <code>{log.message}</code>
                    {log.redacted && (
                      <span aria-label={t("ui.redacted")}>🔒</span>
                    )}
                  </li>
                ))}
              </ol>
            )}
          </section>
          {task.audit && task.audit.length > 0 && (
            <details className="audit-chain">
              <summary>
                {t("TaskCard.auditTrail")} · {task.audit.length}
              </summary>
              <ol>
                {task.audit.map((entry) => (
                  <li key={entry.id}>
                    <time>
                      {new Date(entry.timestamp).toLocaleTimeString(locale)}
                    </time>
                    <code>{entry.action}</code>
                    <span>
                      {entry.actor} · {entry.outcome}
                    </span>
                  </li>
                ))}
              </ol>
            </details>
          )}
          {(cancel.isError || retry.isError) && (
            <p className="inline-error">
              <code>CONFLICT</code>
            </p>
          )}
          <div className="task-actions">
            {task.confirmationId && task.status === "waiting_confirmation" && (
              <button
                className="danger-button"
                type="button"
                onClick={() => onConfirm?.(task.confirmationId!)}
              >
                {t("TaskCard.reviewAndConfirm")}
              </button>
            )}
            {canCancel && (
              <button
                className="danger-button"
                type="button"
                disabled={cancel.isPending}
                onClick={() => cancel.mutate()}
              >
                ■ {t("cancel")}
              </button>
            )}
            {canRetry && (
              <button
                className="secondary-button"
                type="button"
                disabled={retry.isPending}
                onClick={() => retry.mutate()}
              >
                ↻ {t("retry")}
              </button>
            )}
            {task.affectedObjectUrl && (
              <a
                className="secondary-button"
                href={`#${task.affectedObjectUrl}`}
              >
                {t("TaskCard.openAffectedObject")} →
              </a>
            )}
          </div>
        </>
      )}
    </article>
  );
}
