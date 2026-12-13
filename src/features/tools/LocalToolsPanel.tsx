import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import { apiErrorLabel, unwrapResult } from "../../lib/ipc/result";
import type {
  LocalToolInventory,
  WorkbenchProposal,
} from "../../lib/ipc/types";
import { OfflineProposalPanel } from "./OfflineProposalPanel";

type LocalTool = LocalToolInventory["tools"][number];

export function LocalToolsPanel() {
  const inventory = useQuery({
    queryKey: ["local-tool-descriptors"],
    queryFn: () => ipc.localTools.list().then(unwrapResult),
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [output, setOutput] = useState<{ value: unknown } | null>(null);
  const [suggested, setSuggested] = useState<Extract<
    WorkbenchProposal,
    { kind: "local-operation" }
  > | null>(null);
  const matchesSuggestion = (tool: LocalTool, operationId: string) =>
    suggested?.toolId === tool.descriptor.id &&
    suggested.operationId === operationId &&
    suggested.manifestDigest === tool.manifestDigest;

  async function act(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    setOutput(null);
    setSuggested(null);
    try {
      await action();
    } catch (e) {
      setError(apiErrorLabel(e));
    } finally {
      await inventory.refetch();
      setBusy(false);
    }
  }

  function toggle(tool: LocalTool) {
    return act(async () => {
      const { id } = tool.descriptor;
      unwrapResult(
        tool.enabled
          ? await ipc.localTools.disable(id)
          : await ipc.localTools.enable(id, tool.manifestDigest),
      );
    });
  }

  return (
    <section className="profile-section" aria-label="Local CLI descriptors">
      <h2>Local CLI descriptors</h2>
      {inventory.isPending && <p role="status">Reading local descriptors…</p>}
      {inventory.isError && (
        <p role="alert">{apiErrorLabel(inventory.error)}</p>
      )}
      {inventory.data && !inventory.data.supported && (
        <p>Available on the Linux desktop.</p>
      )}
      {error && <p role="alert">{error}</p>}
      {inventory.data?.supported && (
        <>
          <p>
            Place reviewed JSON descriptors in{" "}
            <code>{inventory.data.directory}</code>, then reload. No executable
            runs during discovery.
          </p>
          <p>
            Local tools run with your account permissions, not in a sandbox.
            Approve only trusted programs and inspect the exact arguments below.
          </p>
          <button
            type="button"
            disabled={busy || inventory.isFetching}
            onClick={() => void act(async () => {})}
          >
            Reload local descriptors
          </button>
          <OfflineProposalPanel
            context="local-tools"
            disabled={busy}
            onDraft={(draft) => {
              if (draft.kind === "local-operation" && !busy)
                setSuggested(draft);
            }}
          />
          {suggested &&
            !inventory.data.tools.some(
              (tool) =>
                tool.enabled &&
                tool.descriptor.operations.some((op) =>
                  matchesSuggestion(tool, op.id),
                ),
            ) && (
              <p role="status">
                The suggested operation changed or is no longer enabled. Refresh
                and request a new draft.
              </p>
            )}
          {inventory.data.issues.map((issue, i) => (
            <p role="alert" key={`${i}:${issue}`}>
              {issue}
            </p>
          ))}
          {inventory.data.tools.length === 0 && (
            <p>No local descriptors were found.</p>
          )}
          {inventory.data.tools.map((tool) => (
            <article key={tool.descriptor.id}>
              <h3>{tool.descriptor.label}</h3>
              <p>
                <code>{tool.descriptor.executable}</code> ·{" "}
                {tool.enabled ? tool.version : "Not enabled"}
              </p>
              <details>
                <summary>Review exact arguments and versions</summary>
                <pre>
                  {JSON.stringify(
                    {
                      version: tool.descriptor.versionArgs,
                      acceptedVersions: tool.descriptor.acceptedVersions,
                      operations: tool.descriptor.operations,
                    },
                    null,
                    2,
                  )}
                </pre>
              </details>
              <button
                type="button"
                disabled={busy}
                onClick={() => void toggle(tool)}
              >
                {tool.enabled
                  ? "Disable local tool"
                  : "Review and enable for this session"}
              </button>
              {tool.enabled &&
                tool.descriptor.operations.map((op) => (
                  <button
                    type="button"
                    key={op.id}
                    disabled={busy}
                    onClick={() =>
                      void act(async () => {
                        setOutput(
                          unwrapResult(
                            await ipc.localTools.pickAndRun(
                              tool.descriptor.id,
                              op.id,
                              tool.manifestDigest,
                            ),
                          ),
                        );
                      })
                    }
                  >
                    {op.label}…
                    {matchesSuggestion(tool, op.id) && " (suggested)"}
                  </button>
                ))}
            </article>
          ))}
          {output && (
            <pre aria-label="Local JSON result">
              {JSON.stringify(output.value, null, 2)}
            </pre>
          )}
        </>
      )}
    </section>
  );
}
