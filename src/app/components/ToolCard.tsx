import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { ToolInfo, ToolHealth } from "../../lib/ipc/types";
import { ipc } from "../../lib/ipc";
import { ApiResponseError, unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { RiskBadge, type RiskLevel } from "./RiskBadge";

const riskByHealth: Record<ToolHealth, RiskLevel> = {
  healthy: "safe",
  missing: "attention",
  untrusted: "blocked",
  incompatible: "attention",
  error: "blocked",
};

export function ToolCard({
  tool,
  selected = false,
  onSelect,
}: {
  tool: ToolInfo;
  selected?: boolean;
  onSelect?: () => void;
}) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const refresh = useMutation({
    mutationFn: () => ipc.tools.refresh(tool.id).then(unwrapResult),
    onSuccess: (updated) =>
      queryClient.setQueryData<ToolInfo[]>(queryKeys.tools.list(), (current) =>
        current?.map((item) => (item.id === updated.id ? updated : item)),
      ),
  });
  const healthLabel = tool.health === "error" ? t("toolError") : t(tool.health);

  return (
    <article
      className={`tool-card${selected ? " selected" : ""}`}
      data-health={tool.health}
    >
      <header>
        <div>
          <span className="tool-command">{tool.id}</span>
          <h2>{tool.name}</h2>
        </div>
        <RiskBadge level={riskByHealth[tool.health]} label={healthLabel} />
      </header>
      <dl className="details-list">
        <div>
          <dt>{t("path")}</dt>
          <dd>
            <code>{tool.path ?? "—"}</code>
          </dd>
        </div>
        <div>
          <dt>{t("version")}</dt>
          <dd>{tool.version ?? "—"}</dd>
        </div>
        <div>
          <dt>{t("protocol")}</dt>
          <dd>{tool.protocolVersion ?? "—"}</dd>
        </div>
        <div>
          <dt>{t("ui.trust")}</dt>
          <dd>{tool.trustedPath ? "approved" : "not approved"}</dd>
        </div>
        <div>
          <dt>{t("ui.guiMin")}</dt>
          <dd>{tool.minimumGuiVersion ?? "—"}</dd>
        </div>
      </dl>
      <div className="capabilities">
        <b>{t("capabilities")}</b>
        <div>
          {tool.capabilities.length ? (
            tool.capabilities.map((capability) => (
              <code key={capability}>{capability}</code>
            ))
          ) : (
            <span>{t("noCapabilities")}</span>
          )}
        </div>
      </div>
      {tool.error && (
        <p className="inline-error">
          <code>{tool.error.code}</code>
        </p>
      )}
      {refresh.isError && (
        <p className="inline-error">
          <code>
            {refresh.error instanceof ApiResponseError
              ? refresh.error.code
              : "INTERNAL_ERROR"}
          </code>
        </p>
      )}
      {tool.upgradeAdvice && (
        <p className="tool-advice">{tool.upgradeAdvice}</p>
      )}
      <div className="tool-actions">
        <button
          className="secondary-button"
          type="button"
          disabled={refresh.isPending}
          onClick={() => refresh.mutate()}
        >
          {refresh.isPending ? t("loading") : `↻ ${t("refresh")}`}
        </button>
        {tool.commands && tool.commands.length > 0 && (
          <button className="primary-button" type="button" onClick={onSelect}>
            {selected
              ? t("ui.commandCenterOpen")
              : t("ui.openCommands", { value1: tool.commands.length })}
          </button>
        )}
      </div>
    </article>
  );
}
