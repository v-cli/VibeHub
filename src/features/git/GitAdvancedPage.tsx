import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import type {
  CommitPlan,
  GitNetworkPreview,
  GitNetworkOperation,
} from "../../types/contracts";
import { Page } from "../../app/pages/DashboardPage";
import { SearchableSelect, StatusTag } from "../../app/components/Primitives";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { useSyncContext } from "../sync/useSyncContext";
import { GitAccountManager } from "./GitAccountManager";

export function GitAdvancedPage() {
  const { t } = useI18n();
  const [accountsOpen, setAccountsOpen] = useState(false);
  const identities = useQuery({
    queryKey: ["git-identities"],
    queryFn: async () => {
      const result = await ipc.pairs.listIdentities();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const githubAccounts = (identities.data ?? []).filter(
    (identity) => identity.provider.toLowerCase() === "github",
  );
  const [activeAccountId, setActiveAccountId] = useState(
    () => localStorage.getItem("vibegui:active-github-account") ?? "",
  );
  const activeAccount =
    githubAccounts.find((identity) => identity.id === activeAccountId) ??
    githubAccounts[0];

  useEffect(() => {
    if (!activeAccount || activeAccount.id === activeAccountId) return;
    setActiveAccountId(activeAccount.id);
    localStorage.setItem("vibegui:active-github-account", activeAccount.id);
  }, [activeAccount, activeAccountId]);

  function switchAccount(id: string) {
    setActiveAccountId(id);
    localStorage.setItem("vibegui:active-github-account", id);
  }

  return (
    <Page
      title={t("gitRemotes")}
      headerActions={
        <div className="git-header-actions">
          {activeAccount && (
            <label className="git-account-switcher">
              <span>{t("GitAdvancedPage.activeAccount")}</span>
              <select
                aria-label={t("GitAdvancedPage.quickSwitchGitHubAccount")}
                value={activeAccount.id}
                onChange={(event) => switchAccount(event.target.value)}
              >
                {githubAccounts.map((identity) => (
                  <option key={identity.id} value={identity.id}>
                    {identity.username
                      ? `@${identity.username}`
                      : identity.name}
                  </option>
                ))}
              </select>
            </label>
          )}
          <button
            className="secondary-button"
            type="button"
            onClick={() => setAccountsOpen(true)}
          >
            ◉ {t("GitAdvancedPage.authorizedAccounts")}
          </button>
        </div>
      }
    >
      <GitAccountManager
        open={accountsOpen}
        onClose={() => setAccountsOpen(false)}
      />
      <LiveGitControls />
    </Page>
  );
}

function LiveGitControls() {
  const context = useSyncContext();
  return <BoundGitControls key={context.pairId} context={context} />;
}

function BoundGitControls({
  context,
}: {
  context: ReturnType<typeof useSyncContext>;
}) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const { pairId, pairs, selectPair: setPairId } = context;
  const [copiedPairId, setCopiedPairId] = useState(false);
  const [message, setMessage] = useState("");
  const [remote, setRemote] = useState("");
  const [branch, setBranch] = useState("main");
  const [remoteRepository, setRemoteRepository] = useState("");
  const [newRemoteName, setNewRemoteName] = useState("origin");
  const [newRemoteUrl, setNewRemoteUrl] = useState("");
  const [operation, setOperation] = useState<GitNetworkOperation>("pull");
  const [commitPlan, setCommitPlan] = useState<CommitPlan | null>(null);
  const [networkPlan, setNetworkPlan] = useState<GitNetworkPreview | null>(
    null,
  );
  const projects = useQuery({
    queryKey: queryKeys.projects.list({ pairs: true }),
    queryFn: async () => {
      const pageSize = 100;
      const first = await ipc.projects.list({ page: 1, pageSize });
      if (!first.ok) throw first.error;
      const pageCount = Math.ceil(first.data.total / pageSize);
      if (pageCount <= 1) return first.data.items;
      const remaining = await Promise.all(
        Array.from({ length: pageCount - 1 }, (_, index) =>
          ipc.projects.list({ page: index + 2, pageSize }),
        ),
      );
      const items = [...first.data.items];
      for (const result of remaining) {
        if (!result.ok) throw result.error;
        items.push(...result.data.items);
      }
      return items;
    },
  });
  const projectById = useMemo(
    () =>
      new Map((projects.data ?? []).map((project) => [project.id, project])),
    [projects.data],
  );
  const pairOptions = useMemo(
    () =>
      (pairs.data ?? []).map((pair) => {
        const source = projectById.get(pair.privateProjectId);
        const target = projectById.get(pair.gitProjectId);
        const route = `${source?.name ?? pair.privateProjectId} → ${target?.name ?? pair.gitProjectId}`;
        return {
          value: pair.id,
          label: `${pair.name} · ${route} · ${pair.id}`,
          searchText: `${pair.name} ${route} ${pair.id}`,
          leadingText: pair.name,
          trailingText: route,
        };
      }),
    [pairs.data, projectById],
  );
  const selectedPair = (pairs.data ?? []).find((pair) => pair.id === pairId);
  function selectPair(nextPairId: string) {
    setPairId(nextPairId);
    setRemote("");
    setRemoteRepository("");
    setCommitPlan(null);
    setNetworkPlan(null);
  }
  async function copyPairId() {
    if (!pairId) return;
    await navigator.clipboard?.writeText(pairId);
    setCopiedPairId(true);
    window.setTimeout(() => setCopiedPairId(false), 1200);
  }
  const status = useQuery({
    queryKey: ["git-live-status", pairId, remote],
    enabled: Boolean(pairId && remote),
    queryFn: async () =>
      unwrapResult(await ipc.gitAdvanced.status(pairId, remote)),
  });
  const repositories = useQuery({
    queryKey: ["git-live-repositories", pairId],
    enabled: Boolean(pairId),
    queryFn: async () =>
      unwrapResult(await ipc.gitAdvanced.listRepositories(pairId)),
  });
  const remotes = useQuery({
    queryKey: ["git-live-remotes", pairId],
    enabled: Boolean(pairId),
    queryFn: async () =>
      unwrapResult(await ipc.gitAdvanced.listRemotes(pairId)),
  });
  const repositoriesWithoutRemotes = useMemo(
    () =>
      (repositories.data ?? []).filter(
        (name) =>
          !remotes.data?.some(
            (remoteItem) => remoteItem.repositoryName === name,
          ),
      ),
    [remotes.data, repositories.data],
  );
  useEffect(() => {
    const names = repositories.data ?? [];
    if (!names.length) return;
    if (!names.includes(remoteRepository)) {
      setRemoteRepository(repositoriesWithoutRemotes[0] ?? names[0]);
    }
  }, [remoteRepository, repositories.data, repositoriesWithoutRemotes]);
  useEffect(() => {
    if (!remotes.data?.length) return;
    if (!remotes.data.some((item) => item.name === remote)) {
      const preferred =
        remotes.data.find((item) => item.isDefault) ?? remotes.data[0];
      setRemote(preferred.name);
      setBranch(preferred.defaultBranch ?? status.data?.currentBranch ?? "");
      setNetworkPlan(null);
    }
  }, [remote, remotes.data, status.data?.currentBranch]);
  const addRemote = useMutation({
    mutationFn: async () =>
      unwrapResult(
        await ipc.gitAdvanced.addRemote(
          pairId,
          remoteRepository,
          newRemoteName.trim(),
          newRemoteUrl.trim(),
        ),
      ),
    onSuccess: async (created) => {
      setRemote(created.name);
      setBranch(created.defaultBranch ?? "main");
      setNewRemoteUrl("");
      setNetworkPlan(null);
      await queryClient.invalidateQueries({
        queryKey: ["git-live-remotes", pairId],
      });
    },
  });
  const commit = useMutation({
    mutationFn: async () => {
      if (!commitPlan) {
        const preview = await ipc.gitAdvanced.previewCommit(
          pairId,
          remote,
          status.data?.unstagedPaths ?? [],
          [],
          message,
        );
        if (!preview.ok) throw preview.error;
        setCommitPlan(preview.data);
        return null;
      }
      const challenge = await ipc.gitAdvanced.issueCommitConfirmation(
        pairId,
        commitPlan.planHash,
      );
      if (!challenge.ok) throw challenge.error;
      const result = await ipc.gitAdvanced.applyCommit(
        pairId,
        commitPlan,
        challenge.data.token,
      );
      if (!result.ok) throw result.error;
      setCommitPlan(null);
      return result.data;
    },
  });
  const network = useMutation({
    mutationFn: async () => {
      if (!networkPlan) {
        const preview = await ipc.gitAdvanced.previewNetwork(
          pairId,
          remote,
          operation,
          branch || undefined,
        );
        setNetworkPlan(unwrapResult(preview));
        return null;
      }
      let token: string | undefined;
      if (networkPlan.requiresConfirmation) {
        const challenge = await ipc.gitAdvanced.issueNetworkConfirmation(
          pairId,
          networkPlan,
        );
        if (!challenge.ok) throw challenge.error;
        token = challenge.data.token;
      }
      const result = await ipc.gitAdvanced.applyNetwork(
        pairId,
        networkPlan,
        token,
      );
      if (!result.ok) throw result.error;
      setNetworkPlan(null);
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: ["git-live-status", pairId, remote],
        }),
        queryClient.invalidateQueries({
          queryKey: ["git-live-remotes", pairId],
        }),
      ]);
      return result.data;
    },
  });
  const selectedRemote = remotes.data?.find((item) => item.name === remote);
  const operationLabel =
    operation === "pull"
      ? t("GitAdvancedPage.pull")
      : operation === "fetch"
        ? "Fetch"
        : "Push";
  return (
    <section className="git-live-controls">
      <div className="git-live-heading">
        <div>
          <h2>{t("GitAdvancedPage.gitopsConsole")}</h2>
          <p>
            {t("GitAdvancedPage.choosePreviewAndConfirmSyncCommitPullAndPush")}
          </p>
        </div>
        {status.data && (
          <StatusTag
            tone={status.data.conflictPaths.length ? "danger" : "safe"}
          >
            {status.data.currentBranch ?? "detached"} ·{" "}
            {status.data.stagedPaths.length} {t("ui.staged")}{" "}
            {status.data.unstagedPaths.length} {t("ui.unstaged")}{" "}
          </StatusTag>
        )}
      </div>
      <div className="git-pair-picker">
        <label>
          {t("pair")}
          <SearchableSelect
            label={t("pair")}
            value={pairId}
            options={pairOptions}
            searchPlaceholder={t(
              "GitAdvancedPage.searchByPairRepositoryOrPairID",
            )}
            emptyText={t(
              "GitAdvancedPage.noPairsAvailableCreateOneInPairsSyncFirst",
            )}
            onChange={selectPair}
          />
        </label>
        <div className="git-selected-pair-id">
          <span>{t("ui.pairID")}</span>
          <code>{pairId || "—"}</code>
          <button
            className="secondary-button"
            type="button"
            disabled={!pairId}
            onClick={() => void copyPairId()}
          >
            {copiedPairId ? "✓" : "⧉"} {t("GitAdvancedPage.copy")}
          </button>
        </div>
        {selectedPair && (
          <small className="git-selected-pair-route">
            {projectById.get(selectedPair.privateProjectId)?.name ??
              selectedPair.privateProjectId}{" "}
            →{" "}
            {projectById.get(selectedPair.gitProjectId)?.name ??
              selectedPair.gitProjectId}
          </small>
        )}
      </div>
      {status.error && (
        <StatusTag tone="danger">{apiErrorLabel(status.error)}</StatusTag>
      )}
      {repositories.error && (
        <StatusTag tone="danger">{apiErrorLabel(repositories.error)}</StatusTag>
      )}
      {remotes.error && (
        <StatusTag tone="danger">{apiErrorLabel(remotes.error)}</StatusTag>
      )}
      {pairId && repositories.data?.length && (
        <div className="git-remote-setup">
          <div className="git-remote-setup-heading">
            <div>
              <h3>{t("GitAdvancedPage.configureRemoteRepositoryURL")}</h3>
              <p>
                {repositoriesWithoutRemotes.length
                  ? t("GitAdvancedPage.repositoriesHaveNoRemoteAddOneHere", {
                      value1: repositoriesWithoutRemotes.length,
                    })
                  : t(
                      "GitAdvancedPage.allRepositoriesHaveARemoteYouCanAddAnother",
                    )}
              </p>
            </div>
            {repositoriesWithoutRemotes.length > 0 && (
              <StatusTag tone="danger">
                {repositoriesWithoutRemotes.length} {t("ui.noRemote")}{" "}
              </StatusTag>
            )}
          </div>
          <div className="git-remote-setup-grid">
            <label>
              {t("GitAdvancedPage.repository")}
              <select
                value={remoteRepository}
                onChange={(event) => {
                  setRemoteRepository(event.target.value);
                  addRemote.reset();
                }}
              >
                {(repositories.data ?? []).map((name) => (
                  <option key={name} value={name}>
                    {name}
                    {repositoriesWithoutRemotes.includes(name)
                      ? t("GitAdvancedPage.notConfigured")
                      : t("GitAdvancedPage.configured")}
                  </option>
                ))}
              </select>
            </label>
            <label>
              {t("GitAdvancedPage.remoteName")}
              <input
                value={newRemoteName}
                onChange={(event) => setNewRemoteName(event.target.value)}
                placeholder="origin"
              />
            </label>
            <label>
              {t("GitAdvancedPage.remoteRepositoryURL")}
              <input
                value={newRemoteUrl}
                onChange={(event) => setNewRemoteUrl(event.target.value)}
                placeholder="https://github.com/owner/repository.git"
                spellCheck={false}
              />
            </label>
            <button
              type="button"
              className="primary-button"
              disabled={
                !remoteRepository ||
                !newRemoteName.trim() ||
                !newRemoteUrl.trim() ||
                addRemote.isPending
              }
              onClick={() => addRemote.mutate()}
            >
              {addRemote.isPending
                ? t("GitAdvancedPage.adding")
                : t("GitAdvancedPage.addRemote")}
            </button>
          </div>
          <small>
            {t("GitAdvancedPage.theURLIsWrittenToTheSelectedRepositoryS")}
          </small>
          {addRemote.error && (
            <StatusTag tone="danger">
              {apiErrorLabel(addRemote.error)}
            </StatusTag>
          )}
          {addRemote.data && (
            <StatusTag tone="safe">
              {t("GitAdvancedPage.remoteAdded")}
              {addRemote.data.repositoryName} · {addRemote.data.remoteName}
            </StatusTag>
          )}
        </div>
      )}
      {selectedRemote && !selectedRemote.identity && (
        <StatusTag tone="danger">
          {t("GitAdvancedPage.thisRemoteHasNoGitIdentitySetThePair")}
        </StatusTag>
      )}
      <div className="git-live-grid git-operation-grid">
        <label>
          {t("GitAdvancedPage.operation")}
          <select
            value={operation}
            onChange={(event) => {
              setOperation(event.target.value as GitNetworkOperation);
              setNetworkPlan(null);
            }}
          >
            <option value="fetch">Fetch</option>
            <option value="pull">Pull --ff-only</option>
            <option value="push">Push</option>
          </select>
        </label>
        <label>
          {t("remote")}{" "}
          <select
            value={remote}
            disabled={!remotes.data?.length}
            onChange={(event) => {
              const next = remotes.data?.find(
                (item) => item.name === event.target.value,
              );
              setRemote(event.target.value);
              setBranch(
                next?.defaultBranch ?? status.data?.currentBranch ?? "",
              );
              setNetworkPlan(null);
            }}
          >
            {!remotes.data?.length && (
              <option value="">{t("ui.noGitRemotes")}</option>
            )}
            {remotes.data?.map((item) => (
              <option key={item.name} value={item.name}>
                {item.repositoryName} · {item.remoteName} · {item.url}
              </option>
            ))}
          </select>
        </label>
        <label>
          {t("branch")}{" "}
          <input
            value={branch}
            onChange={(event) => {
              setBranch(event.target.value);
              setNetworkPlan(null);
            }}
          />
        </label>
      </div>
      <div className="git-live-actions">
        <button
          type="button"
          className={operation === "push" ? "danger-button" : "primary-button"}
          disabled={
            !pairId ||
            !remote.trim() ||
            !remotes.data?.length ||
            !selectedRemote?.identity ||
            network.isPending ||
            status.isError
          }
          onClick={() => network.mutate()}
        >
          {networkPlan
            ? t("GitAdvancedPage.confirm", { value1: operationLabel })
            : t("GitAdvancedPage.preview", { value1: operationLabel })}
        </button>
        {networkPlan && <code>{networkPlan.commandPreview}</code>}
        {network.data && (
          <div className="git-network-result">
            <StatusTag tone="safe">
              {network.data.operation} {network.data.remote}/
              {network.data.branch}
            </StatusTag>
            <p>{network.data.output}</p>
            {network.data.operation === "fetch" &&
              !network.data.workingTreeUpdated && (
                <p>
                  {t(
                    "GitAdvancedPage.fetchStoredTheRemoteCommitsAndFileObjectsIn",
                  )}
                </p>
              )}
            {(network.data.remoteHead || network.data.localHead) && (
              <code>
                {t("ui.remote")} {network.data.remoteHead?.slice(0, 12) ?? "—"}{" "}
                {t("ui.local")}{" "}
                {network.data.localHead?.slice(0, 12) ?? "unborn"}
              </code>
            )}
          </div>
        )}
        {network.error && (
          <StatusTag tone="danger">{apiErrorLabel(network.error)}</StatusTag>
        )}
      </div>
      <div className="git-live-commit">
        <label>
          {t("ui.commitMessage")}{" "}
          <input
            value={message}
            onChange={(event) => {
              setMessage(event.target.value);
              setCommitPlan(null);
            }}
            placeholder={t("GitAdvancedPage.forExampleFeatSyncAIMindWeb")}
          />
        </label>
        <button
          type="button"
          className="primary-button"
          disabled={
            !pairId ||
            !remote ||
            !message.trim() ||
            commit.isPending ||
            Boolean(status.data?.conflictPaths.length)
          }
          onClick={() => commit.mutate()}
        >
          {commitPlan
            ? t("GitAdvancedPage.confirmCommit")
            : t("GitAdvancedPage.previewCommit")}
        </button>
        {commitPlan && <code>{commitPlan.commandPreview}</code>}
        {commit.data && (
          <StatusTag tone="safe">commit {commit.data.shortOid}</StatusTag>
        )}
        {commit.error && (
          <StatusTag tone="danger">{apiErrorLabel(commit.error)}</StatusTag>
        )}
      </div>
    </section>
  );
}
