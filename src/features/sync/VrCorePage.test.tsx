import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { VrCorePage } from "./VrCorePage";
import { ipc } from "../../lib/ipc";

vi.mock("../../lib/ipc", () => ({
  ipc: {
    pairs: { list: vi.fn().mockResolvedValue({ ok: true, data: [] }) },
    vibeRemote: { core: vi.fn() },
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("VR core GUI", () => {
  it("previews setup before allowing explicit worktree creation", async () => {
    const core = vi.mocked(ipc.vibeRemote.core);
    core.mockImplementation(async (operation) => ({
      ok: true,
      requestId: "r",
      warnings: [],
      data:
        operation === "pair.list"
          ? { pairs: [] }
          : operation === "profile.list"
            ? { profiles: [] }
            : { ready: true, created: false },
    }));
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    try {
      render(<VrCorePage view="pairs" />);
      await screen.findByRole("button", {
        name: "Preview new Git worktree and VR pair",
      });
      fireEvent.change(
        screen.getAllByLabelText("Name", { selector: "input" })[1],
        { target: { value: "demo" } },
      );
      fireEvent.change(screen.getByLabelText("Private path"), {
        target: { value: "/p" },
      });
      fireEvent.change(screen.getByLabelText("Git worktree root"), {
        target: { value: "/g" },
      });
      fireEvent.click(
        screen.getByRole("button", {
          name: "Preview new Git worktree and VR pair",
        }),
      );
      await screen.findByRole("button", { name: "Confirm reviewed setup" });
      expect(core).toHaveBeenCalledWith("project.init", undefined, undefined, {
        name: "demo",
        private: "/p",
        git: "/g",
      });
      expect(
        core.mock.calls.some(
          ([, , , options]) =>
            options && "confirm" in options && options.confirm === true,
        ),
      ).toBe(false);
      fireEvent.change(screen.getByLabelText("Git worktree root"), {
        target: { value: "/changed" },
      });
      expect(
        screen.queryByRole("button", { name: "Confirm reviewed setup" }),
      ).toBeNull();
    } finally {
      confirm.mockRestore();
    }
  });

  it("cannot recover without inspecting the exact journal and confirming rollback", async () => {
    const core = vi.mocked(ipc.vibeRemote.core);
    core.mockImplementation(async (operation) => ({
      ok: true,
      requestId: "r",
      warnings: [],
      data:
        operation === "pair.list"
          ? { pairs: [] }
          : operation === "profile.list"
            ? { profiles: [] }
            : operation === "sync.plans"
              ? { plans: [] }
              : { journal: { id: "op-1" } },
    }));
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    try {
      render(<VrCorePage view="sync" />);
      await screen.findByRole("button", { name: "Inspect recovery journal" });
      expect(
        screen.queryByRole("button", { name: "Confirm reviewed recovery" }),
      ).toBeNull();
      fireEvent.change(
        screen.getByLabelText(/Operation ID from pending record/),
        { target: { value: "op-1" } },
      );
      fireEvent.click(
        screen.getByRole("button", { name: "Inspect recovery journal" }),
      );
      fireEvent.click(
        await screen.findByRole("button", {
          name: "Confirm reviewed recovery",
        }),
      );
      await waitFor(() =>
        expect(core).toHaveBeenCalledWith("sync.recover", "op-1", undefined, {
          confirm: true,
          rollback: true,
        }),
      );
      expect(
        core.mock.calls.filter(([op]) => op === "sync.inspect"),
      ).toHaveLength(2);
    } finally {
      confirm.mockRestore();
    }
  });
  it("loads only VR pair/profile state and sends an explicit pair creation", async () => {
    const core = vi.mocked(ipc.vibeRemote.core);
    core.mockImplementation(async (operation) => ({
      ok: true,
      requestId: "r",
      warnings: [],
      data:
        operation === "pair.list"
          ? { pairs: [] }
          : operation === "profile.list"
            ? { profiles: [{ id: "default", name: "default", version: 1 }] }
            : { pair: { id: "vr-id" } },
    }));
    render(<VrCorePage view="pairs" />);
    await screen.findByText("default · v1");
    fireEvent.change(
      screen.getAllByLabelText("Name", { selector: "input" })[1],
      { target: { value: "demo" } },
    );
    fireEvent.change(screen.getByLabelText("Private path"), {
      target: { value: "/private" },
    });
    fireEvent.change(screen.getByLabelText("Git worktree root"), {
      target: { value: "/git" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Add via VR" }));
    await waitFor(() =>
      expect(core).toHaveBeenCalledWith("pair.add", undefined, undefined, {
        name: "demo",
        private: "/private",
        git: "/git",
      }),
    );
  });

  it("does not offer apply without a saved plan", async () => {
    const core = vi.mocked(ipc.vibeRemote.core);
    core.mockImplementation(async (operation) => ({
      ok: true,
      requestId: "r",
      warnings: [],
      data:
        operation === "pair.list"
          ? {
              pairs: [
                {
                  id: "vr-id",
                  name: "x",
                  privateRoot: "/p",
                  gitRoot: "/g",
                  profileId: "default",
                },
              ],
            }
          : operation === "profile.list"
            ? { profiles: [] }
            : operation === "sync.plans"
              ? { plans: [] }
              : { plan: {} },
    }));
    render(<VrCorePage view="sync" />);
    await screen.findByText("x", { selector: "option" });
    fireEvent.change(screen.getByLabelText("Choose pair"), {
      target: { value: "vr-id" },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Save and review plan" }),
    );
    await screen.findByRole("alert");
    expect(
      screen.queryByRole("button", { name: "Confirm and apply reviewed plan" }),
    ).toBeNull();
  });
});
