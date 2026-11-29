import { Link } from "@tanstack/react-router";
import { useQuery } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ErrorState, LoadingState } from "../components/AsyncStates";
import { RiskBadge } from "../components/RiskBadge";
import { TaskCard } from "../components/TaskCard";
import { RecoveryReview } from "../components/RecoveryReview";
import { ProjectShortcuts } from "../../features/projects/ProjectShortcuts";

export function DashboardPage() {
  const { t } = useI18n();
  const recovery = useQuery({
    queryKey: ["sync-recovery"],
    queryFn: () => ipc.syncRecovery.list().then(unwrapResult),
    refetchInterval: 30_000,
  });
  const tools = useQuery({
    queryKey: queryKeys.tools.list(),
    queryFn: () => ipc.tools.list().then(unwrapResult),
  });
  const tasks = useQuery({
    queryKey: queryKeys.tasks.list(),
    queryFn: () => ipc.tasks.list().then(unwrapResult),
  });
  const workspaces = useQuery({
    queryKey: queryKeys.workspaces.list(),
    queryFn: () => ipc.workspaces.list().then(unwrapResult),
  });
  const projects = useQuery({
    queryKey: queryKeys.projects.list({ dashboard: true }),
    queryFn: () =>
      ipc.projects.list({ page: 1, pageSize: 100 }).then(unwrapResult),
  });
  const pairs = useQuery({
    queryKey: queryKeys.pairs.list(),
    queryFn: () => ipc.pairs.list().then(unwrapResult),
  });
  const healthy =
    tools.data?.filter((tool) => tool.health === "healthy").length ?? 0;
  const running =
    tasks.data?.filter((task) => task.status === "running").length ?? 0;
  const failed =
    tasks.data?.filter((task) => task.status === "failed").length ?? 0;
  const alertsAvailable = [projects, tools, tasks].every(
    (query) => query.isSuccess,
  );
  const alerts = [
    projects.data?.items.some((project) => project.status === "offline") && {
      tone: "attention",
      title: t("DashboardPage.projectsOffline"),
      detail: t("DashboardPage.someIndexedObjectsAreCurrentlyUnavailable"),
      to: "/projects",
    },
    tools.data?.some((tool) => tool.error?.code === "AUTH_REQUIRED") && {
      tone: "blocked",
      title: t("DashboardPage.authenticationFailed"),
      detail: t("DashboardPage.remoteOperationsRequireIdentityVerification"),
      to: "/git",
    },
    tasks.data?.some((task) => task.status === "waiting_confirmation") && {
      tone: "blocked",
      title: t("DashboardPage.riskConfirmationPending"),
      detail: t(
        "DashboardPage.aRiskyOperationIsWaitingForPlanBoundConfirmation",
      ),
      to: "/tasks",
    },
    tools.data?.some((tool) => tool.health === "incompatible") && {
      tone: "attention",
      title: t("DashboardPage.doctorRecommendation"),
      detail: t("DashboardPage.aToolProtocolIsIncompatibleRunDoctorOrUpgrade"),
      to: "/tools",
    },
  ].filter(Boolean) as Array<{
    tone: "attention" | "blocked";
    title: string;
    detail: string;
    to: string;
  }>;

  return (
    <Page
      title={t("dashboard")}
      intro={t(
        "DashboardPage.aUnifiedControlPlaneForWorkspacesProjectsPairsTools",
      )}
    >
      <section className="security-banner" aria-label={t("start.title")}>
        <div>
          <h2>{t("start.title")}</h2>
          <p>{t("start.intro")}</p>
        </div>
        <Link to="/getting-started">{t("start.open")}</Link>
      </section>
      <ProjectShortcuts />
      {recovery.isPending && (
        <p role="status">{t("DashboardPage.checkingSyncRecoveryStatus")}</p>
      )}
      {recovery.isError && (
        <div role="alert">
          <p>
            {t("DashboardPage.syncRecoveryInspectionIsUnavailableThisIsNotA")}
          </p>
          <button onClick={() => void recovery.refetch()}>
            {t("DashboardPage.retryInspection")}
          </button>
        </div>
      )}
      {!!recovery.data?.length && (
        <section
          role="alert"
          aria-label={t("DashboardPage.syncRecoveryRequiresReview")}
        >
          <h2>{t("DashboardPage.syncRecoveryRequiresReview")}</h2>
          <p>
            {t(
              "DashboardPage.recoveryRecordsAreNotReplayedOrDeletedAutomaticallyPreserve",
            )}
          </p>
          <ul>
            {recovery.data.map((notice) => (
              <li key={`${notice.pairId}:${notice.projectId}`}>
                {notice.pairId} / {notice.projectId}:{" "}
                {notice.state === "review_required"
                  ? t("DashboardPage.recordsRequiringReview", {
                      value1: notice.pendingRecords,
                    })
                  : t("DashboardPage.directoryInaccessibleOrInspectionFailed")}
              </li>
            ))}
          </ul>
          <RecoveryReview notices={recovery.data} />
        </section>
      )}
      <section className="health-summary" aria-label={t("ui.healthSummary")}>
        <DashboardSection label={t("ui.workspace")} query={workspaces}>
          <Health
            label={t("ui.workspace")}
            value={workspaces.data?.length ?? 0}
          />
          <Link to="/workspaces">{t("DashboardPage.scanWorkspace")}</Link>
        </DashboardSection>
        <DashboardSection label={t("project")} query={projects}>
          <Health label={t("project")} value={projects.data?.total ?? 0} />
          <Link to="/projects">{t("projects")}</Link>
        </DashboardSection>
        <DashboardSection label={t("ui.pair")} query={pairs}>
          <Health label={t("ui.pair")} value={pairs.data?.length ?? 0} />
          <Link to="/pairs">{t("SyncPage.managePairs")}</Link>
        </DashboardSection>
        <DashboardSection label={t("ui.tool")} query={tools}>
          <Health
            label={t("ui.tool")}
            value={healthy}
            total={tools.data?.length ?? 0}
          />
          <Link to="/tools">{t("tools")}</Link>
        </DashboardSection>
      </section>
      <section className="metric-grid" aria-label={t("overview")}>
        <Metric
          title={t("toolHealth")}
          value={tools.isSuccess ? `${healthy} / ${tools.data.length}` : "—"}
          index="01"
        />
        <Metric
          title={t("runningTasks")}
          value={tasks.isSuccess ? String(running) : "—"}
          index="02"
          live
        />
        <Metric
          title={t("failedTasks")}
          value={tasks.isSuccess ? String(failed) : "—"}
          index="03"
          danger
        />
      </section>
      <section className="dashboard-alerts" aria-label={t("ui.riskAlerts")}>
        <div className="section-heading">
          <h2>{t("DashboardPage.riskAndAvailabilityAlerts")}</h2>
          <small>{t("ui.sensitiveConflictStoreAuthStalePlan")}</small>
        </div>
        {!alertsAvailable ? (
          <p>{t("ux.alertsIncomplete")}</p>
        ) : alerts.length === 0 ? (
          <div className="security-banner">
            <div>
              <h2>{t("DashboardPage.noBlockingIssues")}</h2>
              <p>
                {t(
                  "DashboardPage.backgroundOperationsStorageAndConfirmationBindingsAreHealthy",
                )}
              </p>
            </div>
          </div>
        ) : (
          <div className="alert-grid">
            {alerts.map((alert) => (
              <a
                href={`#${alert.to}`}
                key={alert.title}
                className={`dashboard-alert alert-${alert.tone}`}
              >
                <RiskBadge level={alert.tone} label={alert.title} />
                <span>{alert.detail}</span>
                <b>→</b>
              </a>
            ))}
          </div>
        )}
      </section>
      <section className="dashboard-strip">
        <div className="security-banner">
          <div className="security-icon" aria-hidden="true">
            ⌁
          </div>
          <div>
            <h2>{t("securityNotice")}</h2>
            <p>{t("securityText")}</p>
          </div>
          <RiskBadge level="safe" label={t("readOnly")} />
        </div>
        <div className="control-card">
          <div className="control-card-head">
            <h2>{t("DashboardPage.quickActions")}</h2>
            <span className="control-status">{t("ui.local")}</span>
          </div>
          <div className="control-links">
            <Link to="/workspaces">
              <span>⌕</span>
              <div>
                <b>{t("DashboardPage.scanWorkspace")}</b>
                <small>{t("DashboardPage.refreshTheProjectIndex")}</small>
              </div>
              <i>→</i>
            </Link>
            <Link to="/sync">
              <span>⇄</span>
              <div>
                <b>{t("DashboardPage.syncPreview")}</b>
                <small>{t("DashboardPage.generateAReadOnlySafetyPlan")}</small>
              </div>
              <i>→</i>
            </Link>
            <Link to="/snapshots">
              <span>◫</span>
              <div>
                <b>{t("snapshots")}</b>
                <small>{t("DashboardPage.compareAndRestore")}</small>
              </div>
              <i>→</i>
            </Link>
            <Link to="/tools">
              <span>✓</span>
              <div>
                <b>{t("ui.doctor")}</b>
                <small>{t("DashboardPage.toolAndRemoteDiagnostics")}</small>
              </div>
              <i>→</i>
            </Link>
          </div>
        </div>
      </section>
      <section>
        <div className="section-heading">
          <div>
            <h2>{t("recentTasks")}</h2>
            <small>
              {!tasks.isSuccess
                ? "—"
                : failed
                  ? t("DashboardPage.failedRetryGuidance", {
                      value1: failed,
                    })
                  : t("DashboardPage.taskStatusAndAuditRecordsAreConsistent")}
            </small>
          </div>
          <Link className="section-link" to="/tasks">
            {t("viewAll")} <span>→</span>
          </Link>
        </div>
        <DashboardSection label={t("recentTasks")} query={tasks}>
          <div className="task-grid">
            {tasks.data?.slice(0, 3).map((task) => (
              <TaskCard key={task.id} task={task} compact />
            ))}
          </div>
          {tasks.data?.length === 0 && <p>{t("empty")}</p>}
        </DashboardSection>
      </section>
    </Page>
  );
}

