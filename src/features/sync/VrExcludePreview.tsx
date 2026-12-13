import { useState } from "react";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import { useReviewApproval } from "../../lib/ipc/useReviewApproval";
import type { WriteAttempt } from "../../lib/ipc/useReviewApproval";
import { OfflineProposalPanel } from "../tools/OfflineProposalPanel";
import type {
  VrExcludePreview as Preview,
  PrepareVrExclude,
  VrExcludeScope,
  VrWorkbenchPair,
  VrWorkbenchProfile,
} from "../../lib/ipc/types";

export function VrExcludePreview({
  pair,
  onApplied,
  relayProjectId,
  writeAttempt,
  writeBlocked,
}: {
  pair: VrWorkbenchPair;
  onApplied: (profile: VrWorkbenchProfile) => void;
  relayProjectId?: string;
  writeAttempt?: WriteAttempt;
  writeBlocked?: boolean;
}) {
  const [exclude, setExclude] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [scope, setScope] = useState<VrExcludeScope>("current-pair");
  const [profileName, setProfileName] = useState("");
  const [pending, setPending] = useState<{
    id: string;
    request: PrepareVrExclude;
    reviewedAt: number;
  } | null>(null);
  const [notice, setNotice] = useState("");
  const approval = useReviewApproval(ipc.workbench.discardVrExclude);
  function discard() {
    setPending(null);
    approval.cancel();
  }
  function updateExclude(value: string) {
    setExclude(value);
    setPreview(null);
    discard();
    setNotice("");
    setError("");
  }
  async function prepare() {
    const request: PrepareVrExclude = {
      pairId: pair.id,
      exclude: exclude.trim(),
      scope,
      ...(scope === "current-pair" ? { profileName: profileName.trim() } : {}),
    };
    if (busy || writeBlocked) return;
    const generation = approval.begin();
    setBusy(true);
    setPending(null);
    setError("");
    try {
      const result = relayProjectId
        ? await ipc.workbench.prepareRelayExclude({
            projectId: relayProjectId,
            pairId: pair.id,
            exclude: request.exclude,
            profileName: profileName.trim(),
          })
        : await ipc.workbench.prepareVrExclude(request);
      const confirmationId = result.ok ? result.data.confirmationId : null;
      if (!approval.receive(generation, confirmationId)) return;
      if (!result.ok) {
        setError(apiErrorLabel(result.error));
        return;
      }
      if (result.data.preview.pairId !== pair.id) {
        discard();
        setError("VibeRemote returned a preview for a different pair.");
        return;
      }
      setPreview(result.data.preview);
      if (confirmationId)
        setPending({ id: confirmationId, request, reviewedAt: Date.now() });
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }
  async function apply() {
    if (!pending || busy || writeBlocked || !approval.take(pending.id)) return;
    const finish = writeAttempt?.({
      reviewedAt: pending.reviewedAt,
      description: `Pair-only rule + ${pending.request.exclude}; new profile ${pending.request.profileName}.`,
    });
    if (writeAttempt && !finish) {
      void ipc.workbench.discardVrExclude(pending.id).catch(() => {});
      setPending(null);
      return;
    }
    setBusy(true);
    setError("");
    setPending(null);
    setPreview(null);
    try {
      const result = await ipc.workbench.applyVrExclude(pending.id);
      if (!result.ok) {
        finish?.(
          [
            "CONFLICT",
            "INVALID_ARGUMENT",
            "SECURITY_BLOCKED",
            "NOT_FOUND",
            "DEPENDENCY_MISSING",
            "PROTOCOL_MISMATCH",
          ].includes(result.error.code)
            ? "not-applied"
            : "unknown",
        );
        setError(apiErrorLabel(result.error));
        return;
      }
      const notice = `Verified in VibeRemote: ${result.data.name} · v${result.data.version}.`;
      finish?.("verified", notice);
      setNotice(notice);
      if (approval.active()) onApplied(result.data);
    } catch {
      const message =
        "Could not verify the exclude change. It may already be saved. Check the current Pair and profile before trying again.";
      finish?.("unknown");
      setError(message);
    } finally {
      setBusy(false);
    }
  }
  async function review() {
    setBusy(true);
    setPreview(null);
    discard();
    setNotice("");
    setError("");
    try {
      if (relayProjectId) {
        const result = unwrapResult(
          await ipc.relay.read({
            kind: "exclude-preview",
            projectId: relayProjectId,
            pairId: pair.id,
            exclude: exclude.trim(),
          }),
        );
        if (
          result.kind !== "exclude-preview" ||
          result.data.pairId !== pair.id
        ) {
          setError("VibeRemote returned a preview for a different pair.");
          return;
        }
        setPreview(result.data);
        return;
      }
      const result = await ipc.workbench.previewVrExclude(
        pair.id,
        exclude.trim(),
      );
      if (!result.ok) {
        setError(
          result.error.code === "PROTOCOL_MISMATCH"
            ? "This preview requires VibeRemote with the profile.preview-exclude capability. Check the installation in CLI Tools."
            : apiErrorLabel(result.error),
        );
        return;
      }
      if (result.data.pairId !== pair.id) {
        setError("VibeRemote returned a preview for a different pair.");
        return;
      }
      setPreview(result.data);
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section aria-label="Exclude rule preview">
      <h3>Preview a sync exclusion</h3>
      <p>
        Preview does not change settings. A confirmed change updates VR profile
        settings only, not project files or Git history.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && exclude.trim()) void review();
        }}
      >
        <label>
          Exclude glob{" "}
          <input
            value={exclude}
            placeholder=".docs-private/"
            maxLength={1025}
            disabled={busy}
            onChange={(event) => updateExclude(event.target.value)}
          />
        </label>
        <button type="submit" disabled={busy || !exclude.trim()}>
          Preview exclude rule
        </button>
      </form>
      {!relayProjectId && (
        <OfflineProposalPanel
          key={pair.id}
          context="vr-exclude"
          disabled={busy}
          onDraft={(draft) => {
            if (draft.kind === "vr-exclude" && !busy) {
              setScope("current-pair");
              setProfileName("");
              updateExclude(draft.glob);
            }
          }}
        />
      )}
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {preview && (
        <div aria-live="polite">
          <p>
            {preview.profile.name} · v{preview.profile.version}
          </p>
          <p>
            {preview.changed
              ? `Proposed addition: ${exclude.trim()}`
              : "This exclude rule already exists; no change proposed."}
          </p>
          <dl>
            <dt>Current include rules (unchanged)</dt>
            <dd>
              <RuleList rules={preview.profile.rules.include} />
            </dd>
            <dt>Current exclude rules</dt>
            <dd>
              <RuleList rules={preview.profile.rules.exclude} />
            </dd>
            <dt>Proposed exclude rules</dt>
            <dd>
              <RuleList rules={preview.proposedRules.exclude} />
            </dd>
            <dt>Current preserve rules (unchanged)</dt>
            <dd>
              <RuleList rules={preview.profile.rules.preserve} />
            </dd>
          </dl>
          <h4>Pairs using this profile</h4>
          <ul>
            {preview.referencedBy.map((reference) => (
              <li key={reference.id}>
                {reference.name}
                {reference.id === pair.id ? " (selected)" : ""}
              </li>
            ))}
          </ul>
          {preview.referencedBy.length > 1 && (
            <p>
              Editing this shared profile would affect every listed pair. To
              change only this pair, a separate profile would be needed.
            </p>
          )}
          {preview.profile.id === "default" && (
            <p>
              The default profile cannot be edited. A separate profile would be
              needed for any change.
            </p>
          )}
          <p>
            This previews a rule change, not a file scan. A future exclusion
            will not remove files already in Git or its history.
          </p>
          {preview.changed && (
            <fieldset disabled={busy}>
              <legend>Change scope</legend>
              {relayProjectId ? (
                <p>
                  Only {pair.name} will use the new profile. Other Pairs,
                  existing files and VV scope stay unchanged.
                </p>
              ) : (
                <label>
                  Apply to{" "}
                  <select
                    value={scope}
                    onChange={(event) => {
                      setScope(
                        event.target.value === "shared-profile"
                          ? "shared-profile"
                          : "current-pair",
                      );
                      discard();
                      setError("");
                    }}
                  >
                    <option value="current-pair">
                      Only this Pair (new profile)
                    </option>
                    <option
                      value="shared-profile"
                      disabled={preview.profile.id === "default"}
                    >
                      All Pairs using this profile
                    </option>
                  </select>
                </label>
              )}
              {scope === "current-pair" && (
                <label>
                  New profile name{" "}
                  <input
                    value={profileName}
                    maxLength={80}
                    onChange={(event) => {
                      setProfileName(event.target.value);
                      discard();
                      setError("");
                    }}
                  />
                </label>
              )}
              {!pending && (
                <button
                  type="button"
                  disabled={
                    writeBlocked ||
                    (scope === "current-pair"
                      ? !profileName.trim()
                      : preview.profile.id === "default")
                  }
                  onClick={() => void prepare()}
                >
                  Review selected scope
                </button>
              )}
              {pending && (
                <>
                  <p>
                    {pending.request.scope === "current-pair"
                      ? `Create ${pending.request.profileName} and move only ${pair.name} to it.`
                      : `Update ${preview.profile.name} for all ${preview.referencedBy.length} listed Pairs.`}
                  </p>
                  <p>Review is single-use and expires in five minutes.</p>
                  <button
                    type="button"
                    disabled={writeBlocked}
                    onClick={() => void apply()}
                  >
                    Confirm and apply exclusion
                  </button>
                  <button type="button" onClick={discard}>
                    Cancel review
                  </button>
                </>
              )}
            </fieldset>
          )}
        </div>
      )}
    </section>
  );
}

function RuleList({ rules }: { rules: string[] }) {
  return rules.length ? (
    <ul>
      {rules.map((rule, i) => (
        <li key={`${i}:${rule}`}>
          <code>{rule}</code>
        </li>
      ))}
    </ul>
  ) : (
    <span>None</span>
  );
}
