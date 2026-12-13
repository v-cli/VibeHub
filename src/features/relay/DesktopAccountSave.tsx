import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type {
  AccountSavePreview,
  AccountSaveRequest,
  RelayAccount,
} from "../../lib/ipc/relay";
import { useReviewApproval } from "../../lib/ipc/useReviewApproval";
import { queryKeys } from "../../lib/query/keys";
import { useLocalWrites } from "./LocalWrites";

const call = async (request: AccountSaveRequest) =>
  unwrapResult(await ipc.relay.accountSave(request));
const discard = (confirmationId: string) =>
  call({ kind: "discard", confirmationId });

type Props = {
  account?: RelayAccount;
  onSaved: (account: RelayAccount, changed: boolean) => void;
};
export function DesktopAccountSave(props: Props) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        {open
          ? "Close account draft"
          : props.account
            ? "Review login source update"
            : "Register existing GitHub login"}
      </button>
      {open && (
        <AccountForm
          {...props}
          onSaved={(account, changed) => {
            setOpen(false);
            props.onSaved(account, changed);
          }}
        />
      )}
    </>
  );
}

function AccountForm({ account, onSaved }: Props) {
  const mode = account ? "update" : "add";
  const [alias, setAlias] = useState(account?.alias ?? "");
  const [login, setLogin] = useState(account?.login ?? "");
  const [review, setReview] = useState<AccountSavePreview & { at: number }>();
  const [consent, setConsent] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const approval = useReviewApproval(discard);
  const writes = useLocalWrites();
  const queryClient = useQueryClient();
  const blocked = writes.blocked();

  function invalidate() {
    approval.cancel();
    setConsent(false);
    setReview(undefined);
    setError("");
  }

  async function preview() {
    if (busy || blocked || !alias.trim() || !login.trim()) return;
    invalidate();
    const generation = approval.begin();
    setBusy(true);
    try {
      const result = await call({
        kind: "preview",
        alias: alias.trim(),
        mode,
        login: login.trim(),
      });
      if (result.kind !== "preview")
        throw new Error("Unexpected account review.");
      if (!approval.receive(generation, result.data.confirmationId)) return;
      const data = result.data;
      if (
        data.mode !== mode ||
        data.alias !== alias.trim() ||
        data.login !== login.trim() ||
        (account
          ? data.before?.alias !== account.alias ||
            data.before.subject !== account.subject
          : !!data.before || data.references.length > 0)
      ) {
        invalidate();
        throw new Error(
          "Account review did not match the requested account. Read the current directory and review again.",
        );
      }
      setReview({ ...data, at: Date.now() });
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
      !consent ||
      !review ||
      !approval.take(review.confirmationId)
    )
      return;
    const finish = writes.begin({
      projectName: "Service account directory",
      action: "account-save",
      scope: {
        reviewedAt: review.at,
        description: `${mode === "add" ? "Register" : "Update the saved login source for"} ${review.alias}; separately consented to GitHub.com subject verification. No route or permission changes.`,
      },
    });
    setReview(undefined);
    setConsent(false);
    if (!finish) {
      void discard(review.confirmationId).catch(() => {});
      return;
    }
    setBusy(true);
    setError("");
    try {
      const result = await call({
        kind: "confirm",
        confirmationId: review.confirmationId,
        verifyOnline: true,
      });
      if (result.kind === "rejected") {
        finish("not-applied");
        setError(result.data);
        return;
      }
      if (
        result.kind !== "saved" ||
        result.data.account.alias !== review.alias ||
        result.data.account.login.toLowerCase() !==
          review.login.toLowerCase() ||
        (review.before && result.data.account.subject !== review.before.subject)
      )
        throw new Error("Unconfirmed account save result.");
      finish(
        "verified",
        result.data.changed
          ? "GitHub.com subject verified; local account and references read back. No repository permissions verified."
          : "GitHub.com subject reverified. No local change or repository permission check.",
      );
      await queryClient.cancelQueries({
        queryKey: queryKeys.relay.directory(),
      });
      queryClient.setQueryData(
        queryKeys.relay.directory(),
        result.data.directory,
      );
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.account(review.alias),
        refetchType: "none",
      });
      if (approval.active()) onSaved(result.data.account, result.data.changed);
    } catch {
      finish("unknown");
      void queryClient.invalidateQueries({
        queryKey: queryKeys.relay.directory(),
        refetchType: "none",
      });
      setError(
        "Account outcome is unknown. Read the service account directory independently; do not retry automatically.",
      );
    } finally {
      setBusy(false);
    }
  }

  return (
    <section
      aria-label={
        account
          ? "Review service account update"
          : "Review service account registration"
      }
      className="relay-approval"
    >
      <p>
        Use an existing saved GitHub.com login. VibeHub does not ask for a
        token, sign in, sign out, or change your active gh account.
      </p>
      {!account && (
        <label className="relay-field">
          Account alias{" "}
          <input
            value={alias}
            disabled={busy}
            onChange={(e) => {
              invalidate();
              setAlias(e.target.value);
            }}
          />
        </label>
      )}
      <label className="relay-field">
        Saved GitHub login{" "}
        <input
          value={login}
          disabled={busy}
          onChange={(e) => {
            invalidate();
            setLogin(e.target.value);
          }}
        />
      </label>
      <button
        disabled={busy || !!blocked || !alias.trim() || !login.trim()}
        onClick={() => void preview()}
      >
        Preview account change offline
      </button>
      {error && <p role="alert">{error}</p>}
      {review && (
        <>
          <p>
            {review.alias}:{" "}
            {review.before
              ? `@${review.before.login} · subject ${review.before.subject} → @${review.login}; only the same subject is allowed.`
              : `register @${review.login}; subject will be verified only after confirmation.`}
          </p>
          {review.before && (
            <p>
              {review.sourceMatches
                ? "Use the same approved gh executable."
                : "Replace the saved login source with the currently approved gh executable."}
            </p>
          )}
          <p>
            {review.references.length} recorded direction references. No routes
            will be created, removed, or migrated.
          </p>
          <ul>
            {review.references.map((r) => (
              <li key={`${r.pairId}/${r.remote}/${r.direction}`}>
                {r.pairName ?? `Missing Pair (${r.pairId})`} / {r.remote} ·{" "}
                {r.direction === "fetch" ? "Fetch" : "Push"}
              </li>
            ))}
          </ul>
          <label className="relay-field">
            <input
              type="checkbox"
              checked={consent}
              disabled={busy || !!blocked}
              onChange={(e) => setConsent(e.target.checked)}
            />{" "}
            Allow VibeRemote to use this saved gh login to verify its subject at
            GitHub.com. No repository permission check or Git transfer.
          </label>
          <div className="relay-row">
            <button
              className="relay-primary"
              disabled={!consent || busy || !!blocked}
              onClick={() => void confirm()}
            >
              Verify and save account
            </button>
            <button onClick={invalidate}>Discard account draft review</button>
          </div>
        </>
      )}
    </section>
  );
}
