import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { Page } from "../../app/pages/DashboardPage";
import {
  EmptyState,
  ErrorState,
  LoadingState,
} from "../../app/components/AsyncStates";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import type { SearchSourceType } from "./types";

const sourceTypes: SearchSourceType[] = [
  "private",
  "git",
  "snapshot",
  "remote",
];

export function ExtensionsPage() {
  const { t } = useI18n();
  const plugins = useQuery({
    queryKey: queryKeys.extensions.plugins(),
    queryFn: () => ipc.extensions.listPlugins().then(unwrapResult),
  });
  const [command, setCommand] = useState("git reset --hard HEAD~1");
  const [keyReference, setKeyReference] = useState(
    "keyring://providers/vc/default",
  );
  const explain = useMutation({
    mutationFn: () =>
      ipc.extensions
        .explainCommand({
          command,
          providerKeyReference: keyReference || undefined,
        })
        .then(unwrapResult),
  });
  const [query, setQuery] = useState("VibeHub");
  const [sources, setSources] = useState<SearchSourceType[]>(sourceTypes);
  const [page, setPage] = useState(1);
  const search = useMutation({
    mutationFn: (targetPage: number) =>
      ipc.extensions
        .search({
          query,
          sources,
          page: targetPage,
          pageSize: 3,
          includeRemote: sources.includes("remote"),
        })
        .then(unwrapResult),
  });
  function runSearch(targetPage: number) {
    setPage(targetPage);
    search.mutate(targetPage);
  }

  return (
    <Page
      title={t("extensions")}
      intro={t(
        "ExtensionsPage.inspectToolPluginTrustBoundariesExplainCommandRisksAnd",
      )}
    >
      <section className="extension-section">
        <header>
          <div>
            <span className="tool-command">{t("ui.pluginManifest")}</span>
            <h2>{t("ExtensionsPage.extensionRegistry")}</h2>
          </div>
          <p>
            {t("ExtensionsPage.thirdPartyPluginsAreUntrustedByDefaultAndMay")}
          </p>
        </header>
        {plugins.isPending ? (
          <LoadingState />
        ) : plugins.isError ? (
          <ErrorState
            error={plugins.error}
            onRetry={() => void plugins.refetch()}
          />
        ) : plugins.data.length === 0 ? (
          <EmptyState />
        ) : (
          <div className="plugin-grid">
            {plugins.data.map((plugin) => (
              <article
                className="plugin-card"
                key={plugin.id}
                data-trust={plugin.trust}
              >
                <header>
                  <div>
                    <b>{plugin.displayName}</b>
                    <code>
                      {plugin.name}@{plugin.version}
                    </code>
                  </div>
                  <span>{plugin.trust}</span>
                </header>
                <dl>
                  <div>
                    <dt>{t("protocol")}</dt>
                    <dd>{plugin.protocolVersion}</dd>
                  </div>
                  <div>
                    <dt>{t("ui.compatibility")}</dt>
                    <dd>{plugin.compatibility}</dd>
                  </div>
                  <div>
                    <dt>{t("source")}</dt>
                    <dd>{plugin.source}</dd>
                  </div>
                </dl>
                <p>
                  {plugin.capabilities.join(" · ") || t("ui.noCapabilities")}
                </p>
                <small>
                  {t("ExtensionsPage.executable")}
                  {plugin.executableCommands.join(", ") || "none"}
                </small>
                {plugin.upgradeAdvice && (
                  <p className="inline-error">
                    <code>PROTOCOL_MISMATCH</code> {plugin.upgradeAdvice}
                  </p>
                )}
              </article>
            ))}
          </div>
        )}
      </section>

      <section className="extension-section vc-panel">
        <header>
          <div>
            <span className="tool-command">vc explain</span>
            <h2>{t("ExtensionsPage.commandExplanationAndRiskAnalysis")}</h2>
          </div>
          <p>
            {t(
              "ExtensionsPage.analysisOnlyNothingIsExecutedGeneratedCommandsMustEnter",
            )}
          </p>
        </header>
        <label>
          {t("ExtensionsPage.commandToExplain")}
          <input
            aria-label={t("ExtensionsPage.commandToExplain")}
            value={command}
            onChange={(event) => setCommand(event.target.value)}
          />
        </label>
        <label>
          {t("ui.providerKeyringReference")}{" "}
          <input
            aria-label={t("ui.providerKeyringReference")}
            value={keyReference}
            onChange={(event) => setKeyReference(event.target.value)}
          />
        </label>
        <button
          className="primary-button"
          type="button"
          onClick={() => explain.mutate()}
          disabled={explain.isPending}
        >
          {t("ExtensionsPage.analyzeRisk")}
        </button>
        {explain.isError && (
          <p className="inline-error">
            <code>
              {(explain.error as { code?: string }).code ?? "SECURITY_BLOCKED"}
            </code>
          </p>
        )}
        {explain.data && (
          <article className="vc-result" data-risk={explain.data.risk}>
            <header>
              <b>{explain.data.summary}</b>
              <span>{explain.data.risk}</span>
            </header>
            <ul>
              {explain.data.impact.map((impact) => (
                <li key={impact}>{impact}</li>
              ))}
            </ul>
            {explain.data.generatedCommand && (
              <div className="command-preview">
                <b>{t("ExtensionsPage.unifiedCommandPreviewNotExecuted")}</b>
                <code>{explain.data.generatedCommand}</code>
                <small>
                  requiresPreview: true ·{" "}
                  {t("ExtensionsPage.automaticExecutionIsBlockedByPolicy")}
                </small>
              </div>
            )}
            {explain.data.alternatives.map((alternative) => (
              <p key={alternative.command}>
                <code>{alternative.command}</code> — {alternative.reason}
              </p>
            ))}
          </article>
        )}
      </section>

      <section className="extension-section vs-panel">
        <header>
          <div>
            <span className="tool-command">vs search</span>
            <h2>{t("ExtensionsPage.unifiedSearch")}</h2>
          </div>
          <p>
            {t(
              "ExtensionsPage.resultsAlwaysIdentifyTheirPrivateGitSnapshotOrRemote",
            )}
          </p>
        </header>
        <label>
          {t("ExtensionsPage.query")}
          <input
            aria-label={t("ExtensionsPage.unifiedSearchQuery")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </label>
        <div className="source-toggles">
          {sourceTypes.map((source) => (
            <label key={source}>
              <input
                type="checkbox"
                checked={sources.includes(source)}
                onChange={(event) =>
                  setSources((current) =>
                    event.target.checked
                      ? [...current, source]
                      : current.filter((item) => item !== source),
                  )
                }
              />
              {source}
            </label>
          ))}
        </div>
        <button
          className="primary-button"
          type="button"
          onClick={() => runSearch(1)}
          disabled={search.isPending}
        >
          {t("ExtensionsPage.search")}
        </button>
        {search.data && (
          <>
            <p className="privacy-boundary">{search.data.privacyBoundary}</p>
            <div className="search-results">
              {search.data.items.map((item) => (
                <article key={item.id} data-source={item.sourceType}>
                  <header>
                    <span>{item.sourceType}</span>
                    <b>{item.title}</b>
                  </header>
                  <small>{item.sourceLabel}</small>
                  <code>{item.location}</code>
                  {item.permission === "denied" ? (
                    <p className="inline-error">
                      <code>AUTH_REQUIRED</code>{" "}
                      {t("ExtensionsPage.thisSourceCannotBeRead")}
                    </p>
                  ) : (
                    <p>{item.excerpt}</p>
                  )}
                  {item.privateContentRedacted && (
                    <small>
                      {t("ui.privateContentRedactedFromRemoteProvider")}
                    </small>
                  )}
                </article>
              ))}
            </div>
            <footer className="search-pagination">
              <button
                type="button"
                disabled={page <= 1 || search.isPending}
                onClick={() => runSearch(page - 1)}
              >
                {t("previous")}
              </button>
              <span>
                {page} /{" "}
                {Math.max(
                  1,
                  Math.ceil(search.data.total / search.data.pageSize),
                )}
              </span>
              <button
                type="button"
                disabled={
                  page * search.data.pageSize >= search.data.total ||
                  search.isPending
                }
                onClick={() => runSearch(page + 1)}
              >
                {t("next")}
              </button>
            </footer>
          </>
        )}
      </section>
    </Page>
  );
}
