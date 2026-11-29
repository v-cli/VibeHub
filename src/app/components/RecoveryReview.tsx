import { useEffect, useRef, useState } from "react";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import type {
  RecoveryEntryReview,
  SyncRecoveryNotice,
} from "../../lib/ipc/types";
import { useI18n } from "../../lib/i18n/I18nProvider";

export function RecoveryReview({ notices }: { notices: SyncRecoveryNotice[] }) {
  const { t } = useI18n();
  const active = useRef<string | null>(null);
  const mounted = useRef(true);
  const [busy, setBusy] = useState(false);
  const [manifestState, setManifestState] = useState("");
  const [selected, setSelected] = useState("");
  const [reviewed, setReviewed] = useState("");
  const [rows, setRows] = useState<RecoveryEntryReview[] | null>(null);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const options = notices.flatMap((notice) =>
    notice.recordIds.map((recordId) => ({
      key: JSON.stringify([notice.pairId, notice.projectId, recordId]),
      label: `${notice.pairId} / ${notice.projectId} / ${recordId}`,
      pairId: notice.pairId,
      projectId: notice.projectId,
      recordId,
    })),
  );
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (active.current)
        void ipc.syncRecovery.cancel(active.current).catch(() => {});
    };
  }, []);

  async function start() {
    const option = options.find((item) => item.key === selected);
    if (!option || active.current) return;
    const requestId = crypto.randomUUID();
    active.current = requestId;
    setBusy(true);
    setRows(null);
    setError("");
    setStatus("");
    setReviewed(option.label);
    try {
      const result = await ipc.syncRecovery.review({
        pairId: option.pairId,
        projectId: option.projectId,
        recordId: option.recordId,
        requestId,
      });
      // Never publish results after unmount. Unmount cancellation is best
      // effort: it may arrive before backend worker registration.
      if (mounted.current) {
        const review = unwrapResult(result);
        setRows(review.entries);
        setManifestState(
          {
            original_matches: t(
              "RecoveryReview.databaseMatchesOriginalManifest",
            ),
            candidate_matches: t(
              "RecoveryReview.databaseMatchesCandidateManifest",
            ),
            diverged: t("RecoveryReview.databaseManifestHasDiverged"),
            unavailable: t(
              "RecoveryReview.manifestUnavailableMissingInvalidEvidenceOrDatabaseUnavailable",
            ),
          }[review.manifestState],
        );
      }
    } catch {
      if (mounted.current)
        setError(
          t("RecoveryReview.reviewWasCancelledOrCouldNotSafelyCompleteNo"),
        );
    } finally {
      if (active.current === requestId) active.current = null;
      if (mounted.current) setBusy(false);
    }
  }
  async function cancel() {
    const id = active.current;
    if (!id) return;
    try {
      const accepted = unwrapResult(await ipc.syncRecovery.cancel(id));
      if (mounted.current && active.current === id)
        setStatus(
          accepted
            ? t("RecoveryReview.cancellationRequestedWaitingForTheWorkerToStop")
            : t(
                "RecoveryReview.workerIsNotRegisteredOrHasFinishedRetryCancellation",
              ),
        );
    } catch {
      if (mounted.current && active.current === id)
        setStatus(t("RecoveryReview.cancellationRequestFailedPleaseRetry"));
    }
  }
  const labels: Record<RecoveryEntryReview["state"], string> = {
    original_matches: t("RecoveryReview.originalContentMatches"),
    applied_matches: t("RecoveryReview.appliedContentMatches"),
    restore_from_backup_possible: t(
      "RecoveryReview.targetMissingMatchingBackupIsARecoveryCandidate",
    ),
    unknown_changes: t("RecoveryReview.unknownChanges"),
    unavailable: t("RecoveryReview.unavailable"),
  };
  return (
    <section aria-label={t("RecoveryReview.readOnlyRecoveryReview")}>
      <p>
        {t(
          "RecoveryReview.reviewDescribesObservedFileContentsOnlyNotManifestRecovery",
        )}
      </p>
      <label>
        {t("RecoveryReview.recoveryRecord")}
        <select
          value={selected}
          disabled={busy}
          onChange={(event) => {
            setSelected(event.target.value);
            setRows(null);
            setError("");
            setStatus("");
          }}
        >
          <option value="">{t("RecoveryReview.selectARecord")}</option>
          {options.map((option) => (
            <option key={option.key} value={option.key}>
              {option.label}
            </option>
          ))}
        </select>
      </label>
      <button
        disabled={busy || !options.some((option) => option.key === selected)}
        onClick={() => void start()}
      >
        {t("RecoveryReview.startReadOnlyReview")}
      </button>
      {busy && (
        <>
          <p role="status">{t("RecoveryReview.reviewRunningInBackground")}</p>
          <button onClick={() => void cancel()}>
            {t("RecoveryReview.cancelReview")}
          </button>
        </>
      )}
      {busy && status && <p role="status">{status}</p>}
      {error && <p role="alert">{error}</p>}
      {rows !== null && (
        <div>
          <p>{manifestState}</p>
          <h3>
            {t("RecoveryReview.reviewResults")}: {reviewed}
          </h3>
          <p>
            {t("RecoveryReview.entriesShowingUpTo200ResultsDoNotAuthorize", {
              value1: rows.length,
            })}
          </p>
          <ul aria-label={t("RecoveryReview.allReviewResultCounts")}>
            {(Object.keys(labels) as RecoveryEntryReview["state"][]).map(
              (state) => (
                <li key={state}>
                  {labels[state]}:{" "}
                  {rows.filter((row) => row.state === state).length}
                </li>
              ),
            )}
          </ul>
          <ul>
            {rows.slice(0, 200).map((row) => (
              <li key={row.relativePath}>
                {row.relativePath}: {labels[row.state]} —{" "}
                {row.backupMatchesOriginal
                  ? t("RecoveryReview.backupMatchesOriginal")
                  : t("RecoveryReview.noMatchingBackupVerified")}
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
