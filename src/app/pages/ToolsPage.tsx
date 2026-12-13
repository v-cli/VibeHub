import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import {
  EmptyState,
  ErrorState,
  LoadingState,
} from "../components/AsyncStates";
import { useState } from "react";
import type { ToolInfo } from "../../lib/ipc/types";
import { LocalToolsPanel } from "../../features/tools/LocalToolsPanel";
import { CommandConsole } from "../../features/tools/CommandConsole";
import { ToolCard } from "../components/ToolCard";
import { Page } from "./DashboardPage";

export function ToolsPage() {
  const { t } = useI18n();
  const [selectedId, setSelectedId] = useState<ToolInfo["id"] | null>(null);
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: queryKeys.tools.list(),
    queryFn: () => ipc.tools.list().then(unwrapResult),
  });
  const detectGh = useMutation({
    mutationFn: () => ipc.tools.refresh("gh").then(unwrapResult),
    onSuccess: (updated) =>
      queryClient.setQueryData<ToolInfo[]>(queryKeys.tools.list(), (current) =>
        current?.map((tool) => (tool.id === "gh" ? updated : tool)),
      ),
  });
  return (
    <Page
      density="compact"
      title={t("tools")}
      intro={t("toolsIntro")}
      headerActions={
        <button
          className="secondary-button"
          type="button"
          onClick={() => detectGh.mutate()}
          disabled={detectGh.isPending || query.isPending}
        >
          {detectGh.isPending
            ? t("ToolsPage.detecting")
            : t("ToolsPage.refreshDetection")}
        </button>
      }
    >
      {detectGh.isError && <ErrorState error={detectGh.error} />}
      {detectGh.isPending && <p role="status">{t("ToolsPage.detecting")}</p>}
      {detectGh.isSuccess && <p role="status">{t("ux.detectionComplete")}</p>}
      {query.isPending ? (
        <LoadingState />
      ) : query.isError ? (
        <ErrorState error={query.error} onRetry={() => void query.refetch()} />
      ) : query.data.length === 0 ? (
        <EmptyState />
      ) : (
        <div className="tool-grid">
          {query.data.map((tool) => (
            <ToolCard
              key={tool.id}
              tool={tool}
              selected={tool.id === selectedId}
              onSelect={() => setSelectedId(tool.id)}
            />
          ))}
        </div>
      )}
      {query.data &&
        selectedId &&
        (() => {
          const selected = query.data.find((tool) => tool.id === selectedId);
          if (selected?.id === "acf") {
            return (
              <p>
                ACF project access and source selection are read-only in Hub.{" "}
                <Link to="/project-center" search={{}}>
                  Open Project Center
                </Link>
              </p>
            );
          }
          return selected ? <CommandConsole tool={selected} /> : null;
        })()}
      <LocalToolsPanel />
    </Page>
  );
}
