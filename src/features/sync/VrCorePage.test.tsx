import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VrCorePage } from "./VrCorePage";
import { ipc } from "../../lib/ipc";

vi.mock("../../lib/ipc", () => ({
  ipc: {
    pairs: { list: vi.fn().mockResolvedValue({ ok: true, data: [] }) },
    vibeRemote: { core: vi.fn() },
    proposals: { draft: vi.fn() },
    workbench: {
      read: vi.fn(),
      listVrProfiles: vi.fn(),
      previewVrExclude: vi.fn(),
      prepareVrExclude: vi.fn(),
      applyVrExclude: vi.fn(),
      discardVrExclude: vi.fn().mockResolvedValue({ ok: true, data: true }),
    },
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("VR core GUI", () => {
  beforeEach(() => {
    vi.mocked(ipc.workbench.read).mockResolvedValue({
      ok: true,
      requestId: "r",
      warnings: [],
      data: { pairs: [] },
    });
    vi.mocked(ipc.workbench.listVrProfiles).mockResolvedValue({
      ok: true,
      requestId: "r",
      warnings: [],
      data: {
        profiles: [
          {
            id: "default",
            name: "default",
            version: 1,
            rules: { include: [], exclude: [], preserve: [] },
          },
        ],
      },
    });
  });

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
    expect(ipc.workbench.read).toHaveBeenCalledWith("vr.pair.list");
    expect(
      core.mock.calls.some(([operation]) => operation === "pair.list"),
    ).toBe(false);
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

  it("shows the shared profile impact without offering to apply the preview", async () => {
    const pair = {
      id: "pair-a",
      name: "Alpha",
      privateRoot: "/p",
      gitRoot: "/g",
      profileId: "shared",
    };
    const rules = { include: ["src"], exclude: ["tmp"], preserve: ["local"] };
    vi.mocked(ipc.workbench.read).mockResolvedValue({
      ok: true,
      requestId: "r",
      warnings: [],
      data: { pairs: [pair] },
    });
    const preview = vi.mocked(ipc.workbench.previewVrExclude);
    preview.mockResolvedValue({
      ok: true,
      requestId: "r",
      warnings: [],
      data: {
        pairId: pair.id,
        profile: { id: "shared", name: "shared", version: 2, rules },
        proposedRules: { ...rules, exclude: ["tmp", ".docs-private/"] },
        referencedBy: [
          { id: pair.id, name: "Alpha" },
          { id: "pair-b", name: "Beta" },
        ],
        changed: true,
      },
    });
    render(<VrCorePage view="pairs" />);
    await screen.findByRole("option", { name: "Alpha" });
    fireEvent.change(screen.getByLabelText("Choose pair"), {
      target: { value: pair.id },
    });
    fireEvent.change(screen.getByLabelText("Exclude glob"), {
      target: { value: ".docs-private/" },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Preview exclude rule" }),
    );
    expect(await screen.findByText("Beta")).toBeInTheDocument();
    expect(preview).toHaveBeenCalledWith(pair.id, ".docs-private/");
    expect(
      screen.getByText(/separate profile would be needed/),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /apply/i }),
    ).not.toBeInTheDocument();
    expect(ipc.vibeRemote.core).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Exclude glob"), {
      target: { value: "other" },
    });
    expect(screen.queryByText("Beta")).not.toBeInTheDocument();
  });

  it("hands an offline draft to the same manual form without preview or apply", async () => {
    const pair = {
      id: "pair-a",
      name: "Alpha",
      privateRoot: "/p",
      gitRoot: "/g",
      profileId: "default",
    };
    const ok = <T,>(data: T) => ({
      ok: true as const,
      requestId: "r",
      warnings: [],
      data,
    });
    vi.mocked(ipc.workbench.read).mockResolvedValue(ok({ pairs: [pair] }));
    vi.mocked(ipc.proposals.draft).mockResolvedValue(
      ok({ kind: "vr-exclude", glob: ".docs-private/" }),
    );
    const preview = vi.mocked(ipc.workbench.previewVrExclude);
    preview.mockResolvedValue({
      ok: false,
      requestId: "r",
      warnings: [],
      error: {
        code: "CONFLICT",
        message: "fixture preview only",
        retryable: false,
      },
    });
    render(<VrCorePage view="pairs" />);
    await screen.findByRole("option", { name: "Alpha" });
    fireEvent.change(screen.getByLabelText("Choose pair"), {
      target: { value: pair.id },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Open offline assistant" }),
    );
    fireEvent.change(screen.getByLabelText("What would you like to do?"), {
      target: { value: "exclude `.docs-private/`" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Suggest draft" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Fill manual exclude field" }),
    );
    const field = screen.getByLabelText("Exclude glob");
    expect(field).toHaveValue(".docs-private/");
    expect(ipc.proposals.draft).toHaveBeenCalledExactlyOnceWith(
      "vr-exclude",
      "exclude `.docs-private/`",
    );
    expect(preview).not.toHaveBeenCalled();
    expect(ipc.workbench.prepareVrExclude).not.toHaveBeenCalled();
    expect(ipc.workbench.applyVrExclude).not.toHaveBeenCalled();
    fireEvent.click(
      screen.getByRole("button", { name: "Preview exclude rule" }),
    );
    await screen.findByRole("alert");
    fireEvent.change(field, { target: { value: "manual/" } });
    fireEvent.change(field, { target: { value: ".docs-private/" } });
    fireEvent.click(
      screen.getByRole("button", { name: "Preview exclude rule" }),
    );
    await screen.findByRole("alert");
    expect(preview.mock.calls).toEqual([
      [pair.id, ".docs-private/"],
      [pair.id, ".docs-private/"],
    ]);
  });

  it("requires scoped review and sends only its confirmation ID to apply", async () => {
    const envelope = { ok: true as const, requestId: "r", warnings: [] };
    const pair = {
      id: "pair-a",
      name: "Alpha",
      privateRoot: "/p",
      gitRoot: "/g",
      profileId: "default",
    };
    const rules = { include: [], exclude: [], preserve: [] };
    const profile = { id: "default", name: "default", version: 1, rules };
    const preview = {
      pairId: pair.id,
      profile,
      proposedRules: { ...rules, exclude: ["cache/"] },
      referencedBy: [{ id: pair.id, name: pair.name }],
      changed: true,
    };
    vi.mocked(ipc.workbench.read).mockResolvedValue({
      ...envelope,
      data: { pairs: [pair] },
    });
    vi.mocked(ipc.workbench.previewVrExclude).mockResolvedValue({
      ...envelope,
      data: preview,
    });
    vi.mocked(ipc.workbench.prepareVrExclude).mockResolvedValue({
      ...envelope,
      data: { preview, confirmationId: "approval-1" },
    });
    vi.mocked(ipc.workbench.applyVrExclude).mockResolvedValue({
      ...envelope,
      data: {
        ...profile,
        id: "derived",
        name: "alpha-local",
        rules: preview.proposedRules,
      },
    });
    render(<VrCorePage view="pairs" />);
    await screen.findByRole("option", { name: "Alpha" });
    fireEvent.change(screen.getByLabelText("Choose pair"), {
      target: { value: pair.id },
    });
    fireEvent.change(screen.getByLabelText("Exclude glob"), {
      target: { value: "cache/" },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Preview exclude rule" }),
    );
    const name = await screen.findByLabelText("New profile name");
    expect(
      screen.getByRole("option", { name: "All Pairs using this profile" }),
    ).toBeDisabled();
    fireEvent.change(name, { target: { value: "alpha-local" } });
    fireEvent.click(
      screen.getByRole("button", { name: "Review selected scope" }),
    );
    const apply = await screen.findByRole("button", {
      name: "Confirm and apply exclusion",
    });
    expect(ipc.workbench.applyVrExclude).not.toHaveBeenCalled();
    expect(ipc.workbench.prepareVrExclude).toHaveBeenCalledWith({
      pairId: pair.id,
      exclude: "cache/",
      scope: "current-pair",
      profileName: "alpha-local",
    });
    fireEvent.change(name, { target: { value: "changed-after-review" } });
    expect(apply).not.toBeInTheDocument();
    expect(ipc.workbench.discardVrExclude).toHaveBeenCalledWith("approval-1");
    fireEvent.change(name, { target: { value: "alpha-local" } });
    fireEvent.click(
      screen.getByRole("button", { name: "Review selected scope" }),
    );
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Confirm and apply exclusion",
      }),
    );
    expect(
      await screen.findByText("Verified in VibeRemote: alpha-local · v1."),
    ).toBeInTheDocument();
    expect(ipc.workbench.applyVrExclude).toHaveBeenCalledExactlyOnceWith(
      "approval-1",
    );
    expect(ipc.vibeRemote.core).not.toHaveBeenCalled();
  });

  it("does not offer apply without a saved plan", async () => {
    const core = vi.mocked(ipc.vibeRemote.core);
    vi.mocked(ipc.workbench.read).mockResolvedValue({
      ok: true,
      requestId: "r",
      warnings: [],
      data: {
        pairs: [
          {
            id: "vr-id",
            name: "x",
            privateRoot: "/p",
            gitRoot: "/g",
            profileId: "default",
          },
        ],
      },
    });
    core.mockImplementation(async (operation) => ({
      ok: true,
      requestId: "r",
      warnings: [],
      data:
        operation === "profile.list"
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
