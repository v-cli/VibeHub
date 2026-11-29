import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { useI18n } from "../../lib/i18n/I18nProvider";

export function SafetySnapshotsPanel() {
  const { t } = useI18n();
  const [project, setProject] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const active = useRef<string | null>(null);
  const mounted = useRef(true);
  const projects = useQuery({
    queryKey: ["safety-snapshot-projects"],
    queryFn: () =>
      ipc.projects.list({ page: 1, pageSize: 100 }).then(unwrapResult),
  });
  const catalog = useQuery({
    queryKey: ["safety-snapshots", project],
    enabled: !!project,
    queryFn: () => ipc.safetySnapshots.list(project).then(unwrapResult),
  });
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (active.current)
        void ipc.safetySnapshots.cancel(active.current).catch(() => {});
    };
  }, []);
  async function run(record?: string) {
    if (!project || active.current) return;
    const id = crypto.randomUUID();
    active.current = id;
    setBusy(true);
    setMessage("");
    try {
      if (record) {
        const result = unwrapResult(
          await ipc.safetySnapshots.verify(project, record, id),
        );
        if (mounted.current)
          setMessage(
            t(
              "SafetySnapshotsPanel.snapshotContentsVerifiedFilesBytesNotRestoreAuthorization",
              { value1: result.fileCount, value2: result.totalBytes },
            ),
          );
      } else {
        const result = unwrapResult(
          await ipc.safetySnapshots.create(project, id),
        );
        if (mounted.current)
          setMessage(
            t("SafetySnapshotsPanel.createdReverifyBeforeRecovery", {
              value1: result,
            }),
          );
      }
    } catch {
      if (mounted.current)
        setMessage(
          t(
            "SafetySnapshotsPanel.operationCancelledOrFailedSnapshotValidityIsUnknownPartial",
          ),
        );
    } finally {
      active.current = null;
      if (mounted.current) {
        setBusy(false);
        void catalog.refetch();
      }
    }
  }
  async function cancel() {
    const id = active.current;
    if (!id) return;
    try {
      const accepted = unwrapResult(await ipc.safetySnapshots.cancel(id));
      if (mounted.current && active.current === id)
        setMessage(
          accepted
            ? t("SafetySnapshotsPanel.cancellationRequestedWaitingForWorker")
            : t(
                "SafetySnapshotsPanel.workerNotRegisteredOrFinishedRetryIfStillRunning",
              ),
        );
    } catch {
      if (mounted.current && active.current === id)
        setMessage(t("SafetySnapshotsPanel.cancellationFailedRetry"));
    }
  }
  return (
    <section aria-label={t("SafetySnapshotsPanel.localSafetySnapshots")}>
      <h2>{t("SafetySnapshotsPanel.localSafetySnapshots")}</h2>
      <p>
        {t(
          "SafetySnapshotsPanel.separateFromVibeVersionSnapshotsRecordsMayBeIncompleteListing",
        )}
      </p>
      {projects.isError && (
        <p role="alert">{t("SafetySnapshotsPanel.projectsUnavailable")}</p>
      )}
      <label>
        {t("SafetySnapshotsPanel.safetySnapshotProject")}
        <select
          disabled={busy}
          value={project}
          onChange={(e) => {
            setProject(e.target.value);
            setMessage("");
          }}
        >
          <option value="">{t("SafetySnapshotsPanel.selectProject")}</option>
          {projects.data?.items.map((item) => (
            <option key={item.id} value={item.id}>
              {item.name}
            </option>
          ))}
        </select>
      </label>
      <button disabled={!project || busy} onClick={() => void run()}>
        {t("SafetySnapshotsPanel.createSafetySnapshot")}
      </button>
      {busy && (
        <button onClick={() => void cancel()}>
          {t("SafetySnapshotsPanel.cancelSnapshotTask")}
        </button>
      )}
      {busy && (
        <p role="status">{t("SafetySnapshotsPanel.workingInBackground")}</p>
      )}
      {message && <p role="status">{message}</p>}
      {project && catalog.isPending && (
        <p role="status">{t("SafetySnapshotsPanel.loadingSnapshotRecords")}</p>
      )}
      {catalog.isError && (
        <p role="alert">
          {t(
            "SafetySnapshotsPanel.snapshotCatalogUnavailableBackupsMayStillExist",
          )}
        </p>
      )}
      {project && (
        <button disabled={busy} onClick={() => void catalog.refetch()}>
          {t("SafetySnapshotsPanel.refreshSnapshotRecords")}
        </button>
      )}
      <ul>
        {catalog.data?.map((record) => (
          <li key={record}>
            {record} — {t("SafetySnapshotsPanel.unverifiedRecord")}{" "}
            <button disabled={busy} onClick={() => void run(record)}>
              {t("SafetySnapshotsPanel.verifySnapshot")}
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
