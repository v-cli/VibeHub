import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { mockIpc, resetMockIpc } from "../lib/ipc/mock";
import { useUiStore } from "../store/uiStore";
import { translate } from "../lib/i18n/messages";

const t = (key: Parameters<typeof translate>[1]) => translate("en", key);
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
    theme: "light",
    locale: "en",
    sidebarCollapsed: false,
    taskFilter: "all",
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("phase one UX with VR core", () => {
  it("routes the dashboard shortcut to VR without a legacy sync plan", async () => {
    vi.spyOn(mockIpc.pairs, "list").mockResolvedValue({
      ok: true,
      data: [],
      warnings: [],
      requestId: "test",
    });
    const oldPlan = vi.spyOn(mockIpc.pairs, "createPlan");
    render(<App initialEntries={["/dashboard"]} />);
    const section = await screen.findByRole("region", { name: t("ui.pair") });
    expect(
      await within(section).findByText(t("ux.notConfigured")),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole("link", { name: /Sync preview/ }));
    expect(
      await screen.findByRole("heading", {
        level: 1,
        name: "VibeRemote · Sync",
      }),
    ).toBeInTheDocument();
    expect(oldPlan).not.toHaveBeenCalled();
  });

  it("keeps quick actions and local retry when projects fail", async () => {
    const list = vi.spyOn(mockIpc.projects, "list").mockResolvedValue({
      ok: false,
      error: { code: "IO_ERROR", message: "unavailable", retryable: true },
      warnings: [],
      requestId: "ux",
    });
    render(<App initialEntries={["/dashboard"]} />);
    const section = await screen.findByRole("region", { name: t("project") });
    expect(await within(section).findByText("IO_ERROR")).toBeInTheDocument();
    expect(
      screen.getByRole("link", { name: /Sync preview/ }),
    ).toBeInTheDocument();
    const calls = list.mock.calls.length;
    fireEvent.click(within(section).getByRole("button", { name: t("retry") }));
    await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(calls));
  });

  it.each(["AUTH_REQUIRED", "SECURITY_BLOCKED", "IO_ERROR"] as const)(
    "preserves %s and provides the matching next step",
    async (code) => {
      vi.spyOn(mockIpc.tools, "refresh").mockResolvedValue({
        ok: false,
        error: { code, message: "failed", retryable: false },
        warnings: [],
        requestId: "ux",
      });
      render(<App initialEntries={["/tools"]} />);
      const button = await screen.findByRole("button", {
        name: t("ToolsPage.refreshDetection"),
      });
      await waitFor(() => expect(button).toBeEnabled());
      fireEvent.click(button);
      expect(
        await screen.findByText(code, { selector: "code" }),
      ).toBeInTheDocument();
      if (code === "AUTH_REQUIRED")
        expect(
          screen.getByRole("link", { name: t("ux.checkIdentity") }),
        ).toBeInTheDocument();
      if (code === "SECURITY_BLOCKED")
        expect(
          screen.getByRole("link", { name: t("ux.checkSecurity") }),
        ).toBeInTheDocument();
    },
  );

  it("detects only GitHub CLI", async () => {
    const refresh = vi.spyOn(mockIpc.tools, "refresh");
    render(<App initialEntries={["/tools"]} />);
    const button = await screen.findByRole("button", {
      name: t("ToolsPage.refreshDetection"),
    });
    await waitFor(() => expect(button).toBeEnabled());
    fireEvent.click(button);
    expect(
      await screen.findByText(t("ux.detectionComplete")),
    ).toBeInTheDocument();
    expect(refresh).toHaveBeenCalledExactlyOnceWith("gh");
  });

  it("blocks apply when a saved plan has not been reviewed", async () => {
    sessionStorage.setItem("vibegui:selected-pair", "deleted");
    const oldPlan = vi.spyOn(mockIpc.pairs, "createPlan");
    const core = vi
      .spyOn(mockIpc.vibeRemote, "core")
      .mockImplementation(async (op) =>
        success(
          op === "pair.list"
            ? { pairs: [] }
            : op === "sync.plans"
              ? { plans: [] }
              : { profiles: [] },
        ),
      );
    render(<App initialEntries={["/sync-preview"]} />);
    expect(
      await screen.findByRole("heading", { name: "VibeRemote · Sync" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Save and review plan" }),
    ).toBeDisabled();
    expect(
      screen.queryByRole("button", { name: "Confirm and apply reviewed plan" }),
    ).not.toBeInTheDocument();
    expect(core.mock.calls.every(([op]) => op !== "sync.apply")).toBe(true);
    expect(oldPlan).not.toHaveBeenCalled();
  });

  it("gives collapsed navigation independent names and focus tooltip content", async () => {
    useUiStore.setState({ sidebarCollapsed: true });
    render(<App initialEntries={["/dashboard"]} />);
    const nav = await screen.findByRole("navigation");
    const link = within(nav).getByRole("link", { name: t("localSync") });
    expect(link).toHaveAttribute("aria-label", t("localSync"));
    expect(link).toHaveAttribute("data-tooltip", t("localSync"));
    link.focus();
    expect(link).toHaveFocus();
  });
});
