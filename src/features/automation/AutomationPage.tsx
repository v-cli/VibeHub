import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { StatusTag } from "../../app/components/Primitives";
import { Page } from "../../app/pages/DashboardPage";
import "./automation.css";

type Strategy = "plan_only" | "local_sync";

export function AutomationPage() {
  const { t } = useI18n();
  const [enabled, setEnabled] = useState(false);
  const [strategy, setStrategy] = useState<Strategy>("plan_only");
  const [approvedProfile, setApprovedProfile] = useState("");
  const [pairId, setPairId] = useState("");
  const queryClient = useQueryClient();
  const definitions = useQuery({
    queryKey: ["automation-definitions"],
    queryFn: async () => {
      const result = await ipc.automation.list();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const runs = useQuery({
    queryKey: ["automation-runs"],
    queryFn: async () => {
      const result = await ipc.automation.listRuns();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const runNow = useMutation({
    mutationFn: async (id: string) => {
      const result = await ipc.automation.runNow(id);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: ["automation-runs"] }),
  });
  const toggle = useMutation({
    mutationFn: async ({ id, enabled }: { id: string; enabled: boolean }) => {
      const result = await ipc.automation.setEnabled(id, enabled);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: ["automation-definitions"] }),
  });
  const save = useMutation({
    mutationFn: async () => {
      const now = Date.now();
      const result = await ipc.automation.save({
        id: "default-local-policy",
        name: "Default local automation",
        enabled,
        schedule: { kind: "interval", every_seconds: 3600 },
        timezoneOffsetMinutes: 0,
        missedRunPolicy: "run_once",
        maxCatchUpRuns: 3,
        maxConcurrentRuns: 1,
        disableAfterFailures: 5,
        consecutiveFailures: 0,
        backoffUntilMs: null,
        lastScheduledAtMs: null,
        nextRunAtMs: now + 3600000,
        authorization: {
          allowSnapshot: false,
          approvedSyncProfileId:
            strategy === "local_sync" ? approvedProfile : null,
          push: null,
        },
        steps: [
          {
            id: "plan",
            capability: strategy === "local_sync" ? "sync" : "diff",
            resourceKey: `pair:${pairId}`,
            failurePolicy: "stop",
          },
        ],
        createdAtMs: now,
        updatedAtMs: now,
      });
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: ["automation-definitions"] }),
  });
  return (
    <Page
      title={t("AppLayout.automation")}
      intro={t("AutomationPage.planOnlyByDefaultLocalSyncRequiresAPre")}
    >
      <section className="automation-policy">
        <header>
          <div>
            <h2>{t("AutomationPage.safeDefaultPolicy")}</h2>
            <p>
              {t(
                "AutomationPage.planningAndLocalWritesAreSeparateRemoteWritesAlways",
              )}
            </p>
          </div>
          <StatusTag tone={enabled ? "attention" : "safe"}>
            {enabled ? t("enabled") : t("AutomationPage.disabledByDefault")}
          </StatusTag>
        </header>
        <label className="check-row">
          <input
            type="checkbox"
            checked={enabled}
            onChange={(event) => setEnabled(event.target.checked)}
          />
          {t("AutomationPage.enableThisAutomationDefinition")}
        </label>
        <label>
          {t("AutomationPage.executionStrategy")}
          <select
            value={strategy}
            onChange={(event) => setStrategy(event.target.value as Strategy)}
          >
            <option value="plan_only">
              {t("AutomationPage.planOnlyRecommended")}
            </option>
            <option value="local_sync">
              {t("AutomationPage.preApprovedLocalSync")}
            </option>
          </select>
        </label>
        <label>
          {t("AutomationPage.targetPairID")}
          <input
            value={pairId}
            onChange={(event) => setPairId(event.target.value)}
            placeholder="pair-id"
          />
        </label>
        {strategy === "local_sync" && (
          <label>
            {t("AutomationPage.preApprovedProfileID")}
            <input
              value={approvedProfile}
              onChange={(event) => setApprovedProfile(event.target.value)}
              placeholder="profile-id"
            />
            <small>
              {t(
                "AutomationPage.writesSensitiveOrConflictFindingsStopTheBasicRunner",
              )}
            </small>
          </label>
        )}
        <div className="automation-boundaries">
          {[
            t("AutomationPage.noAutomaticCommit"),
            t("AutomationPage.noAutomaticPushRelease"),
            t("AutomationPage.forceIsForbidden"),
            t("AutomationPage.noBidirectionalDeleteMirror"),
          ].map((item) => (
            <span key={item}>🔒 {item}</span>
          ))}
        </div>
        <button
          className="primary-button"
          type="button"
          onClick={() => save.mutate()}
          disabled={
            !enabled ||
            save.isPending ||
            !pairId.trim() ||
            (strategy === "local_sync" && !approvedProfile.trim())
          }
        >
          {t("AutomationPage.saveControlledDefinition")}
        </button>
        {save.isSuccess && (
          <StatusTag tone="safe">{t("AutomationPage.persisted")}</StatusTag>
        )}
        {definitions.data?.map((definition) => (
          <div key={definition.id} className="automation-definition-row">
            <small>
              {definition.name} · {definition.enabled ? "enabled" : "paused"}
            </small>
            <button
              type="button"
              onClick={() =>
                toggle.mutate({
                  id: definition.id,
                  enabled: !definition.enabled,
                })
              }
            >
              {definition.enabled
                ? t("AutomationPage.pause")
                : t("AutomationPage.enable")}
            </button>
            <button type="button" onClick={() => runNow.mutate(definition.id)}>
              {t("AutomationPage.runNow")}
            </button>
          </div>
        ))}
        {runs.data?.slice(0, 5).map((run) => (
          <small key={run.id}>
            {run.status} · {new Date(run.triggeredAtMs).toLocaleString()}{" "}
            {run.errorCode ?? ""}
          </small>
        ))}
      </section>
    </Page>
  );
}
