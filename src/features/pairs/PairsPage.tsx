import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useMemo, useState } from "react";
import {
  Dialog,
  PathDisplay,
  SearchableSelect,
  StatusTag,
} from "../../app/components/Primitives";
import { Page } from "../../app/pages/DashboardPage";
import { useI18n } from "../../lib/i18n/I18nProvider";
import {
  ipc,
  type ProjectPairInput,
  type SyncProfileInput,
} from "../../lib/ipc";
import { queryKeys } from "../../lib/query/keys";
import { AdvancedSyncAuthorization } from "./AdvancedSyncAuthorization";
import type { ApiError, ProjectPair, SyncProfile } from "../../types/contracts";

const defaultProfile: SyncProfileInput = {
  name: "Safe default",
  includeRules: [],
  excludeRules: ["node_modules/**", "dist/**", "build/**", "target/**"],
  sensitiveRules: [".env", ".env.*", "*.pem", "*.key", "id_rsa", "id_ed25519"],
  requiredRules: [],
  preservedRules: [],
  forbiddenRules: [],
  deletePolicy: "never",
  symlinkPolicy: "skip",
  lineEndingPolicy: "preserve",
  permissionPolicy: "preserve",
  preHooks: [],
  postHooks: [],
  version: 1,
};

const emptyPair: ProjectPairInput = {
  name: "",
  privateProjectId: "",
  sourceSubpath: null,
  gitProjectId: "",
  syncDirection: "private_to_git",
  syncProfileId: "",
  defaultGitIdentityId: null,
  autoSnapshotBeforeSync: true,
};

const lines = (value: string) =>
  value
    .split("\n")
    .map((item) => item.trim())
    .filter(Boolean);

