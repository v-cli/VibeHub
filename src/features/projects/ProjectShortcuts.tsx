import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ErrorState, LoadingState } from "../../app/components/AsyncStates";
import { PathDisplay } from "../../app/components/Primitives";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { clearRecentProjects, readRecentProjects } from "./recentProjects";

function RecentProject({ id, latest }: { id: string; latest: boolean }) {
  const { t } = useI18n();
  const query = useQuery({
    queryKey: queryKeys.projects.detail(id),
    queryFn: () => ipc.projects.get(id).then(unwrapResult),
    retry: false,
  });
  return (
    <article className="profile-section">
      {query.isPending && <LoadingState />}
      {query.isError && (
        <>
          <p>{t("efficiency.lookupFailed")}</p>
          <ErrorState
            error={query.error}
            onRetry={() => void query.refetch()}
          />
          <Link to="/projects">{t("projects")}</Link>
        </>
      )}
      {query.isSuccess &&
        (query.data.hidden ? (
          <p>{t("center.unavailable")}</p>
        ) : (
          <>
            <h3>{query.data.name}</h3>
            <PathDisplay path={query.data.path} />
            {query.data.status !== "ready" && (
              <p>{t("efficiency.unavailable")}</p>
            )}
            <Link to="/project-center" search={{ projectId: id }}>
              {t(latest ? "efficiency.continue" : "center.open")}
            </Link>
          </>
        ))}
    </article>
  );
}

export function ProjectShortcuts() {
  const { t } = useI18n();
  const [recent, setRecent] = useState(readRecentProjects);
  const [clearFailed, setClearFailed] = useState(false);
  const favorites = useQuery({
    queryKey: queryKeys.projects.list({ favorite: true, page: 1, pageSize: 6 }),
    queryFn: () =>
      ipc.projects
        .list({ favorite: true, page: 1, pageSize: 6 })
        .then(unwrapResult),
  });
  const visibleFavorites =
    favorites.data?.items.filter((project) => !project.hidden) ?? [];
  return (
    <section aria-label={t("efficiency.title")}>
      <h2>{t("efficiency.title")}</h2>
      <p>{t("efficiency.boundary")}</p>
      <div className="section-heading">
        <h3>{t("efficiency.recent")}</h3>
        <button
          type="button"
          disabled={!recent.length}
          onClick={() => {
            const cleared = clearRecentProjects();
            setClearFailed(!cleared);
            if (cleared) setRecent([]);
          }}
        >
          {t("efficiency.clear")}
        </button>
      </div>
      {clearFailed && <p role="alert">{t("efficiency.clearFailed")}</p>}
      {!recent.length && <p>{t("efficiency.empty")}</p>}
      <div className="task-grid">
        {recent.map((id, index) => (
          <RecentProject key={id} id={id} latest={index === 0} />
        ))}
      </div>
      <h3>{t("efficiency.favorites")}</h3>
      {favorites.isPending && <LoadingState />}
      {favorites.isError && (
        <ErrorState
          error={favorites.error}
          onRetry={() => void favorites.refetch()}
        />
      )}
      {favorites.isSuccess && !visibleFavorites.length && (
        <p>{t("efficiency.noFavorites")}</p>
      )}
      <div className="task-grid">
        {visibleFavorites.map((project) => (
          <article className="profile-section" key={project.id}>
            <h3>{project.name}</h3>
            <PathDisplay path={project.path} />
            <Link to="/project-center" search={{ projectId: project.id }}>
              {t("center.open")}
            </Link>
          </article>
        ))}
      </div>
      <Link to="/projects">{t("efficiency.manage")}</Link>
    </section>
  );
}
