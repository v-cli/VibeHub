import { useQuery } from "@tanstack/react-query";
import { useLocation } from "@tanstack/react-router";
import { useEffect } from "react";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import type { ApiError } from "../../types/contracts";
import { queryKeys } from "../../lib/query/keys";
import { rememberProject } from "./recentProjects";

const storageKey = "vibegui:selected-project";

export function resolveProjectId(search: string) {
  return (
    new URLSearchParams(search).get("projectId") ??
    sessionStorage.getItem(storageKey) ??
    localStorage.getItem(storageKey) ??
    ""
  );
}

/** Persist only validated IDs; a failed lookup must never select another project. */
export function useProjectContext({ routeOnly = false } = {}) {
  const location = useLocation();
  const requestedId = routeOnly
    ? (new URLSearchParams(location.searchStr).get("projectId") ?? "")
    : resolveProjectId(location.searchStr);
  const query = useQuery({
    queryKey: queryKeys.projects.detail(requestedId),
    enabled: Boolean(requestedId),
    queryFn: () => ipc.projects.get(requestedId).then(unwrapResult),
    retry: false,
  });
  const project =
    query.isSuccess && !query.data.hidden ? query.data : undefined;
  const invalid =
    (query.isSuccess && query.data.hidden) ||
    (query.isError &&
      (query.error as unknown as ApiError).code === "NOT_FOUND");
  useEffect(() => {
    if (routeOnly) return;
    if (invalid) {
      for (const storage of [sessionStorage, localStorage]) {
        if (storage.getItem(storageKey) === requestedId)
          storage.removeItem(storageKey);
      }
    }
    if (!project) return;
    rememberProject(project.id);
    sessionStorage.setItem(storageKey, project.id);
    localStorage.setItem(storageKey, project.id);
  }, [project, invalid, requestedId, routeOnly]);
  return { requestedId, project, query };
}
