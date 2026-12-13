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
import {
  defaultWorkspace,
  suggestedName,
} from "../features/workspaces/defaults";

const t = (key: Parameters<typeof translate>[1]) => translate("en", key);
const key = "vibegui:getting-started:v1";
const success = <T,>(data: T) => ({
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
async function selectExisting() {
  const result = await mockIpc.workspaces.list();
  if (!result.ok) throw new Error("fixture");
  render(<App initialEntries={["/getting-started"]} />);
  fireEvent.change(await screen.findByLabelText(t("start.existing")), {
    target: { value: result.data[0].id },
  });
  return result.data[0];
}

it("uses only the offline VC assessment route without provider keys or execution", async () => {
  const analyze = vi
    .spyOn(mockIpc.extensions, "analyzeCommand")
    .mockResolvedValue(
      success({
        summary: "Local estimate only",
        risk: "medium",
        impact: ["Example risk signal"],
        alternatives: [],
        source: "local_heuristic",
        executed: false,
      }),
    );
  const execute = vi.spyOn(mockIpc.tools, "execute");
  render(<App initialEntries={["/extensions"]} />);
  const field = await screen.findByLabelText(
    t("ExtensionsPage.commandToExplain"),
  );
  const button = screen.getByRole("button", {
    name: t("ExtensionsPage.analyzeRisk"),
  });
  expect(button).toBeDisabled();
  expect(screen.queryByLabelText(t("ui.providerKeyringReference"))).toBeNull();
  fireEvent.change(field, { target: { value: "git status" } });
  fireEvent.click(button);
  await screen.findByText("Local estimate only");
  expect(analyze).toHaveBeenCalledExactlyOnceWith("git status");
  expect(execute).not.toHaveBeenCalled();
});

describe("phase three goal guide", () => {
  it("suggests cross-platform defaults without assuming macOS", () => {
    expect(defaultWorkspace("Windows NT").platform).toBe("windows");
    expect(defaultWorkspace("Macintosh").platform).toBe("macos");
    expect(defaultWorkspace("Linux").platform).toBe("linux");
    expect(defaultWorkspace("unknown").platform).toBe("other");
    expect(suggestedName("C:\\Users\\me\\Project\\")).toBe("Project");
    expect(suggestedName("/home/me/project/")).toBe("project");
    expect(defaultWorkspace().followSymlinks).toBe(false);
  });
  it("saves a draft, supports skipping and resumes without automatically registering or scanning", async () => {
    const create = vi.spyOn(mockIpc.workspaces, "create");
    const scan = vi.spyOn(mockIpc.workspaces, "scan");
    render(<App initialEntries={["/getting-started"]} />);
    const path = await screen.findByLabelText(t("ui.approvedAbsolutePath"));
    fireEvent.change(path, { target: { value: "/home/me/my-project" } });
    fireEvent.blur(path);
    expect(screen.getByLabelText(t("name"))).toHaveValue("my-project");
    await waitFor(() =>
      expect(JSON.parse(localStorage.getItem(key)!).path).toBe(
        "/home/me/my-project",
      ),
    );
    expect(screen.getByRole("link", { name: t("start.skip") })).toHaveAttribute(
      "href",
      "/",
    );
    cleanup();
    render(<App initialEntries={["/getting-started"]} />);
    expect(await screen.findByLabelText(t("name"))).toHaveValue("my-project");
    expect(create).not.toHaveBeenCalled();
    expect(scan).not.toHaveBeenCalled();
  });
  it("registers only on confirmation, then separately scans and shows real completed counts", async () => {
    const create = vi.spyOn(mockIpc.workspaces, "create");
    const scan = vi
      .spyOn(mockIpc.workspaces, "scan")
      .mockImplementation(async (id) =>
        success({
          taskId: "scan",
          workspaceRootId: id,
          status: "completed",
          progress: 100,
          discovered: 4,
          indexed: 3,
          skipped: 1,
          warnings: [],
        }),
      );
    render(<App initialEntries={["/getting-started"]} />);
    fireEvent.change(
      await screen.findByLabelText(t("ui.approvedAbsolutePath")),
      { target: { value: "/tmp/phase-three" } },
    );
    fireEvent.change(screen.getByLabelText(t("name")), {
      target: { value: "My folder" },
    });
    const register = screen.getByRole("button", { name: t("start.register") });
    fireEvent.click(register);
    await waitFor(() => expect(register).toBeDisabled());
    const scanButton = await screen.findByRole("button", {
      name: t("start.scan"),
    });
    expect(create).toHaveBeenCalledTimes(1);
    expect(scan).not.toHaveBeenCalled();
    fireEvent.click(scanButton);
    expect(await screen.findByText(t("start.completed"))).toBeInTheDocument();
    expect(
      screen.getByText("Discovered 4 · indexed 3 · skipped 1"),
    ).toBeInTheDocument();
    expect(screen.getByText(t("start.next"))).toBeInTheDocument();
    expect(create.mock.calls[0][0]).toMatchObject({
      name: "My folder",
      path: "/tmp/phase-three",
      scanDepth: 1,
      followSymlinks: false,
    });
  });
  it("does not mistake a running scan for completion or allow repeated scans", async () => {
    const create = vi.spyOn(mockIpc.workspaces, "create");
    await selectExisting();
    fireEvent.click(screen.getByRole("button", { name: t("start.scan") }));
    expect(await screen.findByText(t("start.running"))).toBeInTheDocument();
    expect(screen.queryByText(t("start.next"))).not.toBeInTheDocument();
    expect(
      await screen.findByRole("button", { name: t("start.scan") }),
    ).toBeDisabled();
    expect(create).not.toHaveBeenCalled();
  });
  it("retains registration after scan failure and clears old results when switching folders", async () => {
    vi.spyOn(mockIpc.workspaces, "scan").mockResolvedValue({
      ok: false,
      warnings: [],
      error: {
        code: "PATH_INVALID",
        message: "Folder unavailable",
        retryable: false,
      },
      requestId: "test",
    });
    await selectExisting();
    fireEvent.click(screen.getByRole("button", { name: t("start.scan") }));
    expect(await screen.findByText(t("start.scanFailed"))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("start.scan") })).toBeEnabled();
    fireEvent.change(screen.getByLabelText(t("start.existing")), {
      target: { value: "" },
    });
    expect(screen.queryByText(t("start.scanFailed"))).not.toBeInTheDocument();
  });
  it("does not silently restore a deleted folder or treat load failure as deletion", async () => {
    localStorage.setItem(
      key,
      JSON.stringify({
        goal: "manage",
        rootId: "deleted",
        path: "/tmp/draft",
        name: "Draft",
      }),
    );
    render(<App initialEntries={["/getting-started"]} />);
    expect(await screen.findByText(t("start.missing"))).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: t("start.scan") }),
    ).not.toBeInTheDocument();
    cleanup();
    vi.spyOn(mockIpc.workspaces, "list").mockResolvedValue({
      ok: false,
      warnings: [],
      error: { code: "PATH_INVALID", message: "Unavailable", retryable: false },
      requestId: "test",
    });
    render(<App initialEntries={["/getting-started"]} />);
    await screen.findByText("PATH_INVALID");
    expect(screen.queryByText(t("start.missing"))).not.toBeInTheDocument();
    expect(JSON.parse(localStorage.getItem(key)!).rootId).toBe("deleted");
  });
  it("explains task-specific dependencies and capability limits, without running detection or installing tools", async () => {
    render(<App initialEntries={["/getting-started"]} />);
    fireEvent.click(
      await screen.findByRole("radio", { name: t("start.snapshot") }),
    );
    const snapshot = screen.getByRole("region", { name: t("start.snapshot") });
    expect(
      within(snapshot).getByRole("heading", {
        name: `${t("start.dependencies")}: vv`,
      }),
    ).toBeInTheDocument();
    expect(
      within(snapshot).getByText(t("start.snapshotScope")),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole("radio", { name: t("start.sync") }));
    const sync = screen.getByRole("region", { name: t("start.sync") });
    expect(within(sync).getByText(t("start.syncScope"))).toBeInTheDocument();
    expect(
      within(sync).queryByText(t("start.toolReady")),
    ).not.toBeInTheDocument();
    expect(
      within(sync).getByRole("link", { name: t("start.continue") }),
    ).toHaveAttribute("href", "/sync");
  });
});