export function PairsPage() {
  const { t } = useI18n();
  const client = useQueryClient();
  const [pairEditor, setPairEditor] = useState<ProjectPair | "new" | null>(
    null,
  );
  const [pairForm, setPairForm] = useState<ProjectPairInput>(emptyPair);
  const [profileEditor, setProfileEditor] = useState<
    SyncProfile | "new" | null
  >(null);
  const [profileForm, setProfileForm] =
    useState<SyncProfileInput>(defaultProfile);
  const [error, setError] = useState<ApiError | null>(null);
  const [scanMessage, setScanMessage] = useState<string | null>(null);
  const [advancedAuthorized, setAdvancedAuthorized] = useState(true);
  const [expandedPairIds, setExpandedPairIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [copiedPairId, setCopiedPairId] = useState<string | null>(null);

  const roots = useQuery({
    queryKey: queryKeys.workspaces.list(),
    queryFn: async () => {
      const result = await ipc.workspaces.list();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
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
  const identities = useQuery({
    queryKey: [...queryKeys.pairs.all, "identities"],
    queryFn: async () => {
      const result = await ipc.pairs.listIdentities();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const pairs = useQuery({
    queryKey: queryKeys.pairs.list(),
    queryFn: async () => {
      const result = await ipc.pairs.list();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const workflowCommands = useQuery({
    queryKey: [...queryKeys.syncProfiles.all, "workflow-commands"],
    queryFn: async () => {
      const result = await ipc.pairs.listWorkflowCommands();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });
  const profiles = useQuery({
    queryKey: queryKeys.syncProfiles.list(),
    queryFn: async () => {
      const result = await ipc.syncProfiles.list();
      if (!result.ok) throw result.error;
      return result.data;
    },
  });

  const rootTypes = useMemo(
    () => new Map((roots.data ?? []).map((root) => [root.id, root.type])),
    [roots.data],
  );
  const privateProjects = (projects.data ?? []).filter(
    (project) => rootTypes.get(project.workspaceRootId) === "private",
  );
  const gitProjects = (projects.data ?? []).filter((project) => {
    const rootType = rootTypes.get(project.workspaceRootId);
    return (
      rootType === "git" &&
      (project.kind === "git" || project.kind === "git_and_vv")
    );
  });
  const misclassifiedGitRoots = (roots.data ?? []).filter(
    (root) =>
      root.type !== "git" &&
      (projects.data ?? []).some(
        (project) =>
          project.workspaceRootId === root.id &&
          (project.kind === "git" || project.kind === "git_and_vv"),
      ),
  );
  const projectById = new Map(
    (projects.data ?? []).map((project) => [project.id, project]),
  );
  const profileById = new Map(
    (profiles.data ?? []).map((profile) => [profile.id, profile]),
  );

  const savePair = useMutation({
    mutationFn: async () => {
      const result =
        pairEditor === "new"
          ? await ipc.pairs.create(pairForm)
          : await ipc.pairs.update(pairEditor!.id, pairForm);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: async () => {
      setPairEditor(null);
      setError(null);
      await client.invalidateQueries({ queryKey: queryKeys.pairs.all });
    },
    onError: (value) => setError(value as unknown as ApiError),
  });
  const removePair = useMutation({
    mutationFn: async (pair: ProjectPair) => {
      const preview = await ipc.pairs.previewRemove(pair.id);
      if (!preview.ok) throw preview.error;
      if (
        !window.confirm(
          t("PairsPage.removePairProjectFilesWillNotBeDeleted", {
            value1: preview.data.pairName,
          }),
        )
      )
        return false;
      const result = await ipc.pairs.remove(pair.id);
      if (!result.ok) throw result.error;
      return true;
    },
    onSuccess: async () =>
      client.invalidateQueries({ queryKey: queryKeys.pairs.all }),
    onError: (value) => setError(value as unknown as ApiError),
  });
  const saveProfile = useMutation({
    mutationFn: async () => {
      const result =
        profileEditor === "new"
          ? await ipc.syncProfiles.create(profileForm)
          : await ipc.syncProfiles.update(profileEditor!.id, profileForm);
      if (!result.ok) throw result.error;
      return result.data;
    },
    onSuccess: async () => {
      setProfileEditor(null);
      setError(null);
      await client.invalidateQueries({ queryKey: queryKeys.syncProfiles.all });
    },
    onError: (value) => setError(value as unknown as ApiError),
  });
  const fixGitWorkspaceType = useMutation({
    mutationFn: async (root: (typeof misclassifiedGitRoots)[number]) => {
      const result = await ipc.workspaces.update(root.id, {
        name: root.name,
        type: "git",
        path: root.path,
        platform: root.platform,
        scanDepth: root.scanDepth,
        followSymlinks: root.followSymlinks,
        excludePatterns: root.excludePatterns,
        enabled: root.enabled,
      });
      if (!result.ok) throw result.error;
      return result.data;
    },
    onMutate: (root) => {
      setError(null);
      setScanMessage(
        t("PairsPage.changingToAGitWorkspace", { value1: root.name }),
      );
    },
    onSuccess: async (root) => {
      await Promise.all([roots.refetch(), projects.refetch()]);
      setScanMessage(
        t("PairsPage.isNowAGitWorkspaceYouCanCreateA", { value1: root.name }),
      );
    },
    onError: (value) => {
      setError(value as unknown as ApiError);
      setScanMessage(null);
    },
  });
  const scanPairWorkspaces = useMutation({
    mutationFn: async () => {
      // Read roots directly so a workspace saved in another page cannot be
      // missed because this page still has an older React Query snapshot.
      const rootResult = await ipc.workspaces.list();
      if (!rootResult.ok) throw rootResult.error;
      const candidates = rootResult.data.filter(
        (root) =>
          root.enabled &&
          (root.type === "private" || root.type === "git") &&
          ((root.type === "private" && !privateProjects.length) ||
            (root.type === "git" && !gitProjects.length)),
      );
      if (!candidates.length) {
        throw {
          code: "NOT_FOUND",
          message: t(
            "PairsPage.noEnabledPrivateGitWorkspaceIsAvailableCheckIts",
          ),
          retryable: false,
        } satisfies ApiError;
      }
      const scans = [];
      for (const root of candidates) {
        setScanMessage(t("PairsPage.scanning", { value1: root.name }));
        const result = await ipc.workspaces.scan(root.id);
        if (!result.ok) throw result.error;
        scans.push({ root, scan: result.data });
      }
      return scans;
    },
    onMutate: () => {
      setError(null);
      setScanMessage(t("PairsPage.preparingScan"));
    },
    onSuccess: async (scans) => {
      // Explicitly refetch instead of only marking queries stale. This makes
      // the newly committed project index visible before reporting success.
      await Promise.all([roots.refetch(), projects.refetch()]);
      const discovered = scans.reduce(
        (total, item) => total + item.scan.discovered,
        0,
      );
      const indexed = scans.reduce(
        (total, item) => total + item.scan.indexed,
        0,
      );
      setScanMessage(
        discovered > 0
          ? t("PairsPage.scanCompletedDiscoveredIndexed", {
              value1: discovered,
              value2: indexed,
            })
          : t("PairsPage.scanCompletedButFoundNoProjectsCheckTheWorkspace"),
      );
    },
    onError: (value) => {
      const fallback: ApiError = {
        code: "INTERNAL_ERROR",
        message: t("PairsPage.workspaceScanFailed"),
        retryable: true,
      };
      const next =
        value && typeof value === "object" && "code" in value
          ? (value as unknown as ApiError)
          : fallback;
      setError(next);
      setScanMessage(null);
    },
  });
  const removeProfile = useMutation({
    mutationFn: async (profile: SyncProfile) => {
      if (
        !window.confirm(
          t("PairsPage.removeSyncProfile", { value1: profile.name }),
        )
      )
        return false;
      const result = await ipc.syncProfiles.remove(profile.id);
      if (!result.ok) throw result.error;
      return true;
    },
    onSuccess: async () =>
      client.invalidateQueries({ queryKey: queryKeys.syncProfiles.all }),
    onError: (value) => setError(value as unknown as ApiError),
  });

  function editPair(pair: ProjectPair | "new") {
    setError(null);
    setAdvancedAuthorized(
      pair === "new" || pair.syncDirection === "private_to_git",
    );
    setPairEditor(pair);
    setPairForm(
      pair === "new"
        ? {
            ...emptyPair,
            privateProjectId: privateProjects[0]?.id ?? "",
            gitProjectId: gitProjects[0]?.id ?? "",
            syncProfileId: profiles.data?.[0]?.id ?? "",
          }
        : {
            name: pair.name,
            privateProjectId: pair.privateProjectId,
            sourceSubpath: pair.sourceSubpath,
            gitProjectId: pair.gitProjectId,
            syncDirection: pair.syncDirection,
            syncProfileId: pair.syncProfileId,
            defaultGitIdentityId: pair.defaultGitIdentityId,
            autoSnapshotBeforeSync: pair.autoSnapshotBeforeSync,
          },
    );
  }
  function togglePairDetails(pairId: string) {
    setExpandedPairIds((current) => {
      const next = new Set(current);
      if (next.has(pairId)) next.delete(pairId);
      else next.add(pairId);
      return next;
    });
  }
  async function copyPairId(pairId: string) {
    await navigator.clipboard?.writeText(pairId);
    setCopiedPairId(pairId);
    window.setTimeout(
      () => setCopiedPairId((current) => (current === pairId ? null : current)),
      1200,
    );
  }
  function editProfile(profile: SyncProfile | "new") {
    setError(null);
    setProfileEditor(profile);
    setProfileForm(
      profile === "new"
        ? { ...defaultProfile }
        : {
            name: profile.name,
            includeRules: profile.includeRules,
            excludeRules: profile.excludeRules,
            sensitiveRules: profile.sensitiveRules,
            requiredRules: profile.requiredRules,
            preservedRules: profile.preservedRules,
            forbiddenRules: profile.forbiddenRules,
            deletePolicy: profile.deletePolicy,
            symlinkPolicy: profile.symlinkPolicy,
            lineEndingPolicy: profile.lineEndingPolicy,
            permissionPolicy: profile.permissionPolicy,
            preHooks: profile.preHooks,
            postHooks: profile.postHooks,
            version: profile.version,
          },
    );
  }

  const loading =
    roots.isLoading ||
    projects.isLoading ||
    pairs.isLoading ||
    profiles.isLoading ||
    identities.isLoading;
  const pairPrerequisites = [
    !privateProjects.length
      ? t("PairsPage.scanAtLeastOnePrivateWorkspaceProject")
      : null,
    !gitProjects.length
      ? t("PairsPage.scanAGitWorkspaceWhosePathIsAGit")
      : null,
    !profiles.data?.length ? t("PairsPage.createASyncProfile") : null,
  ].filter((item): item is string => Boolean(item));
  const pairCreationDisabled = loading || pairPrerequisites.length > 0;
  return (
    <Page
      title={t("pairs")}
      intro={t("pairsIntro")}
      tools={
        <div className="section-heading">
          <div>
            <h2>{t("PairsPage.projectPairs")}</h2>
            <small>
              {t("PairsPage.sqliteBackedSyncOperationsAreAvailableOnLocalSync")}
            </small>
          </div>
          <div className="toolbar-actions">
            <button
              className="secondary-button"
              type="button"
              onClick={() => editProfile("new")}
            >
              + {t("PairsPage.syncProfile")}
            </button>
            <span
              className="disabled-action-hint"
              title={
                pairPrerequisites.length
                  ? t("PairsPage.cannotCreateAPairYet", {
                      value1: pairPrerequisites.join(t("listSeparator")),
                    })
                  : undefined
              }
            >
              <button
                className="primary-button"
                type="button"
                onClick={() => editPair("new")}
                disabled={pairCreationDisabled}
              >
                + {t("PairsPage.createPair")}
              </button>
            </span>
          </div>
        </div>
      }
    >
      {error && (
        <div className="workspace-alert danger-alert" role="alert">
          <b>{error.code}</b>
          <span>{error.message}</span>
          <button onClick={() => setError(null)}>×</button>
        </div>
      )}
      {loading && <div className="state-card">{t("loading")}</div>}
      {scanMessage && (
        <div className="workspace-alert" role="status" aria-live="polite">
          <b>{t("PairsPage.workspaceScan")}</b>
          <span>{scanMessage}</span>
          {!scanPairWorkspaces.isPending && (
            <button onClick={() => setScanMessage(null)}>×</button>
          )}
        </div>
      )}
      {!loading && pairPrerequisites.length > 0 && (
        <div className="state-card pair-prerequisite-state" role="status">
          <span>
            <b>{t("PairsPage.beforeCreatingAPair")}</b>{" "}
            {pairPrerequisites.join(t("PairsPage.message"))}
            {misclassifiedGitRoots.length > 0 && (
              <small className="warning-text">
                {t("PairsPage.containsGitProjectsButIsNotTypedAsA", {
                  value1: misclassifiedGitRoots
                    .map((root) => root.name)
                    .join(t("listSeparator")),
                })}
              </small>
            )}
          </span>
          <div className="toolbar-actions">
            {misclassifiedGitRoots.map((root) => (
              <button
                key={root.id}
                className="primary-button"
                type="button"
                disabled={fixGitWorkspaceType.isPending}
                onClick={() => fixGitWorkspaceType.mutate(root)}
              >
                {t("PairsPage.setAsGitWorkspace", { value1: root.name })}
              </button>
            ))}
            {(roots.data ?? []).some(
              (root) =>
                root.enabled &&
                (root.type === "private" || root.type === "git"),
            ) && (
              <button
                className="secondary-button"
                type="button"
                disabled={scanPairWorkspaces.isPending}
                onClick={() => scanPairWorkspaces.mutate()}
              >
                {scanPairWorkspaces.isPending
                  ? t("AdvancedSyncPage.scanning")
                  : t("PairsPage.scanRelevantWorkspaces")}
              </button>
            )}
          </div>
        </div>
      )}
      {!loading && !pairs.data?.length && (
        <div className="state-card">
          {t("PairsPage.noPairsYetScanPrivateGitWorkspacesThenCreate")}
        </div>
      )}
      <div className="pair-list">
        {Array.from(
          new Map(
            (pairs.data ?? []).map((pair) => [
              pair.privateProjectId,
              (pairs.data ?? []).filter(
                (candidate) =>
                  candidate.privateProjectId === pair.privateProjectId,
              ),
            ]),
          ),
        ).map(([privateProjectId, projectPairs]) => (
          <section className="profile-section" key={privateProjectId}>
            <div className="section-heading pair-project-section-heading">
              <div className="pair-project-heading-line">
                <h2>
                  {projectById.get(privateProjectId)?.name ?? privateProjectId}
                </h2>
                <small>
                  {projectPairs.length} {t("PairsPage.independentTargets")}
                </small>
              </div>
              {projectPairs.length > 1 && (
                <small>
                  {t("PairsPage.selectEachTargetOnLocalSyncToInvokeVr")}
                </small>
              )}
            </div>
            <div className="pair-list">
              {projectPairs.map((pair) => {
                const source = projectById.get(pair.privateProjectId);
                const target = projectById.get(pair.gitProjectId);
                return (
                  <article className="pair-card" key={pair.id}>
                    <header
                      className="pair-card-summary"
                      role="button"
                      tabIndex={0}
                      aria-expanded={expandedPairIds.has(pair.id)}
                      aria-controls={`pair-details-${pair.id}`}
                      onClick={() => togglePairDetails(pair.id)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" || event.key === " ") {
                          event.preventDefault();
                          togglePairDetails(pair.id);
                        }
                      }}
                    >
                      <h2>{pair.name}</h2>
                      <div className="pair-card-summary-right">
                        <div className="pair-id-row">
                          <span>{t("ui.pairID")}</span>
                          <code>{pair.id}</code>
                          <button
                            className="pair-id-copy"
                            type="button"
                            onClick={(event) => {
                              event.stopPropagation();
                              void copyPairId(pair.id);
                            }}
                            aria-label={t("PairsPage.copyPairID")}
                          >
                            {copiedPairId === pair.id ? "✓" : "⧉"}
                          </button>
                        </div>
                        <StatusTag tone="safe">
                          {t("PairsPage.saved")}
                        </StatusTag>
                        <span
                          className="pair-expand-indicator searchable-select-chevron"
                          aria-hidden="true"
                        >
                          ⌄
                        </span>
                      </div>
                    </header>
                    {expandedPairIds.has(pair.id) && (
                      <div
                        className="pair-details"
                        id={`pair-details-${pair.id}`}
                      >
                        <div className="pair-direction-row">
                          <span>
                            {t("PairsPage.syncProfile")}:{" "}
                            <b>
                              {profileById.get(pair.syncProfileId)?.name ??
                                pair.syncProfileId}
                            </b>
                          </span>
                          <span>
                            {t("PairsPage.syncDirection")}:{" "}
                            <b>{pair.syncDirection}</b>
                          </span>
                        </div>
                        <div className="pair-map">
                          <section>
                            <div className="pair-repository-path-row">
                              <span className="repository-type-badge repository-type-private">
                                Private
                              </span>
                              {source && <PathDisplay path={source.path} />}
                            </div>
                            {pair.sourceSubpath && (
                              <small>
                                {t("PairsPage.sourceSubpath")}:{" "}
                                {pair.sourceSubpath}
                              </small>
                            )}
                          </section>
                          <span>→</span>
                          <section>
                            <div className="pair-repository-path-row">
                              <span className="repository-type-badge repository-type-git">
                                {t("git")}{" "}
                              </span>
                              {target && <PathDisplay path={target.path} />}
                            </div>
                          </section>
                        </div>
                        <footer className="dialog-actions">
                          <button
                            className="danger-button"
                            type="button"
                            onClick={() => removePair.mutate(pair)}
                          >
                            {t("PairsPage.remove")}
                          </button>
                          <button
                            className="secondary-button"
                            type="button"
                            onClick={() => editPair(pair)}
                          >
                            {t("PairsPage.edit")}
                          </button>
                          <Link
                            className="primary-button pair-preview-button"
                            to="/sync"
                            onClick={() => {
                              sessionStorage.setItem(
                                "vibegui:selected-pair",
                                pair.id,
                              );
                              localStorage.setItem(
                                "vibegui:selected-pair",
                                pair.id,
                              );
                            }}
                          >
                            {t("PairsPage.openLocalSync")}
                          </Link>
                        </footer>
                      </div>
                    )}
                  </article>
                );
              })}
            </div>
          </section>
        ))}
      </div>
      <section className="profile-section">
        <div className="section-heading">
          <h2>{t("PairsPage.syncProfiles")}</h2>
        </div>
        {(profiles.data ?? []).map((profile) => (
          <article className="profile-row" key={profile.id}>
            <div>
              <b>{profile.name}</b>
              <small>
                v{profile.version} · delete={profile.deletePolicy} ·{" "}
                {profile.sensitiveRules.length} {t("ui.sensitiveRules")}{" "}
              </small>
            </div>
            <div className="toolbar-actions">
              <button
                className="secondary-button"
                onClick={() => editProfile(profile)}
              >
                {t("PairsPage.edit")}
              </button>
              <button
                className="danger-button"
                onClick={() => removeProfile.mutate(profile)}
              >
                {t("PairsPage.remove")}
              </button>
            </div>
          </article>
        ))}
      </section>

      <Dialog
        open={pairEditor !== null}
        title={
          pairEditor === "new"
            ? t("PairsPage.createPair")
            : t("PairsPage.editPair")
        }
        onClose={() => setPairEditor(null)}
        className="pair-editor-dialog"
      >
        <form
          className="workspace-form pair-editor-form"
          onSubmit={(event) => {
            event.preventDefault();
            savePair.mutate();
          }}
        >
          <label>
            {t("name")}
            <input
              value={pairForm.name}
              required
              onChange={(e) =>
                setPairForm({ ...pairForm, name: e.target.value })
              }
            />
          </label>
          <label>
            {t("ui.privateProject")}{" "}
            <SearchableSelect
              label={t("ui.privateProject")}
              value={pairForm.privateProjectId}
              required
              searchPlaceholder={t("PairsPage.filterPrivateProjects")}
              emptyText={t("noProjects")}
              options={privateProjects.map((project) => ({
                value: project.id,
                label: `${project.path} · ${project.name}`,
                searchText: `${project.path} ${project.name}`,
                leadingText: project.path,
                trailingText: project.name,
              }))}
              onChange={(privateProjectId) =>
                setPairForm({ ...pairForm, privateProjectId })
              }
            />
          </label>
          <label>
            {t("PairsPage.sourceSubpathOptional")}
            <input
              value={pairForm.sourceSubpath ?? ""}
              placeholder={t(
                "PairsPage.forExamplePackagesGuiBlankMeansTheWholePrivate",
              )}
              onChange={(event) =>
                setPairForm({
                  ...pairForm,
                  sourceSubpath: event.target.value || null,
                })
              }
            />
            <small>
              {t("PairsPage.useThisToSplitOnePrivateProjectIntoIndependent")}
            </small>
          </label>
          <label>
            {t("ui.gitProject")}{" "}
            <SearchableSelect
              label={t("ui.gitProject")}
              value={pairForm.gitProjectId}
              required
              searchPlaceholder={t("PairsPage.filterGitProjects")}
              emptyText={t("noProjects")}
              options={gitProjects.map((project) => ({
                value: project.id,
                label: `${project.path} · ${project.name}`,
                searchText: `${project.path} ${project.name}`,
                leadingText: project.path,
                trailingText: project.name,
              }))}
              onChange={(gitProjectId) =>
                setPairForm({ ...pairForm, gitProjectId })
              }
            />
          </label>
          <label>
            {t("PairsPage.syncProfile")}
            <SearchableSelect
              label={t("PairsPage.syncProfile")}
              value={pairForm.syncProfileId}
              required
              searchPlaceholder={t("PairsPage.filterSyncProfiles")}
              emptyText={t("PairsPage.noMatchingSyncProfiles")}
              options={(profiles.data ?? []).map((profile) => ({
                value: profile.id,
                label: `${profile.name} · v${profile.version}`,
              }))}
              onChange={(syncProfileId) =>
                setPairForm({ ...pairForm, syncProfileId })
              }
            />
          </label>
          <label>
            {t("ui.gitIdentity")}{" "}
            <SearchableSelect
              label={t("ui.gitIdentity")}
              value={pairForm.defaultGitIdentityId ?? ""}
              searchPlaceholder={t("PairsPage.filterGitIdentities")}
              emptyText={t("PairsPage.noMatchingIdentities")}
              options={[
                {
                  value: "",
                  label: t("PairsPage.noDefaultIdentity"),
                },
                ...(identities.data ?? []).map((identity) => ({
                  value: identity.id,
                  label: `${identity.name} · ${identity.host}`,
                })),
              ]}
              onChange={(defaultGitIdentityId) =>
                setPairForm({
                  ...pairForm,
                  defaultGitIdentityId: defaultGitIdentityId || null,
                })
              }
            />
          </label>
          <label>
            {t("PairsPage.direction")}
            <SearchableSelect
              label={t("PairsPage.direction")}
              value={pairForm.syncDirection}
              searchPlaceholder={t("PairsPage.filterDirections")}
              emptyText={t("PairsPage.noMatchingDirections")}
              options={[
                { value: "private_to_git", label: "Private → Git" },
                { value: "bidirectional", label: "Bidirectional (advanced)" },
              ]}
              onChange={(syncDirection) =>
                setPairForm({
                  ...pairForm,
                  syncDirection:
                    syncDirection as ProjectPairInput["syncDirection"],
                })
              }
            />
          </label>
          <AdvancedSyncAuthorization
            direction={pairForm.syncDirection}
            onDirectionChange={(syncDirection) =>
              setPairForm({ ...pairForm, syncDirection })
            }
            onAuthorizationChange={setAdvancedAuthorized}
          />
          <label className="check-row">
            <input
              type="checkbox"
              checked={pairForm.autoSnapshotBeforeSync}
              onChange={(e) =>
                setPairForm({
                  ...pairForm,
                  autoSnapshotBeforeSync: e.target.checked,
                })
              }
            />{" "}
            {t("PairsPage.autoSnapshotBeforeSync")}
          </label>
          <div className="dialog-actions">
            <button
              type="button"
              className="secondary-button"
              onClick={() => setPairEditor(null)}
            >
              {t("cancel")}
            </button>
            <button
              className="primary-button"
              disabled={savePair.isPending || !advancedAuthorized}
            >
              {t("PairsPage.save")}
            </button>
          </div>
        </form>
      </Dialog>

      <Dialog
        open={profileEditor !== null}
        title={
          profileEditor === "new"
            ? t("PairsPage.createSyncProfile")
            : t("PairsPage.editSyncProfile")
        }
        onClose={() => setProfileEditor(null)}
      >
        <form
          className="workspace-form"
          onSubmit={(event) => {
            event.preventDefault();
            saveProfile.mutate();
          }}
        >
          <label>
            {t("name")}
            <input
              required
              value={profileForm.name}
              onChange={(e) =>
                setProfileForm({ ...profileForm, name: e.target.value })
              }
            />
          </label>
          <label>
            {t("ui.includeRules")}{" "}
            <textarea
              rows={3}
              value={profileForm.includeRules.join("\n")}
              onChange={(e) =>
                setProfileForm({
                  ...profileForm,
                  includeRules: lines(e.target.value),
                })
              }
            />
          </label>
          <label>
            {t("ui.excludeRules")}{" "}
            <textarea
              rows={4}
              value={profileForm.excludeRules.join("\n")}
              onChange={(e) =>
                setProfileForm({
                  ...profileForm,
                  excludeRules: lines(e.target.value),
                })
              }
            />
          </label>
          <label>
            {t("ui.sensitiveRules")}{" "}
            <textarea
              rows={4}
              value={profileForm.sensitiveRules.join("\n")}
              onChange={(e) =>
                setProfileForm({
                  ...profileForm,
                  sensitiveRules: lines(e.target.value),
                })
              }
            />
          </label>
          <label>
            {t("PairsPage.requiredSourceRules")}
            <textarea
              rows={3}
              value={profileForm.requiredRules.join("\n")}
              onChange={(e) =>
                setProfileForm({
                  ...profileForm,
                  requiredRules: lines(e.target.value),
                })
              }
            />
            <small>{t("PairsPage.blockThePlanWhenNoSourceFileMatches")}</small>
          </label>
          <label>
            {t("PairsPage.preservedTargetRules")}
            <textarea
              rows={3}
              value={profileForm.preservedRules.join("\n")}
              onChange={(e) =>
                setProfileForm({
                  ...profileForm,
                  preservedRules: lines(e.target.value),
                })
              }
            />
            <small>
              {t("PairsPage.targetOnlyMatchesArePreservedRatherThanTreatedAs")}
            </small>
          </label>
          <label>
            {t("PairsPage.forbiddenBoundaryRules")}
            <textarea
              rows={3}
              value={profileForm.forbiddenRules.join("\n")}
              onChange={(e) =>
                setProfileForm({
                  ...profileForm,
                  forbiddenRules: lines(e.target.value),
                })
              }
            />
            <small>
              {t("PairsPage.matchesAreBlockedAsCriticalSensitiveItems")}
            </small>
          </label>
          <div className="form-columns">
            <label>
              {t("PairsPage.controlledPreSyncSteps")}
              <select
                multiple
                value={profileForm.preHooks}
                onChange={(event) =>
                  setProfileForm({
                    ...profileForm,
                    preHooks: Array.from(
                      event.currentTarget.selectedOptions,
                    ).map((option) => option.value),
                  })
                }
              >
                {(workflowCommands.data ?? []).map((command) => (
                  <option value={command.id} key={command.id}>
                    {command.label} · {command.kind} · {command.riskLevel}
                  </option>
                ))}
              </select>
              <small>
                {t("PairsPage.onlyRegistryCommandIDsAreStoredShellTextIs")}
              </small>
            </label>
            <label>
              {t("PairsPage.controlledPostSyncSteps")}
              <select
                multiple
                value={profileForm.postHooks}
                onChange={(event) =>
                  setProfileForm({
                    ...profileForm,
                    postHooks: Array.from(
                      event.currentTarget.selectedOptions,
                    ).map((option) => option.value),
                  })
                }
              >
                {(workflowCommands.data ?? []).map((command) => (
                  <option value={command.id} key={command.id}>
                    {command.label} ·{" "}
                    {command.declaredOutputs.join(t("listSeparator")) ||
                      "validation only"}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="form-columns">
            <label>
              {t("GitAccountManager.delete")}{" "}
              <select
                value={profileForm.deletePolicy}
                onChange={(e) =>
                  setProfileForm({
                    ...profileForm,
                    deletePolicy: e.target.value,
                  })
                }
              >
                <option value="never">{t("ui.never")}</option>
              </select>
            </label>
            <label>
              {t("ui.symlink")}{" "}
              <select
                value={profileForm.symlinkPolicy}
                onChange={(e) =>
                  setProfileForm({
                    ...profileForm,
                    symlinkPolicy: e.target.value,
                  })
                }
              >
                <option value="skip">{t("ui.skip")}</option>
                <option value="preserve">{t("ui.preserve")}</option>
              </select>
            </label>
            <label>
              {t("ui.lineEnding")}{" "}
              <select
                value={profileForm.lineEndingPolicy}
                onChange={(e) =>
                  setProfileForm({
                    ...profileForm,
                    lineEndingPolicy: e.target.value,
                  })
                }
              >
                <option value="preserve">{t("ui.preserve")}</option>
                <option value="lf">LF</option>
                <option value="crlf">CRLF</option>
              </select>
            </label>
          </div>
          <div className="dialog-actions">
            <button
              type="button"
              className="secondary-button"
              onClick={() => setProfileEditor(null)}
            >
              {t("cancel")}
            </button>
            <button className="primary-button" disabled={saveProfile.isPending}>
              {t("PairsPage.save")}
            </button>
          </div>
        </form>
      </Dialog>
    </Page>
  );
}
