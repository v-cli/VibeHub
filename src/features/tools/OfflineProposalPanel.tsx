import { useRef, useState } from "react";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type { ProposalContext, WorkbenchProposal } from "../../lib/ipc/types";

type Draft = Exclude<WorkbenchProposal, { kind: "clarify" }>;

export function OfflineProposalPanel({
  context,
  onDraft,
  disabled = false,
}: {
  context: ProposalContext;
  onDraft: (draft: Draft) => void;
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [text, setText] = useState("");
  const [result, setResult] = useState<WorkbenchProposal | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const generation = useRef(0);

  function clear() {
    generation.current += 1;
    setBusy(false);
    setResult(null);
    setError("");
  }

  async function propose() {
    const key = ++generation.current;
    setResult(null);
    setError("");
    setBusy(true);
    try {
      const draft = unwrapResult(await ipc.proposals.draft(context, text));
      if (key !== generation.current) return;
      if (
        draft.kind !== "clarify" &&
        (context === "vr-exclude") !== (draft.kind === "vr-exclude")
      ) {
        setError("This draft does not match the active workflow.");
        return;
      }
      setResult(draft);
    } catch (e) {
      if (key === generation.current) setError(apiErrorLabel(e));
    } finally {
      if (key === generation.current) setBusy(false);
    }
  }

  return (
    <section aria-label="Offline proposal assistant">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
          if (open) {
            clear();
            setText("");
          }
        }}
      >
        {open ? "Close offline assistant" : "Open offline assistant"}
      </button>
      {open && (
        <>
          <p>
            Rule-based prototype. No model, network, or command execution.
            Drafts are not saved.
          </p>
          <form
            onSubmit={(event) => {
              event.preventDefault();
              if (!disabled && !busy && text.trim()) void propose();
            }}
          >
            <label>
              What would you like to do?{" "}
              <input
                value={text}
                maxLength={2048}
                disabled={disabled}
                placeholder={
                  context === "vr-exclude"
                    ? "exclude `.docs-private/`"
                    : "Enter an enabled operation label"
                }
                onChange={(event) => {
                  clear();
                  setText(event.target.value);
                }}
              />
            </label>
            <button type="submit" disabled={disabled || busy || !text.trim()}>
              Suggest draft
            </button>
            {busy && (
              <button type="button" onClick={clear}>
                Cancel suggestion
              </button>
            )}
          </form>
          {error && <p role="alert">{error}</p>}
          {result && (
            <div aria-live="polite">
              <p>
                {result.kind === "clarify"
                  ? result.message
                  : result.kind === "vr-exclude"
                    ? `Proposed glob: ${result.glob}`
                    : `Suggested operation: ${result.label}`}
              </p>
              {result.kind !== "clarify" && (
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => {
                    onDraft(result);
                    clear();
                  }}
                >
                  {result.kind === "vr-exclude"
                    ? "Fill manual exclude field"
                    : "Show in manual tools"}
                </button>
              )}
            </div>
          )}
        </>
      )}
    </section>
  );
}
