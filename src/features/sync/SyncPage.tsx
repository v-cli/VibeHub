import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useSyncContext } from "./useSyncContext";
import { SyncFlow } from "./SyncFlow";
import { Page } from "../../app/pages/DashboardPage";
import { StatusTag } from "../../app/components/Primitives";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import { ErrorState, LoadingState } from "../../app/components/AsyncStates";
import { queryKeys } from "../../lib/query/keys";

export function SyncPage() {
  const { t } = useI18n();
  const {
    pairs,
    pair: selectedPair,
    pairId,
    selectPair: setPairId,
    invalid,
  } = useSyncContext();
  const sourceQuery = useQuery({
    queryKey: queryKeys.projects.detail(selectedPair?.privateProjectId ?? ""),
    enabled: Boolean(selectedPair),
    queryFn: () =>
      ipc.projects.get(selectedPair!.privateProjectId).then(unwrapResult),
  });
  const targetQuery = useQuery({
    queryKey: queryKeys.projects.detail(selectedPair?.gitProjectId ?? ""),
    enabled: Boolean(selectedPair),
    queryFn: () =>
      ipc.projects.get(selectedPair!.gitProjectId).then(unwrapResult),
  });
  const profiles = useQuery({
    queryKey: queryKeys.syncProfiles.list(),
    queryFn: () => ipc.syncProfiles.list().then(unwrapResult),
  });
  const profile = profiles.data?.find(
    (item) => item.id === selectedPair?.syncProfileId,
  );

  const health = useQuery({
    queryKey: ["vr-health", pairId],
    enabled: Boolean(selectedPair),
    queryFn: () => ipc.vibeRemote.overview(pairId).then(unwrapResult),
    retry: false,
  });

  const source = sourceQuery.data;
  const target = targetQuery.data;
  const ready =
    Boolean(source && target && profile) &&
    !sourceQuery.isError &&
    !targetQuery.isError &&
    !profiles.isError;

  return (
    <Page
      title={t("localSync")}
      intro={t(
        "SyncPage.createTheSingleAuthoritativeVibeHubControlledPlanBetweenPrivate",
      )}
      headerActions={
        <Link className="secondary-button" to="/pairs">
          {t("SyncPage.managePairs")}
        </Link>
      }
    >
      <section className="profile-section">
        <div className="section-heading sync-relationship-heading">
          <div>
            <h2>{t("SyncPage.selectSyncRelationship")}</h2>
            <small>
              {t("ui.vibehubControlledPlanVibeRemoteEngineProtocolV1")}{" "}
            </small>
          </div>
          <div className="sync-relationship-actions">
            <label className="sync-pair-selector">
              <span>{t("ui.select")}</span>
              <select
                aria-label={t("ui.localSyncPair")}
                value={pairId}
                onChange={(event) => setPairId(event.target.value)}
              >
                <option value="">{t("SnapshotsPage.selectAPair")}</option>
                {(pairs.data ?? []).map((pair) => (
                  <option key={pair.id} value={pair.id}>
                    {pair.name}
                  </option>
                ))}
              </select>
            </label>
            {health.data && (
              <StatusTag
                tone={health.data.doctor.warnings.length ? "attention" : "safe"}
              >
                {t("SyncPage.syncEngine")} · vr{" "}
                {health.data.doctor.warnings.length
                  ? t("DashboardPage.attention")
                  : t("DashboardPage.healthy")}
              </StatusTag>
            )}
          </div>
        </div>
        {pairs.isPending && <LoadingState />}
        {pairs.isError && (
          <ErrorState
            error={pairs.error}
            onRetry={() => void pairs.refetch()}
          />
        )}
        {[sourceQuery, targetQuery, profiles].map(
          (query, index) =>
            query.isError && (
              <ErrorState
                key={index}
                error={query.error}
                onRetry={() => void query.refetch()}
              />
            ),
        )}
        {invalid && <p role="status">{t("flow.invalid")}</p>}
        {pairs.isSuccess && !selectedPair && (
          <div className="state-card">
            <p>{t("SyncPreviewPage.noPairSelected")}</p>
            <Link to="/pairs">{t("SyncPage.managePairs")}</Link>
          </div>
        )}
        {health.isLoading && selectedPair && (
          <small>{t("SyncPage.checkingSyncEngine")}</small>
        )}
        {health.error && (
          <div className="workspace-alert danger-alert" role="alert">
            <b>{apiErrorLabel(health.error)}</b>
            <span>
              {t("SyncPage.installOrRefreshVibeRemoteFromCLIToolsFirst")}
            </span>
          </div>
        )}
        {selectedPair && (
          <SyncFlow
            pair={selectedPair}
            source={
              source
                ? {
                    name: source.name,
                    path: selectedPair.sourceSubpath
                      ? `${source.path.replace(/[\\/]+$/, "")}/${selectedPair.sourceSubpath}`
                      : source.path,
                  }
                : undefined
            }
            target={target}
            profile={profile}
            loading={
              sourceQuery.isLoading ||
              targetQuery.isLoading ||
              profiles.isLoading
            }
          />
        )}
      </section>

      {selectedPair && (
        <section className="profile-section">
          <div className="section-heading">
            <div>
              <h2>{t("SyncPage.controlledSyncPlan")}</h2>
              <small>
                {t(
                  "SyncPage.directionExcludesSensitiveFileHandlingAndDeletionPolicyCome",
                )}
              </small>
            </div>
            <StatusTag tone="info">{t("ux.previewDirection")}</StatusTag>
          </div>
          <div className="baseline-warning" role="status">
            <b>{t("ux.previewDirection")}</b>
            <span>{t("ux.previewOnly")}</span>
            {selectedPair.syncDirection === "bidirectional" && (
              <span>{t("ux.bidirectionalPreview")}</span>
            )}
          </div>
          <div className="dialog-actions">
            <Link className="secondary-button" to="/pairs">
              {t("SyncPage.editPairAndProfile")}
            </Link>
            {selectedPair.syncDirection === "bidirectional" && (
              <Link
                className="secondary-button"
                to="/advanced-sync"
                onClick={() => {
                  sessionStorage.setItem("vibegui:selected-pair", pairId);
                  localStorage.setItem("vibegui:selected-pair", pairId);
                }}
              >
                {t("SyncPage.resolveConflicts")}
              </Link>
            )}
            {!ready && <p role="status">{t("flow.missing")}</p>}
            {ready && (
              <Link
                className="primary-button"
                to="/sync-preview"
                onClick={() => {
                  sessionStorage.setItem("vibegui:selected-pair", pairId);
                  localStorage.setItem("vibegui:selected-pair", pairId);
                }}
              >
                {t("SyncPage.generateControlledSyncPlan")}
              </Link>
            )}
          </div>
        </section>
      )}
    </Page>
  );
}
