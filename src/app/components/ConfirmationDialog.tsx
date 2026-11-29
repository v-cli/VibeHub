import { useEffect, useId, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import type { TaskInfo } from "../../lib/ipc/types";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { RiskBadge, type RiskLevel } from "./RiskBadge";

const riskTone: Record<string, RiskLevel> = {
  read_only: "safe",
  reversible_write: "attention",
  remote_change: "attention",
  destructive: "blocked",
};

export function ConfirmationDialog({
  confirmationId,
  onClose,
}: {
  confirmationId: string | null;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const titleId = useId();
  const inputRef = useRef<HTMLInputElement>(null);
  const queryClient = useQueryClient();
  const [token, setToken] = useState("");
  const query = useQuery({
    queryKey: queryKeys.confirmations.detail(confirmationId ?? "none"),
    queryFn: () => ipc.confirmations.get(confirmationId!).then(unwrapResult),
    enabled: Boolean(confirmationId),
  });
  const confirm = useMutation({
    mutationFn: () =>
      ipc.confirmations
        .confirm({
          id: query.data!.id,
          planHash: query.data!.planHash,
          confirmationToken: token,
        })
        .then(unwrapResult),
    onSuccess: ({ task }) => {
      queryClient.setQueryData<TaskInfo[]>(queryKeys.tasks.list(), (current) =>
        current?.map((item) => (item.id === task.id ? task : item)),
      );
      onClose();
    },
  });

  useEffect(() => {
    if (!confirmationId) return;
    setToken("");
    const timer = window.setTimeout(() => inputRef.current?.focus(), 0);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("keydown", onKey);
    };
  }, [confirmationId, onClose]);

  if (!confirmationId) return null;
  return (
    <div className="overlay" role="presentation">
      <section
        className="dialog confirmation-dialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={titleId}
      >
        <header>
          <h2 id={titleId}>
            {t("ConfirmationDialog.unifiedRiskConfirmation")}
          </h2>
          <button type="button" onClick={onClose} aria-label={t("ui.close")}>
            ×
          </button>
        </header>
        {query.isPending ? (
          <p role="status">{t("ConfirmationDialog.validatingPlanBinding")}</p>
        ) : query.isError ? (
          <p className="inline-error">
            <code>
              {(query.error as { code?: string }).code ?? "INTERNAL_ERROR"}
            </code>
          </p>
        ) : (
          <div className="confirmation-plan">
            <RiskBadge
              level={riskTone[query.data.risk]}
              label={riskLabel(query.data.risk, t)}
            />
            <h3>{query.data.operation}</h3>
            <dl className="confirmation-details">
              <div>
                <dt>{t("ConfirmationDialog.affectedObjects")}</dt>
                <dd>{query.data.affectedObjects.join(" · ")}</dd>
              </div>
              <div>
                <dt>{t("ConfirmationDialog.files")}</dt>
                <dd>{query.data.fileCount}</dd>
              </div>
              <div>
                <dt>{t("ConfirmationDialog.backup")}</dt>
                <dd>{query.data.backup ?? t("ConfirmationDialog.none")}</dd>
              </div>
              <div>
                <dt>{t("ConfirmationDialog.remote")}</dt>
                <dd>{query.data.remote ?? t("ConfirmationDialog.none")}</dd>
              </div>
              <div>
                <dt>{t("ConfirmationDialog.identity")}</dt>
                <dd>
                  {query.data.identity ?? t("ConfirmationDialog.notApplicable")}
                </dd>
              </div>
              <div>
                <dt>{t("ConfirmationDialog.reversible")}</dt>
                <dd>
                  {query.data.reversible
                    ? t("ConfirmationDialog.yes")
                    : t("ConfirmationDialog.no")}
                </dd>
              </div>
              <div>
                <dt>{t("ui.planHash")}</dt>
                <dd>
                  <code>{query.data.planHash}</code>
                </dd>
              </div>
            </dl>
            <label className="form-field">
              {t("ConfirmationDialog.enterConfirmationToken")}
              {query.data.confirmationToken}
              <input
                ref={inputRef}
                aria-label={t("ui.confirmationToken")}
                value={token}
                onChange={(event) => setToken(event.target.value)}
              />
            </label>
            {confirm.isError && (
              <p className="inline-error">
                <code>
                  {(confirm.error as { code?: string }).code ?? "CONFLICT"}
                </code>
                {t(
                  "ConfirmationDialog.theConfirmationTokenDoesNotMatchThePlanHash",
                )}
              </p>
            )}
            <div className="dialog-actions">
              <button
                className="secondary-button"
                type="button"
                onClick={onClose}
              >
                {t("cancel")}
              </button>
              <button
                className="danger-button"
                type="button"
                disabled={
                  token !== query.data.confirmationToken || confirm.isPending
                }
                onClick={() => confirm.mutate()}
              >
                {t("ConfirmationDialog.confirmBoundPlan")}
              </button>
            </div>
          </div>
        )}
      </section>
    </div>
  );
}

function riskLabel(
  risk: string,
  t: import("../../lib/i18n/messages").Translate,
) {
  return (
    {
      read_only: t("ConfirmationDialog.readOnly"),
      reversible_write: t("ConfirmationDialog.reversibleWrite"),
      remote_change: t("ConfirmationDialog.remoteChange"),
      destructive: t("ConfirmationDialog.destructive"),
    }[risk] ?? risk
  );
}
