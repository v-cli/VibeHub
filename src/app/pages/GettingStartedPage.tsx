import { useEffect, useState } from "react";
import { Link } from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { ipc, type WorkspaceScan } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import {
  defaultWorkspace,
  suggestedName,
} from "../../features/workspaces/defaults";
import { ErrorState } from "../components/AsyncStates";
import { Page } from "./DashboardPage";

const storageKey = "vibegui:getting-started:v1";
const goals = ["manage", "sync", "snapshot", "git"] as const;
type Goal = (typeof goals)[number];
interface Draft {
  goal: Goal;
  path: string;
  name: string;
  rootId: string;
}
function loadDraft(): Draft {
  const empty: Draft = { goal: "manage", path: "", name: "", rootId: "" };
  try {
    const value = JSON.parse(localStorage.getItem(storageKey) ?? "null");
    if (!value || !goals.includes(value.goal)) return empty;
    return {
      goal: value.goal,
      path: typeof value.path === "string" ? value.path : "",
      name: typeof value.name === "string" ? value.name : "",
      rootId: typeof value.rootId === "string" ? value.rootId : "",
    };
  } catch {
    return empty;
  }
}

export function GettingStartedPage() {
  const { t } = useI18n();
  const client = useQueryClient();
  const [draft, setDraft] = useState(loadDraft);
  const [persisted, setPersisted] = useState(true);
  const [scan, setScan] = useState<WorkspaceScan | null>(null);
  const [browseError, setBrowseError] = useState<unknown>(null);
  useEffect(() => {
    try {
      localStorage.setItem(storageKey, JSON.stringify(draft));
      setPersisted(true);
    } catch {
      setPersisted(false);
    }
  }, [draft]);
  const roots = useQuery({
    queryKey: queryKeys.workspaces.list(),
    queryFn: () => ipc.workspaces.list().then(unwrapResult),
  });
  const tools = useQuery({
    queryKey: queryKeys.tools.list(),
    queryFn: () => ipc.tools.list().then(unwrapResult),
    enabled: draft.goal === "git" || draft.goal === "snapshot",
  });
  const root = roots.data?.find((item) => item.id === draft.rootId);
  const save = useMutation({
    mutationFn: async () => {
      const input = {
        ...defaultWorkspace(),
        path: draft.path.trim(),
        name: draft.name.trim(),
      };
      unwrapResult(await ipc.workspaces.preview(input));
      return ipc.workspaces.create(input).then(unwrapResult);
    },
    onSuccess: async (created) => {
      setDraft((current) => ({ ...current, rootId: created.id }));
      setScan(null);
      await client.invalidateQueries({ queryKey: queryKeys.workspaces.all });
    },
  });
  const scanMutation = useMutation({
    mutationFn: () => ipc.workspaces.scan(root!.id).then(unwrapResult),
    onSuccess: async (result) => {
      setScan(result);
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.workspaces.all }),
        client.invalidateQueries({ queryKey: queryKeys.projects.all }),
      ]);
    },
  });
  const busy = save.isPending || scanMutation.isPending;
  function resetResults() {
    setScan(null);
    save.reset();
    scanMutation.reset();
    setBrowseError(null);
  }
  async function browse() {
    try {
      const path = await open({ directory: true, multiple: false });
      if (typeof path === "string")
        setDraft((current) => ({
          ...current,
          path,
          name: current.name || suggestedName(path),
        }));
      setBrowseError(null);
    } catch (error) {
      setBrowseError(error);
    }
  }
  const toolId = draft.goal === "snapshot" ? "vv" : "git";
  const tool = tools.data?.find((item) => item.id === toolId);
  return (
    <Page title={t("start.title")} intro={t("start.intro")}>
      <p role="status">{t(persisted ? "start.saved" : "start.notSaved")}</p>
      <Link to="/">{t("start.skip")}</Link>
      <fieldset disabled={busy}>
        <legend>{t("start.goal")}</legend>
        <div className="control-links">
          {goals.map((goal) => (
            <label key={goal}>
              <input
                type="radio"
                name="goal"
                checked={draft.goal === goal}
                onChange={() => {
                  resetResults();
                  setDraft({ ...draft, goal });
                }}
              />
              {t(`start.${goal}`)}
            </label>
          ))}
        </div>
      </fieldset>
      {draft.goal === "manage" ? (
        <section aria-label={t("start.manage")}>
          <h2>{t("start.folder")}</h2>
          <p>{t("start.scope")}</p>
          <p>{t("start.noTools")}</p>
          {roots.isPending ? (
            <p role="status">{t("loading")}</p>
          ) : roots.isError ? (
            <ErrorState
              error={roots.error}
              onRetry={() => void roots.refetch()}
            />
          ) : (
            <>
              <label>
                {t("start.existing")}
                <select
                  value={root?.id ?? ""}
                  disabled={busy}
                  onChange={(e) => {
                    resetResults();
                    setDraft({ ...draft, rootId: e.target.value });
                  }}
                >
                  <option value="">{t("start.new")}</option>
                  {roots.data.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name} · {item.path}
                    </option>
                  ))}
                </select>
              </label>
              {draft.rootId && !root && (
                <p role="alert">{t("start.missing")}</p>
              )}
              {!root ? (
                <form
                  className="workspace-form"
                  onSubmit={(event) => {
                    event.preventDefault();
                    if (!busy) save.mutate();
                  }}
                >
                  <fieldset disabled={busy}>
                    <label>
                      {t("ui.approvedAbsolutePath")}
                      <input
                        required
                        value={draft.path}
                        onChange={(e) =>
                          setDraft({ ...draft, path: e.target.value })
                        }
                        onBlur={() => {
                          if (!draft.name)
                            setDraft({
                              ...draft,
                              name: suggestedName(draft.path),
                            });
                        }}
                      />
                    </label>
                    <button
                      type="button"
                      className="secondary-button"
                      onClick={() => void browse()}
                    >
                      {t("ui.browse")}
                    </button>
                    <label>
                      {t("name")}
                      <input
                        required
                        value={draft.name}
                        onChange={(e) =>
                          setDraft({ ...draft, name: e.target.value })
                        }
                      />
                    </label>
                    <p>{t("start.defaults")}</p>
                    <Link to="/workspaces">{t("start.advanced")}</Link>
                    <button
                      className="primary-button"
                      disabled={!draft.path.trim() || !draft.name.trim()}
                    >
                      {t(save.isPending ? "loading" : "start.register")}
                    </button>
                  </fieldset>
                </form>
              ) : (
                <>
                  <p>
                    <b>{root.name}</b> ·{" "}
                    <code style={{ overflowWrap: "anywhere" }}>
                      {root.path}
                    </code>
                  </p>
                  <h2>{t("start.scan")}</h2>
                  <p>{t("start.scanScope")}</p>
                  {!root.enabled && <p role="alert">{t("start.disabled")}</p>}
                  <button
                    className="primary-button"
                    disabled={
                      busy || !root.enabled || scan?.status === "running"
                    }
                    onClick={() => {
                      setScan(null);
                      scanMutation.mutate();
                    }}
                  >
                    {t(scanMutation.isPending ? "loading" : "start.scan")}
                  </button>
                </>
              )}
            </>
          )}
          {browseError != null && <ErrorState error={browseError} />}
          {save.isError && <ErrorState error={save.error} />}
          {scanMutation.isError && (
            <>
              <ErrorState error={scanMutation.error} />
              <p>{t("start.scanFailed")}</p>
            </>
          )}
          {scan && (
            <section aria-label={t("start.result")}>
              <h2>{t("start.result")}</h2>
              <p role="status">{t(`start.${scan.status}`)}</p>
              <p>
                {t("start.counts", {
                  discovered: scan.discovered,
                  indexed: scan.indexed,
                  skipped: scan.skipped,
                })}
              </p>
              {scan.warnings.map((warning, index) => (
                <p key={index} role="alert">
                  {warning.code}: {warning.message}
                </p>
              ))}
              {scan.status === "completed" && (
                <>
                  <p>{t("start.next")}</p>
                  <Link to="/projects">{t("projects")}</Link> ·{" "}
                  <Link to="/sync">{t("start.sync")}</Link>
                </>
              )}
              <Link to="/tasks">{t("tasks")}</Link>
            </section>
          )}
        </section>
      ) : (
        <section aria-label={t(`start.${draft.goal}`)}>
          <h2>{t(`start.${draft.goal}`)}</h2>
          <p>{t(`start.${draft.goal}Scope`)}</p>
          {draft.goal === "sync" ? (
            <p>{t("start.noTools")}</p>
          ) : (
            <>
              <h3>
                {t("start.dependencies")}: {toolId}
              </h3>
              {tools.isPending ? (
                <p role="status">{t("loading")}</p>
              ) : tools.isError ? (
                <ErrorState
                  error={tools.error}
                  onRetry={() => void tools.refetch()}
                />
              ) : (
                <p>
                  {t(
                    tool?.health === "healthy"
                      ? "start.toolReady"
                      : "start.toolCheck",
                  )}
                </p>
              )}
              <Link to="/tools">{t("tools")}</Link>
            </>
          )}
          <Link
            className="primary-button"
            to={
              draft.goal === "sync"
                ? "/sync"
                : draft.goal === "snapshot"
                  ? "/snapshots"
                  : "/git"
            }
          >
            {t("start.continue")}
          </Link>
        </section>
      )}
    </Page>
  );
}
