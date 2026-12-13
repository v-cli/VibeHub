import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { queryKeys } from "../../lib/query/keys";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import {
  useReviewApproval,
  type WriteAttempt,
} from "../../lib/ipc/useReviewApproval";
import type { ReviewedVvSave, VvSaveOutcome, VvSavePreview } from "./types";

export function VvSavePreviewPanel({
  projectId,
  projectPath,
  writeAttempt,
  writeBlocked,
}: {
  projectId: string;
  projectPath?: string;
  writeAttempt?: WriteAttempt;
  writeBlocked?: boolean;
}) {
  const [tag, setTag] = useState("");
  const [info, setPreview] = useState<VvSavePreview | null>(null);
  const [message, setMessage] = useState("");
  const [review, setReview] = useState<
    (ReviewedVvSave & { reviewedAt: number }) | null
  >(null);
  const [outcome, setOutcome] = useState<VvSaveOutcome | null>(null);
  const queryClient = useQueryClient();
  const preview = review?.preview ?? info;
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const approval = useReviewApproval(ipc.snapshots.discardSave);

  function discard() {
    setReview(null);
    approval.cancel();
  }

  async function prepare() {
    if (busy || writeBlocked) return;
    const generation = approval.begin();
    setReview(null);
    setBusy(true);
    setError("");
    setOutcome(null);
    setPreview(null);
    try {
      const result = unwrapResult(
        await ipc.snapshots.reviewSave(projectId, tag.trim(), message.trim()),
      );
      if (!approval.receive(generation, result.confirmationId)) return;
      if (projectPath && result.preview.project !== projectPath) {
        discard();
        setError(
          "The registered project directory changed. Select the project again before reviewing a save.",
        );
        return;
      }
      setReview({ ...result, reviewedAt: Date.now() });
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }

  async function apply() {
    if (
      !review ||
      busy ||
      writeBlocked ||
      !approval.take(review.confirmationId)
    )
      return;
    const finish = writeAttempt?.({
      reviewedAt: review.reviewedAt,
      description: `Tag ${review.preview.tag} · ${review.preview.fileCount} files · ${review.preview.archiveDirectory}.`,
    });
    if (writeAttempt && !finish) {
      void ipc.snapshots.discardSave(review.confirmationId).catch(() => {});
      setReview(null);
      return;
    }
    setBusy(true);
    setError("");
    setReview(null);
    setPreview(null);
    try {
      const result = unwrapResult(
        await ipc.snapshots.applySave(review.confirmationId),
      );
      switch (result.state) {
        case "saved":
          finish?.(
            "verified",
            `ZIP presence, index and VERSION were read back: ${result.archivePath}`,
          );
          break;
        case "not_saved":
          finish?.("not-applied");
          break;
        case "partial":
          finish?.(
            "partial",
            result.stage === "index"
              ? `ZIP published: ${result.archivePath}. Index failed and VERSION was not updated.`
              : `ZIP and index saved: ${result.archivePath}. VERSION was not updated.`,
          );
          break;
        case "uncertain":
          finish?.(
            "unknown",
            result.archivePath
              ? `Reported ZIP path, not verified: ${result.archivePath}`
              : undefined,
          );
          break;
      }
      setOutcome(result);
      if (result.state === "saved" || result.state === "partial") {
        void queryClient.invalidateQueries({
          queryKey: queryKeys.snapshots.all,
        });
        void queryClient.invalidateQueries({
          queryKey: ["vv-catalog-diagnosis", projectId],
        });
      }
    } catch {
      finish?.("unknown");
      setOutcome({ state: "uncertain", archivePath: null });
    } finally {
      setBusy(false);
    }
  }

  async function inspect() {
    discard();
    setOutcome(null);
    setBusy(true);
    setError("");
    setPreview(null);
    try {
      setPreview(
        unwrapResult(await ipc.snapshots.previewSave(projectId, tag.trim())),
      );
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="profile-section" aria-label="VV save scope preview">
      <h2>Preview a local VV save</h2>
      <p>
        Preview is read-only. A confirmed local save creates a ZIP and updates
        the index and VERSION. It does not use AI, run hooks, or copy to a cloud
        folder.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && tag.trim()) void inspect();
        }}
      >
        <label>
          Version tag{" "}
          <input
            value={tag}
            maxLength={200}
            disabled={busy}
            onChange={(event) => {
              setTag(event.target.value);
              discard();
              setOutcome(null);
              setPreview(null);
              setError("");
            }}
          />
        </label>
        <button type="submit" disabled={busy || !tag.trim()}>
          {busy ? "Inspecting save scope…" : "Preview save scope"}
        </button>
      </form>
      <label>
        Save message{" "}
        <input
          value={message}
          maxLength={4096}
          disabled={busy}
          onChange={(event) => {
            setMessage(event.target.value);
            discard();
            setOutcome(null);
            setError("");
          }}
        />
      </label>{" "}
      <button
        type="button"
        disabled={busy || writeBlocked || !tag.trim() || !message.trim()}
        onClick={() => void prepare()}
      >
        Review local save
      </button>
      {error && <p role="alert">{error}</p>}
      {outcome && <SaveStatus outcome={outcome} />}
      {preview && (
        <div aria-live="polite">
          <dl>
            <dt>Project directory</dt>
            <dd>
              <code>{preview.project}</code>
            </dd>
            <dt>Proposed tag</dt>
            <dd>{preview.tag}</dd>
            <dt>Archive directory</dt>
            <dd>
              <code>{preview.archiveDirectory}</code>
            </dd>
            <dt>Proposed file scope</dt>
            <dd>
              {preview.fileCount} files ·{" "}
              {preview.totalUncompressedBytes.toLocaleString()} uncompressed
              bytes
            </dd>
            <dt>VERSION impact of a future save</dt>
            <dd>
              {preview.versionUpdate.kind === "create"
                ? "Create VERSION"
                : "Replace VERSION"}{" "}
              with the proposed tag after the ZIP and index are saved.{" "}
              {preview.versionUpdate.includedInZip
                ? "The new VERSION content is included in the ZIP scope."
                : "VERSION is excluded from the ZIP scope, but a save would still update it."}
            </dd>
          </dl>
          {review && (
            <>
              <p>Reviewed message: {review.message}</p>
              <p>
                Only this archive directory is approved. VV allocates the exact
                ZIP filename at save time; the receipt shows the actual path.
              </p>
              <h3>Full reviewed file list</h3>
            </>
          )}
          <ul>
            {(review?.reviewedFiles ?? preview.files).map(({ path, bytes }) => (
              <li key={path}>
                <code>{path}</code> · {bytes.toLocaleString()} bytes
              </li>
            ))}
          </ul>
          {!review && preview.omittedFiles > 0 && (
            <p>
              {preview.omittedFiles} additional files are included in the total
              but not shown in this preview.
            </p>
          )}
          {!review && preview.indexState === "missing" && (
            <p>
              No archive index found. The preview did not scan ZIPs; an
              unindexed tag collision is not ruled out.
            </p>
          )}
          {review ? (
            <>
              <p>
                Confirm only after checking the scope and destination. This
                confirmation is single-use and expires in five minutes.
              </p>
              <button
                type="button"
                disabled={busy || writeBlocked}
                onClick={() => void apply()}
              >
                Confirm and save local ZIP
              </button>{" "}
              <button type="button" disabled={busy} onClick={discard}>
                Cancel save review
              </button>
            </>
          ) : (
            <p>
              Informational only. No archive filename has been allocated, and
              there is no apply action.
            </p>
          )}
        </div>
      )}
    </section>
  );
}

function SaveStatus({ outcome }: { outcome: VvSaveOutcome }) {
  switch (outcome.state) {
    case "not_saved":
      return <p role="status">No new save: {outcome.message}</p>;
    case "saved":
      return (
        <p role="status">
          Saved and confirmed in the index and VERSION:{" "}
          <code>{outcome.archivePath}</code>
        </p>
      );
    case "partial":
      return (
        <p role="alert">
          ZIP published: <code>{outcome.archivePath}</code>.{" "}
          {outcome.stage === "index"
            ? "The index update failed and VERSION was not updated."
            : "The index was updated, but the VERSION update failed."}{" "}
          Inspect the archive and metadata before trying again.
        </p>
      );
    case "uncertain":
      return (
        <p role="alert">
          Save outcome is uncertain. Inspect the ZIP, index and VERSION before
          trying again.
          {outcome.archivePath && (
            <>
              {" "}
              Reported archive: <code>{outcome.archivePath}</code>.
            </>
          )}
        </p>
      );
  }
}
