import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ipc } from "../../lib/ipc";
import type {
  AccountRemovalPreview,
  AccountRemovalRequest,
} from "../../lib/ipc/relay";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import { useReviewApproval } from "../../lib/ipc/useReviewApproval";
import { queryKeys } from "../../lib/query/keys";
import { useLocalWrites } from "./LocalWrites";

const call = async (request: AccountRemovalRequest) =>
  unwrapResult(await ipc.relay.accountRemoval(request));
const discard = (confirmationId: string) =>
  call({ kind: "discard", confirmationId });

export function DesktopAccountRemoval({
  alias,
  onRemoved,
}: {
  alias: string;
  onRemoved: () => void;
}) {
  const [review, setReview] = useState<
    AccountRemovalPreview & { at: number }
  >();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const approval = useReviewApproval(discard);
  const writes = useLocalWrites();
  const queryClient = useQueryClient();
  const blocked = writes.blocked();

  async function preview() {
    if (busy || blocked) return;
    setError("");
    setReview(undefined);
    const generation = approval.begin();
    setBusy(true);
    try {
      const result = await call({ kind: "preview", alias });
      if (result.kind !== "preview")
        throw new Error("Unexpected removal review.");
      if (!approval.receive(generation, result.data.confirmationId)) return;
      if (
        result.data.account.alias !== alias ||
        !!result.data.confirmationId !==
          (result.data.referenceCount === 0 &&
            result.data.unavailableCount === 0)
      ) {
        approval.cancel();
        throw new Error("Account removal review did not match its scope.");
      }
      setReview({ ...result.data, at: Date.now() });
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }

  async function confirm() {
    if (
      busy ||
      blocked ||
      !review?.confirmationId ||
      !approval.take(review.confirmationId)
    )
      return;
    const finish = writes.begin({
      projectName: "Service account directory",
      action: "account-removal",
      scope: {
        reviewedAt: review.at,
        description: `Remove the unused local VR account ${review.account.alias}. No logout, revocation, or route changes.`,
      },
    });
    setReview(undefined);
    if (!finish) {
      void discard(review.confirmationId).catch(() => {});
      return;
    }
    setBusy(true);
    setError("");
    try {
      const result = await call({
        kind: "confirm",
        alias,
        confirmationId: review.confirmationId,
      });
      if (result.kind === "rejected") {
        finish("not-applied");
        setError(result.data);
        return;
      }
      if (
        result.kind !== "removed" ||
        result.data.some((account) => account.alias === alias)
      )
        throw new Error("Unconfirmed removal result.");
      finish(
        "verified",
        "Local account record removed and directory read back. No GitHub or gh login changes.",
      );
      queryClient.setQueryData(queryKeys.relay.directory(), result.data);
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.account(alias),
      });
      if (approval.active()) onRemoved();
    } catch {
      finish("unknown");
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.directory(),
        refetchType: "none",
      });
      setError(
        "Account removal outcome is unknown. Read the local directory independently; do not retry automatically.",
      );
    } finally {
      setBusy(false);
    }
  }

  return (
    <section aria-label="Reviewed local account removal">
      <button disabled={busy || !!blocked} onClick={() => void preview()}>
        Review local account removal
      </button>
      {error && <p role="alert">{error}</p>}
      {review && (
        <div className="relay-approval">
          <p>
            Remove {review.account.alias} (@{review.account.login}, subject{" "}
            {review.account.subject}) from the local VR directory only. This
            does not log out of gh or revoke any GitHub authorization.
          </p>
          <p>
            {review.referenceCount} recorded route references.{" "}
            {review.unavailableCount > 0
              ? `Coverage incomplete: ${review.unavailableCount} unavailable Pairs. Removal blocked.`
              : review.referenceCount > 0
                ? "Removal blocked while the account is still referenced."
                : "Complete coverage; no routes will change."}
          </p>
          <div className="relay-row">
            {review.confirmationId && (
              <button
                className="relay-primary"
                disabled={busy || !!blocked}
                onClick={() => void confirm()}
              >
                Confirm local account removal
              </button>
            )}
            <button
              onClick={() => {
                approval.cancel();
                setReview(undefined);
              }}
            >
              Discard account review
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
