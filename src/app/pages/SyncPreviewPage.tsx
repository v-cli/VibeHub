import { useMutation, useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useMemo, useState } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import type { DiffKind } from "../../types/contracts";
import { PathDisplay, SearchField, StatusTag } from "../components/Primitives";
import { Page } from "./DashboardPage";
import { ErrorState, LoadingState } from "../components/AsyncStates";
import { useSyncContext } from "../../features/sync/useSyncContext";
import { SyncImpact } from "../../features/sync/SyncImpact";
import { queryKeys } from "../../lib/query/keys";
import { unwrapResult } from "../../lib/ipc/result";

const INITIAL_VISIBLE_ITEMS = 500;
const VISIBLE_ITEMS_STEP = 500;

export function SyncPreviewPage() {
  const { t } = useI18n();
  const { pairs, pair, pairId, invalid } = useSyncContext();
  const validPair = Boolean(pair);
  const profiles = useQuery({
    queryKey: queryKeys.syncProfiles.list(),
    queryFn: () => ipc.syncProfiles.list().then(unwrapResult),
  });
  const contextKey = JSON.stringify([
    pair,
    profiles.data?.find((item) => item.id === pair?.syncProfileId),
  ]);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<DiffKind | "all">("all");
  const [selectedPath, setSelectedPath] = useState("");
  const [visibleLimit, setVisibleLimit] = useState(INITIAL_VISIBLE_ITEMS);
  const workflow = useQuery({
    queryKey: ["pair-workflow-plan", pairId, contextKey],
    enabled: validPair && profiles.isSuccess,
    queryFn: async () => {
      const result = await ipc.pairs.createWorkflowPlan(pairId);
      if (!result.ok) throw result.error;
      return result.data;
    },
    retry: false,
  });
  const [workflowConfirmation, setWorkflowConfirmation] = useState<
    string | null
  >(null);
  const runWorkflow = useMutation({
    mutationFn: async () => {
      if (
        !validPair ||
        !workflow.data ||
        workflow.isFetching ||
        profiles.isError
      )
        throw new Error(t("ui.workflowPlanUnavailable"));
      if (workflow.data.writesTarget)
        throw new Error(t("ux.writesUnavailable"));
      if (workflow.data.requiresConfirmation && !workflowConfirmation) {
        const issued = await ipc.pairs.issueWorkflowConfirmation(workflow.data);
        if (!issued.ok) throw issued.error;
        setWorkflowConfirmation(issued.data.token);
        return null;
      }
      const result = await ipc.pairs.executeWorkflow({
        plan: workflow.data,
        confirmationToken: workflowConfirmation,
      });
      if (!result.ok) throw result.error;
      setWorkflowConfirmation(null);
      return result.data;
    },
  });
  const preview = useQuery({
    queryKey: ["pair-plan", pairId, contextKey],
    enabled: validPair && profiles.isSuccess,
    queryFn: async () => {
      const result = await ipc.pairs.createPlan(pairId);
      if (!result.ok) throw result.error;
      return result.data;
    },
    retry: false,
  });
  useEffect(() => {
    setWorkflowConfirmation(null);
    setSelectedPath("");
  }, [contextKey, workflow.data?.planToken]);
  const items = preview.data?.items ?? [];
  const visible = useMemo(
    () =>
      items.filter(
        (item) =>
          (kind === "all" || item.kind === kind) &&
          item.relativePath.toLowerCase().includes(query.toLowerCase()),
      ),
    [items, kind, query],
  );
  const rendered = visible.slice(0, visibleLimit);
  const active =
    items.find((item) => item.relativePath === selectedPath) ?? items[0];

  useEffect(() => {
    setVisibleLimit(INITIAL_VISIBLE_ITEMS);
  }, [kind, query, pairId]);

  return (
    <Page
      title={t("syncPlanPreview")}
      intro={t("syncPlanIntro")}
      headerActions={
        <Link className="secondary-button" to="/sync">
          ← {t("SyncPreviewPage.back")}
        </Link>
      }
      tools={
        validPair && preview.data ? (
          <>
            <div className="diff-stats">
              {(
                [
                  "added",
                  "modified",
                  "deleted",
                  "ignored",
                  "sensitive",
                  "conflict",
                  "unchanged",
                ] as DiffKind[]
              ).map((value) => (
                <button
                  type="button"
                  className={kind === value ? "active" : ""}
                  key={value}
                  onClick={() => setKind(kind === value ? "all" : value)}
                >
                  <span>{t(value)}</span>
                  <b>{preview.data.stats[value]}</b>
                </button>
              ))}
            </div>
            <div className="preview-toolbar">
              <SearchField
                value={query}
                onChange={setQuery}
                label={t("searchDiff")}
              />
              <StatusTag tone="info">{t("readOnlyPlan")}</StatusTag>
            </div>
          </>
        ) : undefined
      }
    >
      <p role="status">{t("ux.previewOnly")}</p>
      {invalid && <p role="status">{t("flow.invalid")}</p>}
      {validPair && preview.data && (
        <SyncImpact
          plan={preview.data}
          refreshing={preview.isFetching}
          onRefresh={() => void preview.refetch()}
        />
      )}
      {profiles.isError && (
        <ErrorState
          error={profiles.error}
          onRetry={() => void profiles.refetch()}
        />
      )}
      {workflow.isError && (
        <ErrorState
          error={workflow.error}
          onRetry={() => void workflow.refetch()}
        />
      )}
      {runWorkflow.isError && <ErrorState error={runWorkflow.error} />}
      {pairs.isPending && <LoadingState />}
      {pairs.isError && (
        <ErrorState error={pairs.error} onRetry={() => void pairs.refetch()} />
      )}
      {pairs.isSuccess && !validPair && (
        <div className="state-card">
          <span>{t("SyncPreviewPage.noPairSelected")}</span>
          <Link className="primary-button" to="/sync">
            {t("SyncPage.selectSyncRelationship")}
          </Link>
        </div>
      )}
      {preview.isLoading && (
        <div className="state-card preview-loading" role="status">
          <b>{t("loading")}</b>
          <span>
            {t(
              "SyncPreviewPage.scanningAndComparingDirectoriesInTheBackgroundLargeProjects",
            )}
          </span>
          <Link className="secondary-button" to="/pairs">
            {t("SyncPreviewPage.backToPairs")}
          </Link>
        </div>
      )}
      {preview.error && (
        <>
          <ErrorState
            error={preview.error}
            onRetry={() => void preview.refetch()}
          />
          <Link className="secondary-button" to="/pairs">
            {t("SyncPreviewPage.backToPairs")}
          </Link>
        </>
      )}
      {validPair && preview.data?.binding && (
        <>
          <section className="plan-context">
            <div>
              <small>{t("pair")}</small>
              <b>{pairId}</b>
              <code>{preview.data.binding.profileId}</code>
            </div>
            <div>
              <small>{t("sourceRoot")}</small>
              <PathDisplay path={preview.data.binding.sourceRoot} />
            </div>
            <div>
              <small>{t("targetRoot")}</small>
              <PathDisplay path={preview.data.binding.targetRoot} />
            </div>
            <div>
              <small>{t("ui.planToken")}</small>
              <code>{preview.data.binding.planToken.slice(0, 18)}…</code>
            </div>
          </section>
          {workflow.data && workflow.data.steps.length > 0 && (
            <section className="baseline-warning" role="status">
              <b>
                {t("SyncPreviewPage.controlledTransformValidationWorkflow")}
              </b>
              <span>
                {workflow.data.steps
                  .map(
                    (step) =>
                      `${step.order}. ${step.command.label} [${step.phase}]`,
                  )
                  .join(" · ")}
              </span>
              <small id="workflow-unavailable">
                {workflow.data.writesTarget
                  ? t("ux.writesUnavailable")
                  : t("SyncPreviewPage.validationOnlyTheTargetIsNotModified")}
              </small>
              <button
                className="secondary-button"
                type="button"
                onClick={() => runWorkflow.mutate()}
                disabled={
                  runWorkflow.isPending ||
                  workflow.isFetching ||
                  profiles.isError ||
                  workflow.data.writesTarget
                }
                aria-describedby={
                  workflow.data.writesTarget
                    ? "workflow-unavailable"
                    : undefined
                }
              >
                {workflow.data.writesTarget
                  ? t("ux.unavailable")
                  : workflowConfirmation
                    ? t("SyncPreviewPage.executeConfirmedWorkflow")
                    : workflow.data.requiresConfirmation
                      ? t("SyncPreviewPage.issueSingleUseConfirmation")
                      : t("SyncPreviewPage.runValidation")}
              </button>
              {runWorkflow.data && (
                <small>
                  {t(
                    "SyncPreviewPage.workflowExecutedAndDeclaredOutputsWereRescanned",
                  )}
                </small>
              )}
            </section>
          )}
          {preview.data.warnings.map((warning) => (
            <section
              className="baseline-warning"
              role="alert"
              key={`${warning.code}-${warning.message}`}
            >
              <b>⚠ {warning.code}</b>
              <span>{warning.message}</span>
            </section>
          ))}
          {!items.length && (
            <div className="state-card">
              {t(
                "SyncPreviewPage.noVisibleDifferencesBetweenTheTwoDirectories",
              )}
            </div>
          )}
          {!!items.length && (
            <div className="sync-preview-grid">
              <section className="preview-tree" aria-label={t("fileTree")}>
                {rendered.map((item) => (
                  <button
                    type="button"
                    key={item.relativePath}
                    className={`preview-file ${active?.relativePath === item.relativePath ? "active" : ""}`}
                    onClick={() => setSelectedPath(item.relativePath)}
                  >
                    <code>{item.relativePath}</code>
                    <StatusTag tone={tone(item.kind)}>{t(item.kind)}</StatusTag>
                    <small>{item.rule ?? item.reason}</small>
                  </button>
                ))}
                {rendered.length < visible.length && (
                  <button
                    type="button"
                    className="preview-load-more"
                    onClick={() =>
                      setVisibleLimit((current) =>
                        Math.min(current + VISIBLE_ITEMS_STEP, visible.length),
                      )
                    }
                  >
                    {t("SyncPreviewPage.loadMoreShown", {
                      value1: rendered.length,
                      value2: visible.length,
                    })}
                  </button>
                )}
              </section>
              {active && (
                <aside className="diff-inspector">
                  <header>
                    <div>
                      <small>{t("selectedFile")}</small>
                      <h2>{active.relativePath}</h2>
                    </div>
                    <StatusTag tone={tone(active.kind)}>
                      {t(active.kind)}
                    </StatusTag>
                  </header>
                  <div className="metadata-columns">
                    <section>
                      <small>{t("source")}</small>
                      <code>
                        {active.source ? `${active.source.size} bytes` : "—"}
                      </code>
                    </section>
                    <section>
                      <small>{t("target")}</small>
                      <code>
                        {active.target ? `${active.target.size} bytes` : "—"}
                      </code>
                    </section>
                  </div>
                  <p>{active.reason ?? active.rule ?? "—"}</p>
                </aside>
              )}
            </div>
          )}
        </>
      )}
    </Page>
  );
}

function tone(kind: DiffKind): "safe" | "attention" | "danger" | "neutral" {
  if (kind === "added") return "safe";
  if (kind === "modified") return "attention";
  if (kind === "sensitive" || kind === "conflict" || kind === "deleted")
    return "danger";
  return "neutral";
}
