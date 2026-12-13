import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Page } from "../../app/pages/DashboardPage";
import { ErrorState, LoadingState } from "../../app/components/AsyncStates";
import { PathDisplay } from "../../app/components/Primitives";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import type { ProjectPair } from "../../types/contracts";
import { useProjectContext } from "./useProjectContext";
import { AcfContextPanel } from "./AcfContextPanel";

function Relationship({ pair }: { pair: ProjectPair }) {
  const { t } = useI18n();
  const source = useQuery({
    queryKey: queryKeys.projects.detail(pair.privateProjectId),
    queryFn: () => ipc.projects.get(pair.privateProjectId).then(unwrapResult),
  });
  const target = useQuery({
    queryKey: queryKeys.projects.detail(pair.gitProjectId),
    queryFn: () => ipc.projects.get(pair.gitProjectId).then(unwrapResult),
  });
  const profiles = useQuery({
    queryKey: queryKeys.syncProfiles.list(),
    queryFn: () => ipc.syncProfiles.list().then(unwrapResult),
  });
  const profile = profiles.data?.find((item) => item.id === pair.syncProfileId);
  return (
    <section className="sync-flow" aria-label={pair.name}>
      <h3>{pair.name}</h3>
      {[source, target, profiles].map(
        (query, index) =>
          query.isError && (
            <ErrorState
              key={index}
              error={query.error}
              onRetry={() => void query.refetch()}
            />
          ),
      )}
      <div className="sync-path-map sync-flow-grid">
        <section>
          <h4>{t("sourceRoot")}</h4>
          <b>{source.data?.name ?? t("flow.missing")}</b>
          {source.data && (
            <PathDisplay
              path={
                pair.sourceSubpath
                  ? `${source.data.path.replace(/[\\/]+$/, "")}/${pair.sourceSubpath}`
                  : source.data.path
              }
            />
          )}
        </section>
        <div className="sync-flow-arrow">
          <span aria-hidden="true">
            {pair.syncDirection === "bidirectional" ? "↔" : "→"}
          </span>
          <small>{t("localSync")}</small>
        </div>
        <section>
          <h4>{t("flow.rules")}</h4>
          <b>{profile?.name ?? t("flow.missing")}</b>
          <Link to="/pairs">{t("flow.rulesAction")}</Link>
        </section>
        <div className="sync-flow-arrow">
          <span aria-hidden="true">
            {pair.syncDirection === "bidirectional" ? "↔" : "→"}
          </span>
        </div>
        <section>
          <h4>{t("targetRoot")}</h4>
          <b>{target.data?.name ?? t("flow.missing")}</b>
          {target.data && <PathDisplay path={target.data.path} />}
        </section>
      </div>
      <p>
        {t(
          pair.syncDirection === "bidirectional"
            ? "center.bidirectional"
            : "center.oneWay",
        )}
      </p>
      <div className="dialog-actions">
        <Link to="/pairs">Review legacy pair before explicit VR migration</Link>
      </div>
    </section>
  );
}

export function ProjectCenterPage() {
  const { t } = useI18n();
  const { project, requestedId, query } = useProjectContext();
  const pairs = useQuery({
    queryKey: queryKeys.pairs.list(),
    queryFn: () => ipc.pairs.list().then(unwrapResult),
    enabled: Boolean(project),
  });
  const related =
    pairs.data?.filter(
      (pair) =>
        pair.privateProjectId === project?.id ||
        pair.gitProjectId === project?.id,
    ) ?? [];
  return (
    <Page
      title={t("center.title")}
      intro={t("center.intro")}
      headerActions={<Link to="/projects">{t("projects")}</Link>}
    >
      {!requestedId && <p>{t("center.choose")}</p>}
      {requestedId && query.isPending && <LoadingState />}
      {query.isError && (
        <>
          <p>{t("efficiency.lookupFailed")}</p>
          <ErrorState
            error={query.error}
            onRetry={() => void query.refetch()}
          />
          <Link to="/projects">{t("efficiency.manage")}</Link>
        </>
      )}
      {query.isSuccess && !project && (
        <p role="status">{t("center.unavailable")}</p>
      )}
      {project && (
        <>
          <section className="profile-section">
            <h2>{project.name}</h2>
            <PathDisplay path={project.path} />
            {project.status !== "ready" && (
              <section role="status">
                <h3>{t("efficiency.diagnosis")}</h3>
                <p>{t("efficiency.unavailable")}</p>
                <p>{t("efficiency.safeRepair")}</p>
                <Link to="/workspaces">{t("workspaces")}</Link>
              </section>
            )}
            <Link to="/snapshots" search={{ projectId: project.id }}>
              {t("snapshots")}
            </Link>
          </section>
          {project.status === "ready" && (
            <AcfContextPanel key={project.id} projectId={project.id} />
          )}
          <section aria-label={t("center.relationships")}>
            <h2>{t("center.relationships")}</h2>
            <p>{t("center.boundaries")}</p>
            {pairs.isPending && <LoadingState />}
            {pairs.isError && (
              <ErrorState
                error={pairs.error}
                onRetry={() => void pairs.refetch()}
              />
            )}
            {pairs.isSuccess && !related.length && (
              <p>
                {t("center.noPairs")}{" "}
                <Link to="/pairs">{t("SyncPage.managePairs")}</Link>
              </p>
            )}
            {related.map((pair) => (
              <Relationship key={pair.id} pair={pair} />
            ))}
            <section className="profile-section">
              <h3>{t("center.backup")}</h3>
              <p>{t("center.backupBoundary")}</p>
              <Link to="/snapshots" search={{ projectId: project.id }}>
                {t("snapshots")}
              </Link>
            </section>
          </section>
        </>
      )}
    </Page>
  );
}
