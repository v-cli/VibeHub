import { useI18n } from "../../lib/i18n/I18nProvider";
import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import type { ToolExecution, ToolInfo } from "../../lib/ipc/types";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { RiskBadge } from "../../app/components/RiskBadge";
import { SchemaForm } from "./SchemaForm";
import {
  commandPreview,
  defaultValues,
  redactToolArguments,
  validateToolArguments,
  type ToolFormValues,
} from "./schema";

export function CommandConsole({ tool }: { tool: ToolInfo }) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const commands = tool.commands ?? [];
  const [commandName, setCommandName] = useState(commands[0]?.name ?? "");
  const command =
    commands.find((item) => item.name === commandName) ?? commands[0];
  const [values, setValues] = useState<ToolFormValues>(() =>
    command ? defaultValues(command) : {},
  );
  const [dryRun, setDryRun] = useState(Boolean(command?.dangerous));
  const [confirmed, setConfirmed] = useState(false);
  const [validationVisible, setValidationVisible] = useState(false);

  useEffect(() => {
    if (!command) return;
    setValues(defaultValues(command));
    setDryRun(Boolean(command.dangerous));
    setConfirmed(false);
    setValidationVisible(false);
  }, [command]);

  const errors = useMemo(
    () => (command ? validateToolArguments(command, values) : {}),
    [command, values],
  );
  const history = useQuery({
    queryKey: queryKeys.tools.history(tool.id),
    queryFn: () => ipc.tools.history(tool.id).then(unwrapResult),
  });
  const execute = useMutation({
    mutationFn: () =>
      ipc.tools
        .execute({
          toolId: tool.id,
          command: command!.name,
          arguments: values,
          dryRun,
          riskConfirmed: confirmed,
          timeoutMs: 30_000,
        })
        .then(unwrapResult),
    onSuccess: () => {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.tools.history(tool.id),
      });
      void queryClient.invalidateQueries({ queryKey: queryKeys.tasks.all });
    },
  });
  const retry = useMutation({
    mutationFn: (executionId: string) =>
      ipc.tools.retry(executionId).then(unwrapResult),
    onSuccess: () =>
      void queryClient.invalidateQueries({
        queryKey: queryKeys.tools.history(tool.id),
      }),
  });
  const cancel = useMutation({
    mutationFn: (taskId: string) => ipc.tasks.cancel(taskId).then(unwrapResult),
    onSuccess: () =>
      void queryClient.invalidateQueries({
        queryKey: queryKeys.tools.history(tool.id),
      }),
  });

  if (!command)
    return (
      <p className="console-empty">{t("ui.noStructuredCommandsReported")}</p>
    );
  const blockedHealth =
    tool.health !== "healthy" && (command.dangerous || !command.readOnly);
  const hasErrors = Object.keys(errors).length > 0;
  const needsConfirmation = command.dangerous && !confirmed;

  function submit() {
    setValidationVisible(true);
    if (!hasErrors && !blockedHealth && !needsConfirmation) execute.mutate();
  }

  return (
    <section className="command-console">
      <header className="console-header">
        <div>
          <span className="tool-command">{t("ui.controlledCommand")}</span>
          <h2>
            {tool.name} {t("ui.commandCenter")}
          </h2>
        </div>
        <div className="command-flags">
          <RiskBadge
            level={command.dangerous ? "blocked" : "safe"}
            label={command.dangerous ? t("ui.dangerous") : t("ui.readOnly")}
          />
          {command.supportsStream && <code>{t("ui.stream")}</code>}
          {command.supportsCancel && <code>{t("ui.cancel")}</code>}
        </div>
      </header>

      <label className="command-picker">
        {t("ui.command")}{" "}
        <select
          value={command.name}
          onChange={(event) => setCommandName(event.target.value)}
        >
          {commands.map((item) => (
            <option key={item.name} value={item.name}>
              {item.title}
            </option>
          ))}
        </select>
        <small>{command.description}</small>
      </label>

      <SchemaForm
        command={command}
        values={values}
        errors={validationVisible ? errors : {}}
        disabled={execute.isPending}
        onChange={(field, value) =>
          setValues((current) => ({ ...current, [field.id]: value }))
        }
      />

      {command.supportsDryRun && (
        <label className="dry-run-toggle">
          <input
            type="checkbox"
            checked={dryRun}
            disabled={Boolean(command.dangerous)}
            onChange={(event) => setDryRun(event.target.checked)}
          />
          {t("ui.dryRun")} {command.dangerous && "(required by policy)"}
        </label>
      )}
      {command.dangerous && (
        <label className="risk-check">
          <input
            type="checkbox"
            checked={confirmed}
            onChange={(event) => setConfirmed(event.target.checked)}
          />
          {t("ui.iReviewedTheDryRunRequirementAndRiskImpact")}{" "}
        </label>
      )}
      {blockedHealth && (
        <p className="inline-error">
          <code>SECURITY_BLOCKED</code>{" "}
          {t("ui.untrustedOrIncompatibleToolsCannotRunThisCommand")}{" "}
        </p>
      )}

      <div className="command-preview">
        <b>{t("ui.commandPreview")}</b>
        <code>{commandPreview(tool.id, command, values, dryRun)}</code>
        <small>
          {t("ui.historyPayload")}{" "}
          {JSON.stringify(redactToolArguments(command, values))}
        </small>
      </div>
      <button
        className="primary-button"
        type="button"
        disabled={execute.isPending || blockedHealth}
        onClick={submit}
      >
        {execute.isPending
          ? t("ui.starting")
          : command.dangerous
            ? t("ui.runControlledDryRun")
            : t("ui.executeCommand")}
      </button>
      {execute.isError && (
        <p className="inline-error">
          <code>EXECUTION_FAILED</code>
        </p>
      )}

      <ExecutionResult
        execution={execute.data}
        onCancel={(taskId) => cancel.mutate(taskId)}
      />

      <div className="command-history">
        <h3>{t("ui.redactedHistory")}</h3>
        {history.data?.map((item) => (
          <article key={item.id} data-status={item.status}>
            <header>
              <code>{item.command}</code>
              <span>{item.status}</span>
            </header>
            <code>{JSON.stringify(item.arguments)}</code>
            <small>
              {t("ui.requestId")} {item.requestId} {t("ui.task")} {item.taskId}
            </small>
            {item.status === "failed" && (
              <button
                className="secondary-button"
                type="button"
                onClick={() => retry.mutate(item.id)}
              >
                {t("retry")}{" "}
              </button>
            )}
          </article>
        ))}
      </div>
    </section>
  );
}

function ExecutionResult({
  execution,
  onCancel,
}: {
  execution: ToolExecution | undefined;
  onCancel: (taskId: string) => void;
}) {
  const { t } = useI18n();
  if (!execution) return null;
  return (
    <div className="execution-stream" aria-live="polite">
      <header>
        <b>{t("ui.structuredEventStream")}</b>
        <code>{execution.requestId}</code>
      </header>
      <progress
        value={execution.progress}
        max={100}
        aria-label={t("ui.executionProgress", { value1: execution.progress })}
      />
      <ol>
        {execution.events.map((event, index) => (
          <li key={`${event.timestamp}-${index}`} data-level={event.level}>
            <time>{event.timestamp.slice(11, 19)}</time>
            <code>{event.type}</code>
            <span>{event.message}</span>
          </li>
        ))}
      </ol>
      {execution.status === "running" && (
        <button
          className="danger-button"
          type="button"
          onClick={() => onCancel(execution.taskId)}
        >
          {t("cancel")}{" "}
        </button>
      )}
    </div>
  );
}
