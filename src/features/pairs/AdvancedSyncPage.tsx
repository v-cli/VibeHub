import { useMutation, useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { Link } from "@tanstack/react-router";
import { useSyncContext } from "../sync/useSyncContext";
import { ErrorState, LoadingState } from "../../app/components/AsyncStates";
import { Page } from "../../app/pages/DashboardPage";
import { StatusTag } from "../../app/components/Primitives";
import { ipc } from "../../lib/ipc";
import { useI18n } from "../../lib/i18n/I18nProvider";
import type {
  AdvancedConflictResolution,
  AdvancedSyncSettings,
  ConflictDecision,
} from "../../types/contracts";

export function AdvancedSyncPage() {
  const { t } = useI18n();
  const { pairId, pair, pairs, invalid } = useSyncContext();
  const contextKey = JSON.stringify(pair);
  const [deletes, setDeletes] = useState(false);
  const [mirror, setMirror] = useState(false);
  const [typed, setTyped] = useState("");
  const [decisions, setDecisions] = useState<
    Record<string, AdvancedConflictResolution>
  >({});
  useEffect(() => {
    setDecisions({});
    setTyped("");
    setDeletes(false);
    setMirror(false);
  }, [contextKey]);
  const settings: AdvancedSyncSettings = {
    advancedModeEnabled: true,
    mode: "bidirectional",
    propagateDeletes: deletes,
    mirrorEnabled: mirror,
  };
  const plan = useQuery({
    queryKey: ["advanced-sync-plan", pairId, contextKey, deletes, mirror],
    enabled:
      Boolean(pairId) && (!deletes || typed === "ENABLE DESTRUCTIVE SYNC"),
    queryFn: async () => {
      const result = await ipc.pairs.createBidirectionalPlan(pairId, settings);
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const decisionList = useMemo<ConflictDecision[]>(
    () =>
      plan.data?.items
        .filter((item) => item.requiresResolution)
        .map((item) => ({
          relativePath: item.relativePath,
          resolution: decisions[item.relativePath] ?? "skip",
        })) ?? [],
    [plan.data, decisions],
  );
  const apply = useMutation({
    mutationFn: async () => {
      if (!plan.data) throw new Error(t("ui.planUnavailable"));
      const resolved = await ipc.pairs.resolveBidirectionalPlan(
        plan.data.planToken,
        decisionList,
      );
      if (!resolved.ok) throw resolved.error;
      const challenge = await ipc.pairs.issueAdvancedConfirmation(
        plan.data.planToken,
        resolved.data.resolutionToken,
        settings,
      );
      if (!challenge.ok) throw challenge.error;
      const result = await ipc.pairs.applyBidirectional({
        plan: plan.data,
        settings,
        resolution: resolved.data,
        decisions: decisionList,
        confirmationToken: challenge.data.token,
      });
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  return (
    <Page
      title={t("AdvancedSyncPage.advancedBidirectionalSync")}
      intro={t(
        "AdvancedSyncPage.everyConflictRequiresAnExplicitDecisionApplyRequiresA",
      )}
    >
      <p role="status" className="baseline-warning">
        {t(
          "AdvancedSyncPage.experimentalPreviewOnlyWritesAreDisabledUntilUnifiedPolicies",
        )}
      </p>
      {pairs.isPending && <LoadingState />}
      {pairs.isError && (
        <ErrorState error={pairs.error} onRetry={() => void pairs.refetch()} />
      )}
      {invalid && <p role="status">{t("flow.invalid")}</p>}
      <Link to="/sync">{t("SyncPage.selectSyncRelationship")}</Link>
      {plan.error && <p role="alert">{plan.error.message}</p>}
      {apply.error && <p role="alert">{apply.error.message}</p>}
      {!pairId && (
        <StatusTag tone="danger">
          {t("AdvancedSyncPage.selectATargetFromThePairsPageFirst")}
        </StatusTag>
      )}
      <section className="baseline-warning">
        <label className="check-row">
          <input
            type="checkbox"
            checked={deletes}
            onChange={(event) => {
              setDeletes(event.target.checked);
              if (!event.target.checked) setMirror(false);
            }}
          />
          {t("AdvancedSyncPage.propagateDeletes")}
        </label>
        <label className="check-row">
          <input
            type="checkbox"
            disabled={!deletes}
            checked={mirror}
            onChange={(event) => setMirror(event.target.checked)}
          />
          Mirror
        </label>
        {deletes && (
          <label>
            {t("AdvancedSyncPage.typeENABLEDESTRUCTIVESYNC")}
            <input
              value={typed}
              onChange={(event) => setTyped(event.target.value)}
            />
          </label>
        )}
      </section>
      {plan.isLoading && <p>{t("AdvancedSyncPage.scanning")}</p>}
      {plan.data && (
        <section className="diff-list">
          <header>
            <b>
              {plan.data.conflicts} {t("ui.conflicts")}{" "}
              {plan.data.deleteChanges} {t("ui.deletes")}{" "}
            </b>
          </header>
          {plan.data.items.map((item) => (
            <article key={item.relativePath}>
              <code>{item.relativePath}</code>
              <StatusTag
                tone={
                  item.inboundBlocked || item.requiresResolution
                    ? "danger"
                    : "neutral"
                }
              >
                {item.change}
              </StatusTag>
              {item.reason && <small>{item.reason}</small>}
              {item.requiresResolution && (
                <select
                  value={decisions[item.relativePath] ?? "skip"}
                  onChange={(event) =>
                    setDecisions((value) => ({
                      ...value,
                      [item.relativePath]: event.target
                        .value as AdvancedConflictResolution,
                    }))
                  }
                >
                  <option value="skip">{t("ui.skip")}</option>
                  <option value="use_private" disabled={item.inboundBlocked}>
                    {t("ui.usePrivate")}{" "}
                  </option>
                  <option value="keep_git" disabled={item.inboundBlocked}>
                    {t("ui.keepGit")}{" "}
                  </option>
                </select>
              )}
            </article>
          ))}
        </section>
      )}
      <button
        className="danger-button"
        type="button"
        disabled={true}
        onClick={() => apply.mutate()}
      >
        {t("AdvancedSyncPage.confirmAndApply")}
      </button>
      {apply.data && (
        <StatusTag tone="safe">
          {t("AdvancedSyncPage.completedGitPrivateManifestV", {
            value1: apply.data.copiedToGit,
            value2: apply.data.copiedToPrivate,
            value3: apply.data.manifestVersion ?? "?",
          })}
        </StatusTag>
      )}
    </Page>
  );
}