function DashboardSection({
  label,
  query,
  children,
}: {
  label: string;
  query: {
    isPending: boolean;
    isError: boolean;
    error: unknown;
    refetch: () => unknown;
  };
  children: React.ReactNode;
}) {
  return (
    <section aria-label={label}>
      {query.isPending ? (
        <LoadingState />
      ) : query.isError ? (
        <ErrorState error={query.error} onRetry={() => void query.refetch()} />
      ) : (
        children
      )}
    </section>
  );
}

function Health({
  label,
  value,
  total,
}: {
  label: string;
  value: number;
  total?: number;
}) {
  const { t } = useI18n();
  return (
    <article>
      <span>{label}</span>
      <b>
        {value}
        {total !== undefined && <small> / {total}</small>}
      </b>
      <RiskBadge
        level={
          total !== undefined && total > 0 && value === total
            ? "safe"
            : "attention"
        }
        label={
          (total ?? value) === 0
            ? t("ux.notConfigured")
            : total === undefined
              ? t("ux.configured")
              : value === total
                ? t("DashboardPage.healthy")
                : t("DashboardPage.attention")
        }
      />
    </article>
  );
}
function Metric({
  title,
  value,
  index,
  live,
  danger,
}: {
  title: string;
  value: string;
  index: string;
  live?: boolean;
  danger?: boolean;
}) {
  const { t } = useI18n();
  return (
    <article
      className={`metric ${danger ? "metric-failed" : live ? "metric-running" : "metric-tools"}`}
    >
      <div className="metric-head">
        <span>{title}</span>
        <span>{index}</span>
      </div>
      <strong>{value}</strong>
      <small>
        {live
          ? t("liveUpdates")
          : danger
            ? t("DashboardPage.reviewErrorCodesAndRetryGuidance")
            : t("DashboardPage.controlledToolCapabilities")}
      </small>
    </article>
  );
}

export function Page({
  title,
  intro,
  headerActions,
  tools,
  children,
  density = "comfortable",
}: {
  title: string;
  intro?: string;
  headerActions?: React.ReactNode;
  tools?: React.ReactNode;
  children: React.ReactNode;
  density?: "comfortable" | "compact";
}) {
  return (
    <div className={`page page-${density}`}>
      <header className="page-header">
        <div className="page-title">
          <h1>{title}</h1>
          {intro && <p>{intro}</p>}
          {headerActions && (
            <div className="page-header-actions">{headerActions}</div>
          )}
        </div>
        {tools && <div className="page-header-tools">{tools}</div>}
      </header>
      <div className="page-body">{children}</div>
    </div>
  );
}
