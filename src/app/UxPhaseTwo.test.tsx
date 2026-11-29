import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { mockIpc, resetMockIpc } from "../lib/ipc/mock";
import { useUiStore } from "../store/uiStore";

const vrPair = {
  id: "vr-pair",
  name: "VR relationship",
  privateRoot: "/private",
  gitRoot: "/git",
  profileId: "default",
};
const success = (data: unknown) => ({
  ok: true as const,
  data,
  warnings: [],
  requestId: "test",
});

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  resetMockIpc();
  useUiStore.setState({
    locale: "en",
    theme: "light",
    sidebarCollapsed: false,
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function vrFixture() {
  return vi
    .spyOn(mockIpc.vibeRemote, "core")
    .mockImplementation(async (operation) =>
      success(
        operation === "pair.list"
          ? { pairs: [vrPair] }
          : operation === "profile.list"
            ? { profiles: [{ id: "default", name: "Default", version: 1 }] }
            : operation === "sync.plan"
              ? { plan: { id: "saved-plan" } }
              : operation === "sync.plans"
                ? {
                    plans: [
                      {
                        id: "saved-plan",
                        pairId: vrPair.id,
                        pairName: vrPair.name,
                        direction: "bidirectional",
                        createdAt: "2026-01-01",
                      },
                    ],
                  }
                : operation === "sync.show"
                  ? { plan: { id: "saved-plan", changes: [] } }
                  : {},
      ),
    );
}

describe("VR Protocol 2 sync routes", () => {
  it("loads VR pairs independently of a persisted legacy GUI selection", async () => {
    sessionStorage.setItem("vibegui:selected-pair", "legacy-id");
    const core = vrFixture();
    render(<App initialEntries={["/sync"]} />);
    expect(
      await screen.findByRole("heading", { name: "VibeRemote · Sync" }),
    ).toBeInTheDocument();
    await screen.findByRole("option", { name: vrPair.name });
    expect(screen.getByRole("combobox", { name: "Choose pair" })).toHaveValue(
      "",
    );
    expect(core).not.toHaveBeenCalledWith(
      "sync.plan",
      "legacy-id",
      expect.anything(),
      expect.anything(),
    );
  });

  it("never plans from an untrusted legacy pairId URL on the preview route", async () => {
    const core = vrFixture();
    render(<App initialEntries={["/sync-preview?pairId=legacy-id"]} />);
    await screen.findByRole("option", { name: vrPair.name });
    expect(
      screen.getByRole("button", { name: "Save and review plan" }),
    ).toBeDisabled();
    expect(
      core.mock.calls.every(([operation]) => operation !== "sync.plan"),
    ).toBe(true);
  });

  it("reviews the saved VR plan only after explicit selection; does not call legacy plan APIs", async () => {
    const core = vrFixture();
    const legacy = vi.spyOn(mockIpc.pairs, "createPlan");
    render(<App initialEntries={["/advanced-sync"]} />);
    await screen.findByRole("option", { name: vrPair.name });
    fireEvent.change(screen.getByRole("combobox", { name: "Choose pair" }), {
      target: { value: vrPair.id },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Direction" }), {
      target: { value: "private-to-git" },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Save and review plan" }),
    );
    await waitFor(() =>
      expect(core).toHaveBeenCalledWith(
        "sync.plan",
        vrPair.id,
        "private-to-git",
        undefined,
      ),
    );
    expect(
      await screen.findByRole("button", {
        name: "Confirm and apply reviewed plan",
      }),
    ).toBeInTheDocument();
    expect(legacy).not.toHaveBeenCalled();
  });

  it("applies only after review, confirmation and a matching saved plan", async () => {
    const core = vrFixture();
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    render(<App initialEntries={["/advanced-sync"]} />);
    await screen.findByRole("option", { name: vrPair.name });
    fireEvent.change(screen.getByRole("combobox", { name: "Choose pair" }), {
      target: { value: vrPair.id },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Save and review plan" }),
    );
    const apply = await screen.findByRole("button", {
      name: "Confirm and apply reviewed plan",
    });
    await waitFor(() => expect(apply).toBeEnabled());
    fireEvent.click(apply);
    await waitFor(() =>
      expect(core).toHaveBeenCalledWith("sync.apply", "saved-plan", undefined, {
        confirm: true,
      }),
    );
    expect(confirm).toHaveBeenCalledOnce();
  });

  it("refuses to apply a saved plan that changed between review and confirmation", async () => {
    const core = vrFixture();
    let shows = 0;
    core.mockImplementation(async (operation) =>
      success(
        operation === "pair.list"
          ? { pairs: [vrPair] }
          : operation === "profile.list"
            ? { profiles: [] }
            : operation === "sync.plans"
              ? { plans: [] }
              : operation === "sync.plan"
                ? { plan: { id: "saved-plan" } }
                : operation === "sync.show"
                  ? {
                      plan: {
                        id: "saved-plan",
                        changes: shows++ ? ["changed"] : [],
                      },
                    }
                  : {},
      ),
    );
    const confirm = vi.spyOn(window, "confirm");
    render(<App initialEntries={["/advanced-sync"]} />);
    await screen.findByRole("option", { name: vrPair.name });
    fireEvent.change(screen.getByRole("combobox", { name: "Choose pair" }), {
      target: { value: vrPair.id },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Save and review plan" }),
    );
    const apply = await screen.findByRole("button", {
      name: "Confirm and apply reviewed plan",
    });
    await waitFor(() => expect(apply).toBeEnabled());
    fireEvent.click(apply);
    await screen.findByText(/Saved plan changed since review/);
    expect(core.mock.calls.some(([op]) => op === "sync.apply")).toBe(false);
    expect(confirm).not.toHaveBeenCalled();
  });
});
