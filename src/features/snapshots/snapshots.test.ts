import { beforeEach, describe, expect, it } from "vitest";
import { mockIpc, resetMockIpc } from "../../lib/ipc/mock";

beforeEach(resetMockIpc);

describe("snapshot IPC contract", () => {
  it("filters the offline metadata store without exposing private paths", async () => {
    const result = await mockIpc.snapshots.list({ projectId: "p2" });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.data).toHaveLength(1);
    expect(result.data[0].storeState).toBe("offline");
    expect(JSON.stringify(result.data)).not.toMatch(/\/Users\/|\/Volumes\//);
  });

  it("rejects a reused stale restore plan", async () => {
    const preview = await mockIpc.snapshots.previewRestore(
      "p1",
      "snap-release",
    );
    expect(preview.ok).toBe(true);
    if (!preview.ok) return;
    const input = {
      planToken: preview.data.planToken,
      confirmationToken: preview.data.confirmationText,
      createRollbackSnapshot: true,
    };
    expect((await mockIpc.snapshots.restore(input)).ok).toBe(true);
    const stale = await mockIpc.snapshots.restore(input);
    expect(stale.ok).toBe(false);
    if (!stale.ok) expect(stale.error.code).toBe("CONFLICT");
  });

  it("rejects cancellation after the safe cancellation point", async () => {
    const preview = await mockIpc.snapshots.previewRestore(
      "p1",
      "snap-release",
    );
    if (!preview.ok) throw new Error("preview failed");
    const execution = await mockIpc.snapshots.restore({
      planToken: preview.data.planToken,
      confirmationToken: preview.data.confirmationText,
      createRollbackSnapshot: false,
    });
    if (!execution.ok) throw new Error("restore failed");
    const cancelled = await mockIpc.snapshots.cancelRestore(
      execution.data.taskId,
    );
    expect(cancelled.ok).toBe(false);
    if (!cancelled.ok) expect(cancelled.error.code).toBe("CONFLICT");
  });

  it("only applies controlled hook plans", async () => {
    const rejected = await mockIpc.snapshots.applyHook(
      "p1",
      "rm -rf / && arbitrary-shell",
    );
    expect(rejected.ok).toBe(false);
    if (!rejected.ok) expect(rejected.error.code).toBe("SECURITY_BLOCKED");
  });
});
