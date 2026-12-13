import { supportedLocales, translate } from "../lib/i18n/messages";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import { App } from "./App";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
import { mockIpc, resetMockIpc } from "../lib/ipc/mock";
import { useUiStore } from "../store/uiStore";

beforeEach(() => {
  localStorage.clear();
  resetMockIpc();
  useUiStore.setState({
    theme: "system",
    locale: "en",
    sidebarCollapsed: false,
    taskFilter: "all",
  });
  vi.mocked(openFolderDialog).mockResolvedValue(null);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("application routes", () => {
  it.each([
    ["/dashboard", "Dashboard"],
    ["/workspaces", "Workspaces"],
    ["/projects", "Projects"],
    ["/pairs", "VibeRemote · Pairs"],
    ["/sync", "VibeRemote · Sync"],
    ["/sync-preview", "VibeRemote · Sync"],
    ["/advanced-sync", "VibeRemote · Sync"],
    ["/automation", "Automation"],
    ["/snapshots", "Snapshots"],
    ["/git", "VibeRemote · Git"],
    ["/tools", "CLI Tools"],
    ["/extensions", "VC / VS & Extensions"],
    ["/tasks", "Tasks & Audit"],
    ["/settings", "Settings"],
  ])("renders %s directly", async (path, heading) => {
    render(<App initialEntries={[path]} />);
    const title = await screen.findByRole("heading", {
      level: 1,
      name: heading,
    });
    expect(title).toBeInTheDocument();
    expect(title.closest(".page")).toHaveClass(
      path === "/tools" ? "page-compact" : "page-comfortable",
    );
  });

  it.each(["/", "/relay"])(
    "opens the independent Relay workbench at %s",
    async (path) => {
      const workspaces = vi.spyOn(mockIpc.workspaces, "list");
      render(<App initialEntries={[path]} />);
      const title = await screen.findByRole("heading", {
        level: 1,
        name: "Handoff desk",
      });
      expect(title.closest("main")).toHaveClass("relay-content");
      expect(
        screen.queryByRole("navigation", { name: "Main navigation" }),
      ).not.toBeInTheDocument();
      expect(document.querySelector(".app-shell, .sidebar")).toBeNull();
      expect(workspaces).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole("button", { name: "Journal" }));
      expect(
        screen.getByRole("heading", { level: 1, name: "Journal" }),
      ).toBeVisible();
      fireEvent.click(screen.getByRole("link", { name: "Settings" }));
      expect(
        await screen.findByRole("heading", { level: 1, name: "Settings" }),
      ).toBeVisible();
      fireEvent.click(screen.getByRole("link", { name: "Relay" }));
      expect(
        await screen.findByRole("heading", { level: 1, name: "Handoff desk" }),
      ).toBeVisible();
      expect(document.querySelector(".sidebar")).toBeNull();
    },
  );

  it("keeps CLI detection in the title row without the GitHub dependency panel", async () => {
    render(<App initialEntries={["/tools"]} />);

    expect(
      await screen.findByRole("button", { name: "Detect GitHub CLI again" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("GitHub authentication dependency"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByText("Official GitHub CLI detection"),
    ).not.toBeInTheDocument();
  });

  it("keeps snapshot backup out of Git & Remotes and places it with Snapshots", async () => {
    render(<App initialEntries={["/git"]} />);
    expect(
      await screen.findByRole("heading", {
        level: 1,
        name: "VibeRemote · Git",
      }),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("Snapshot Remote / VibeRemote"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByText("Remote snapshot backup"),
    ).not.toBeInTheDocument();
    cleanup();

    render(<App initialEntries={["/snapshots"]} />);
    expect(
      await screen.findByRole("heading", {
        level: 2,
        name: "Remote snapshot backup",
      }),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/does not manage the Git Workspace origin/),
    ).toBeInTheDocument();
  });

  it("uses the VR pair and Git pages without legacy write controls", async () => {
    const { unmount } = render(<App initialEntries={["/pairs"]} />);
    expect(
      await screen.findByRole("heading", { name: "VibeRemote · Pairs" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Add via VR" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "+ Create pair" }),
    ).not.toBeInTheDocument();
    unmount();
    render(<App initialEntries={["/git"]} />);
    expect(
      await screen.findByRole("heading", { name: "VibeRemote · Git" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Pending Git operations" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("combobox", { name: "Quick switch GitHub account" }),
    ).not.toBeInTheDocument();
  });

  it("offers explicit VR paths instead of a legacy project dropdown", async () => {
    render(<App initialEntries={["/pairs"]} />);
    expect(await screen.findByLabelText("Private path")).toBeInTheDocument();
    expect(screen.getByLabelText("Git worktree root")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "+ Create pair" }),
    ).not.toBeInTheDocument();
  });

  it("never scans legacy workspaces while loading VR pairs", async () => {
    const scan = vi.spyOn(mockIpc.workspaces, "scan");
    render(<App initialEntries={["/pairs"]} />);
    expect(
      await screen.findByRole("heading", { name: "VibeRemote · Pairs" }),
    ).toBeInTheDocument();
    expect(scan).not.toHaveBeenCalled();
  });

  it("does not silently reclassify legacy workspaces from the VR pair page", async () => {
    const update = vi.spyOn(mockIpc.workspaces, "update");
    render(<App initialEntries={["/pairs"]} />);
    expect(
      await screen.findByRole("heading", { name: "VibeRemote · Pairs" }),
    ).toBeInTheDocument();
    expect(update).not.toHaveBeenCalled();
  });

  it("requires explicit VR pair selection before creating a saved plan", async () => {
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
  });

  it("shows sync recovery warnings without offering destructive recovery actions", async () => {
    const result = await mockIpc.syncRecovery.list();
    if (!result.ok) throw new Error("Expected successful fixture");
    vi.spyOn(mockIpc.syncRecovery, "list").mockResolvedValue({
      ...result,
      data: [
        {
          pairId: "pair-recovery",
          projectId: "project-recovery",
          state: "review_required",
          pendingRecords: 2,
          recordIds: [".vibegui-sync-fixture"],
        },
      ],
    });
    render(<App initialEntries={["/dashboard"]} />);
    expect(
      await screen.findByRole("heading", {
        name: "Sync recovery requires review",
      }),
    ).toBeInTheDocument();
    expect(screen.getByText(/Records requiring review: 2/)).toBeInTheDocument();
    expect(
      screen.queryByRole("button", {
        name: /automatic recovery|delete backup/,
      }),
    ).not.toBeInTheDocument();
  });

  it("runs read-only recovery review and labels results without clearing warnings", async () => {
    const fixture = await mockIpc.syncRecovery.list();
    if (!fixture.ok) throw new Error("Expected fixture");
    vi.spyOn(mockIpc.syncRecovery, "list").mockResolvedValue({
      ...fixture,
      data: [
        {
          pairId: "pair-review",
          projectId: "project-review",
          state: "review_required",
          pendingRecords: 1,
          recordIds: [".vibegui-sync-test"],
        },
      ],
    });
    const review = vi.spyOn(mockIpc.syncRecovery, "review").mockResolvedValue({
      ...fixture,
      data: {
        manifestState: "diverged",
        entries: [
          {
            relativePath: "src/file.ts",
            state: "original_matches",
            backupMatchesOriginal: true,
          },
        ],
      },
    });
    render(<App initialEntries={["/dashboard"]} />);
    const select = await screen.findByRole("combobox", {
      name: "Recovery record",
    });
    fireEvent.change(select, {
      target: {
        value: JSON.stringify([
          "pair-review",
          "project-review",
          ".vibegui-sync-test",
        ]),
      },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Start read-only review" }),
    );
    expect(
      await screen.findByText(/src\/file.ts: Original content matches/),
    ).toBeInTheDocument();
    expect(review).toHaveBeenCalledWith(
      expect.objectContaining({
        pairId: "pair-review",
        recordId: ".vibegui-sync-test",
        requestId: expect.any(String),
      }),
    );
    expect(
      screen.getByRole("heading", { name: "Sync recovery requires review" }),
    ).toBeInTheDocument();
    expect(screen.getByText(/not Manifest recovery/)).toBeInTheDocument();
    expect(
      screen.getByText("Database Manifest has diverged"),
    ).toBeInTheDocument();
  });

  it("keeps recovery review busy until cancellation actually stops the worker", async () => {
    const fixture = await mockIpc.syncRecovery.list();
    if (!fixture.ok) throw new Error("Expected fixture");
    vi.spyOn(mockIpc.syncRecovery, "list").mockResolvedValue({
      ...fixture,
      data: [
        {
          pairId: "pair",
          projectId: "project",
          state: "review_required",
          pendingRecords: 1,
          recordIds: [".vibegui-sync-test"],
        },
      ],
    });
    let rejectReview: (reason: Error) => void = () => {};
    vi.spyOn(mockIpc.syncRecovery, "review").mockImplementation(
      () =>
        new Promise((_resolve, reject) => {
          rejectReview = reject;
        }),
    );
    vi.spyOn(mockIpc.syncRecovery, "cancel").mockResolvedValue({
      ...fixture,
      data: true,
    });
    render(<App initialEntries={["/dashboard"]} />);
    fireEvent.change(
      await screen.findByRole("combobox", { name: "Recovery record" }),
      {
        target: {
          value: JSON.stringify(["pair", "project", ".vibegui-sync-test"]),
        },
      },
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Start read-only review" }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Cancel review" }),
    );
    expect(
      await screen.findByText(
        "Cancellation requested; waiting for the worker to stop.",
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Start read-only review" }),
    ).toBeDisabled();
    rejectReview(new Error("cancelled"));
    expect(
      await screen.findByText(
        "Review was cancelled or could not safely complete; no files were changed.",
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Start read-only review" }),
    ).toBeEnabled();
    expect(
      screen.queryByRole("heading", { name: /Review results/ }),
    ).not.toBeInTheDocument();
  });

  it("does not call unregistered snapshot IPC while bootstrapping the dashboard", async () => {
    const snapshots = vi.spyOn(mockIpc.snapshots, "list");
    render(<App initialEntries={["/dashboard"]} />);
    expect(
      await screen.findByRole("heading", { level: 1, name: "Dashboard" }),
    ).toBeInTheDocument();
    expect(snapshots).not.toHaveBeenCalled();
  });

  it("defaults to Version & Delivery when workspaces and projects are configured", async () => {
    render(<App initialEntries={["/dashboard"]} />);
    const resources = await screen.findByRole("button", { name: "Resources" });
    const delivery = screen.getByRole("button", { name: "Version & Delivery" });
    const toolsGroup = screen.getByRole("button", {
      name: "Tools & Automation",
    });

    expect(screen.queryByText("Local control plane")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Overview" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "System" }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Dashboard" })).toHaveAttribute(
      "href",
      "/dashboard",
    );
    expect(screen.getByRole("link", { name: "Settings" })).toHaveAttribute(
      "href",
      "/settings",
    );

    await waitFor(() =>
      expect(delivery).toHaveAttribute("aria-expanded", "true"),
    );
    expect(resources).toHaveAttribute("aria-expanded", "false");
    expect(toolsGroup).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toolsGroup);
    expect(delivery).toHaveAttribute("aria-expanded", "false");
    expect(toolsGroup).toHaveAttribute("aria-expanded", "true");

    const toolsLink = screen
      .getAllByRole("link", { name: "CLI Tools" })
      .find((link) => link.classList.contains("nav-item"));
    expect(toolsLink).toBeDefined();
    toolsLink!.focus();
    expect(toolsLink).toHaveFocus();
    expect(toolsLink).toHaveAttribute("href", "/tools");
  });

  it("defaults to Resources only when workspaces and projects are both empty", async () => {
    vi.spyOn(mockIpc.workspaces, "list").mockResolvedValue({
      ok: true,
      data: [],
      warnings: [],
      requestId: "empty-workspaces",
    });
    vi.spyOn(mockIpc.projects, "list").mockImplementation(async (query) => ({
      ok: true,
      data: {
        items: [],
        page: query.page,
        pageSize: query.pageSize,
        total: 0,
      },
      warnings: [],
      requestId: "empty-projects",
    }));

    render(<App initialEntries={["/dashboard"]} />);

    const resources = await screen.findByRole("button", { name: "Resources" });
    const delivery = screen.getByRole("button", { name: "Version & Delivery" });
    await waitFor(() =>
      expect(resources).toHaveAttribute("aria-expanded", "true"),
    );
    expect(delivery).toHaveAttribute("aria-expanded", "false");
  });
});

describe("workspaces and projects", () => {
  it("keeps the workspace name field focused while editing", async () => {
    render(<App initialEntries={["/workspaces"]} />);
    fireEvent.click(
      (
        await screen.findAllByRole("button", {
          name: translate("en", "PairsPage.edit"),
        })
      )[0],
    );

    const name = screen.getByLabelText(translate("en", "name"));
    name.focus();
    fireEvent.change(name, { target: { value: "Renamed Workspace" } });

    expect(name).toHaveValue("Renamed Workspace");
    expect(name).toHaveFocus();
  });

  it("filters workspaces by every supported workspace type", async () => {
    render(<App initialEntries={["/workspaces"]} />);

    const filter = await screen.findByLabelText(
      translate("en", "ui.workspaceTypeFilter"),
    );
    await screen.findByText("Private DevOps");
    expect(filter).toHaveValue("all");
    expect(document.querySelectorAll(".workspace-card")).toHaveLength(4);

    fireEvent.change(filter, { target: { value: "git" } });
    expect(document.querySelectorAll(".workspace-card")).toHaveLength(2);
    expect(screen.getByText("GitOps · llm")).toBeInTheDocument();
    expect(screen.queryByText("Private DevOps")).not.toBeInTheDocument();

    fireEvent.change(filter, { target: { value: "snapshot" } });
    expect(document.querySelectorAll(".workspace-card")).toHaveLength(1);
    expect(screen.getByText("VibeVersion Archive")).toBeInTheDocument();

    fireEvent.change(filter, { target: { value: "archive" } });
    expect(document.querySelectorAll(".workspace-card")).toHaveLength(0);
    expect(screen.getByText("No matching workspaces")).toBeInTheDocument();
  });

  it("defaults new workspace scans to depth 1 and browses for a root folder", async () => {
    vi.mocked(openFolderDialog).mockResolvedValue(
      "/Users/demo/Documents/NewWorkspace",
    );
    render(<App initialEntries={["/workspaces"]} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /Add workspace/ }),
    );

    expect(screen.getByLabelText(translate("en", "ui.scanDepth"))).toHaveValue(
      1,
    );
    fireEvent.click(
      screen.getByRole("button", { name: translate("en", "ui.browse") }),
    );

    await waitFor(() =>
      expect(
        screen.getByLabelText(translate("en", "ui.approvedAbsolutePath")),
      ).toHaveValue("/Users/demo/Documents/NewWorkspace"),
    );
    expect(openFolderDialog).toHaveBeenCalledWith(
      expect.objectContaining({ directory: true, multiple: false }),
    );
  });

  it("shows a practical project page size instead of truncating the list to three", async () => {
    render(<App initialEntries={["/projects"]} />);
    await screen.findByText(/_DevOps_\/v-cli\/VibeHub/);
    expect(document.querySelector(".project-summary")?.textContent).toContain(
      "Showing 2 of 2 results",
    );
    expect(document.querySelectorAll(".project-row")).toHaveLength(2);
    expect(
      screen.getByLabelText(translate("en", "ui.projectView")),
    ).toHaveValue("all");
    expect(
      screen.getByLabelText(translate("en", "ui.projectsPerPage")),
    ).toHaveValue("25");
    expect(screen.getByLabelText("Project sort")).toHaveValue("name_asc");
    expect(screen.queryByLabelText("Status filter")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Label filter")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Project kind")).not.toBeInTheDocument();

    fireEvent.change(screen.getByLabelText(translate("en", "ui.projectView")), {
      target: { value: "historical" },
    });
    await waitFor(() =>
      expect(document.querySelectorAll(".project-row")).toHaveLength(1),
    );
  });

  it("shows hidden projects and restores them from the Project view dropdown", async () => {
    const hide = vi.spyOn(mockIpc.projects, "hide");
    const restore = vi.spyOn(mockIpc.projects, "restore");
    vi.spyOn(window, "confirm").mockReturnValue(true);
    render(<App initialEntries={["/projects"]} />);
    await screen.findByText(/_DevOps_\/v-cli\/VibeHub/);

    fireEvent.click(
      screen.getAllByRole("button", { name: translate("en", "ui.hide") })[0],
    );
    await waitFor(() => expect(hide).toHaveBeenCalledTimes(1));

    fireEvent.change(screen.getByLabelText(translate("en", "ui.projectView")), {
      target: { value: "hidden" },
    });
    expect(
      await screen.findByRole("button", {
        name: translate("en", "ui.restore"),
      }),
    ).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole("button", { name: translate("en", "ui.restore") }),
    );
    await waitFor(() => expect(restore).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(
        screen.queryByRole("button", {
          name: translate("en", "ui.restore"),
        }),
      ).not.toBeInTheDocument(),
    );
  });

  it("shows initialization actions only for the project's Workspace type", async () => {
    render(<App initialEntries={["/projects"]} />);
    await screen.findByText(/_DevOps_\/v-cli\/VibeHub/);

    fireEvent.click(
      screen.getAllByRole("button", {
        name: translate("en", "PairsPage.edit"),
      })[0],
    );
    expect(
      screen.queryByRole("button", { name: /^(Init|Repair) Git$/ }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", {
        name: translate("en", "ui.initVibeVersion"),
      }),
    ).toBeDisabled();

    fireEvent.click(
      screen.getByRole("button", { name: translate("en", "ui.close") }),
    );
    fireEvent.click(
      screen.getAllByRole("button", {
        name: translate("en", "PairsPage.edit"),
      })[1],
    );
    expect(
      screen.getByRole("button", { name: translate("en", "ui.repairGit") }),
    ).toBeEnabled();
    expect(
      screen.queryByRole("button", {
        name: translate("en", "ui.initVibeVersion"),
      }),
    ).not.toBeInTheDocument();
  });

  it("sorts projects by name by default and supports modification ordering", async () => {
    const list = vi.spyOn(mockIpc.projects, "list");
    render(<App initialEntries={["/projects"]} />);
    await screen.findByText(/_DevOps_\/v-cli\/VibeHub/);

    expect(list).toHaveBeenLastCalledWith(
      expect.objectContaining({ sort: "name", descending: false }),
    );

    fireEvent.change(screen.getByLabelText("Project sort"), {
      target: { value: "modified_desc" },
    });
    await waitFor(() =>
      expect(list).toHaveBeenLastCalledWith(
        expect.objectContaining({
          sort: "last_modified",
          descending: true,
        }),
      ),
    );
  });

  it("force refreshes all enabled workspaces from the Projects page", async () => {
    const scan = vi.spyOn(mockIpc.workspaces, "scan");
    const list = vi.spyOn(mockIpc.projects, "list");
    render(<App initialEntries={["/projects"]} />);
    await screen.findByText(/_DevOps_\/v-cli\/VibeHub/);

    fireEvent.click(screen.getByRole("button", { name: /↻ Refresh/ }));

    expect(
      await screen.findByText(translate("en", "ui.refreshCompleted")),
    ).toBeInTheDocument();
    expect(scan).toHaveBeenCalledTimes(3);
    expect(scan).not.toHaveBeenCalledWith("ws-archive");
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  });

  it("refreshes the project list after rescanning an edited workspace path", async () => {
    const originalList = mockIpc.projects.list;
    let listCalls = 0;
    vi.spyOn(mockIpc.projects, "list").mockImplementation(async (query) => {
      listCalls += 1;
      const result = await originalList(query);
      if (!result.ok || listCalls === 1) return result;
      return {
        ...result,
        data: {
          ...result.data,
          items: result.data.items.map((project) =>
            project.workspaceRootId === "ws-private"
              ? {
                  ...project,
                  path: project.path.replace("_DevOps_", "_DevOps_moved_"),
                }
              : project,
          ),
        },
      };
    });

    render(<App initialEntries={["/projects"]} />);
    expect(
      await screen.findByText(/_DevOps_\/v-cli\/VibeHub/),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole("link", { name: /Workspaces/ }));
    await screen.findByRole("heading", { level: 1, name: "Workspaces" });
    fireEvent.click(
      screen.getAllByRole("button", {
        name: translate("en", "PairsPage.edit"),
      })[0],
    );
    fireEvent.change(
      screen.getByLabelText(translate("en", "ui.approvedAbsolutePath")),
      {
        target: { value: "/Users/demo/Documents/_DevOps_moved_" },
      },
    );
    fireEvent.click(
      screen.getByRole("button", {
        name: translate("en", "ux.saveConfiguration"),
      }),
    );
    await waitFor(() =>
      expect(
        screen.queryByRole("heading", {
          name: translate("en", "ui.editWorkspaceRoot"),
        }),
      ).not.toBeInTheDocument(),
    );

    fireEvent.click(
      screen.getAllByRole("button", {
        name: translate("en", "TasksPage.scan"),
      })[0],
    );
    await screen.findByText(translate("en", "ui.discovered"));
    fireEvent.click(screen.getByRole("link", { name: /Projects/ }));

    expect(
      await screen.findByText(/_DevOps_moved_\/v-cli\/VibeHub/),
    ).toBeInTheDocument();
    expect(listCalls).toBe(2);
  });
});

describe("snapshots", () => {
  it("filters snapshots and opens snapshot metadata without diff UI", async () => {
    render(<App initialEntries={["/snapshots"]} />);
    expect(
      screen.queryByText("Select a snapshot to inspect details and diff."),
    ).not.toBeInTheDocument();
    const snapshot = await screen.findByRole("button", {
      name: /snap-release ｜ Before public sync/,
    });
    expect(snapshot).toBeInTheDocument();
    fireEvent.click(snapshot);
    expect(
      await screen.findByText("VibeVersion Archive · external"),
    ).toBeInTheDocument();
    expect(screen.queryByText("File diff")).not.toBeInTheDocument();
    expect(screen.queryByText("Binary metadata")).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", {
        name: translate("en", "ui.runRestoreDryRun"),
      }),
    ).toBeInTheDocument();
  });

  it("requires a dry-run bound confirmation token before restore", async () => {
    render(<App initialEntries={["/snapshots"]} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /Before public sync/ }),
    );
    fireEvent.click(
      await screen.findByRole("button", {
        name: translate("en", "ui.runRestoreDryRun"),
      }),
    );
    const restore = await screen.findByRole("button", {
      name: translate("en", "ui.restoreBoundPlan"),
    });
    expect(restore).toBeDisabled();
    expect(screen.getByText(/--dry-run/)).toBeInTheDocument();
    expect(screen.getByText("<REDACTED_SENSITIVE_FILE>")).toBeInTheDocument();
    fireEvent.change(
      screen.getByLabelText(translate("en", "ui.restoreConfirmationToken")),
      {
        target: { value: "RESTORE snap-release" },
      },
    );
    expect(restore).toBeEnabled();
    fireEvent.click(restore);
    expect(await screen.findByText(/succeeded · verified/)).toBeInTheDocument();
    expect(screen.getByText(/<REDACTED_PATH>/)).toBeInTheDocument();
  });

  it("previews controlled hook files and commands without shell input", async () => {
    render(<App initialEntries={["/snapshots"]} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /Before public sync/ }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Preview disable" }),
    );
    expect(
      await screen.findByText(translate("en", "ui.exactFileAndCommandPreview")),
    ).toBeInTheDocument();
    expect(
      screen.getByText("vv hook disable --id snapshot-hooks"),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("textbox", { name: /shell/i }),
    ).not.toBeInTheDocument();
  });
});

describe("CLI tools", () => {
  it("shows healthy, missing, and incompatible states with stable codes", async () => {
    render(<App initialEntries={["/tools"]} />);
    expect((await screen.findAllByText("Healthy")).length).toBeGreaterThan(0);
    expect(screen.getByText("Missing")).toBeInTheDocument();
    expect(screen.getByText("Incompatible")).toBeInTheDocument();
    expect(screen.getByText("DEPENDENCY_MISSING")).toBeInTheDocument();
    expect(screen.getByText("PROTOCOL_MISMATCH")).toBeInTheDocument();
  });

  it("shows a tool-level error state with text, icon, and stable code", async () => {
    vi.spyOn(mockIpc.tools, "list").mockResolvedValue({
      ok: true,
      data: [
        {
          id: "vr",
          name: "VibeRemote",
          path: "<VIBE_HOME>/bin/vr",
          version: null,
          protocolVersion: null,
          health: "error",
          capabilities: [],
          checkedAt: "2026-08-15T06:30:00.000Z",
          error: { code: "MALFORMED_OUTPUT", message: "invalid response" },
        },
      ],
      warnings: [],
      requestId: "tool-error",
    });
    render(<App initialEntries={["/tools"]} />);
    expect(await screen.findByText("Error")).toBeInTheDocument();
    expect(screen.getByText("MALFORMED_OUTPUT")).toBeInTheDocument();
  });

  it("renders capability-driven forms and structured progress events", async () => {
    render(<App initialEntries={["/tools"]} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open 2 commands" }),
    );
    expect(
      screen.getByRole("heading", { name: "Git command center" }),
    ).toBeInTheDocument();
    fireEvent.change(screen.getByRole("combobox", { name: /Project/ }), {
      target: { value: "private-vcli" },
    });
    fireEvent.click(
      screen.getByRole("button", {
        name: translate("en", "ui.executeCommand"),
      }),
    );
    expect(
      await screen.findByText(translate("en", "ui.structuredEventStream")),
    ).toBeInTheDocument();
    expect(screen.getByText("completed")).toBeInTheDocument();
    expect(await screen.findByText(/request-id:/)).toBeInTheDocument();
  });

  it("redacts sensitive command fields and requires risk confirmation", async () => {
    render(<App initialEntries={["/tools"]} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open 2 commands" }),
    );
    fireEvent.change(screen.getAllByRole("combobox")[0], {
      target: { value: "push" },
    });
    fireEvent.change(screen.getByLabelText(/One-time authorization/), {
      target: { value: "never-display-this" },
    });
    expect(screen.getAllByText(/\[REDACTED\]/).length).toBeGreaterThan(0);
    expect(screen.queryByText(/never-display-this/)).not.toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("button", {
        name: translate("en", "ui.runControlledDryRun"),
      }),
    );
    expect(
      screen.queryByText(translate("en", "ui.structuredEventStream")),
    ).not.toBeInTheDocument();
  });

  it("renders error.code without branching on the message", async () => {
    vi.spyOn(mockIpc.tools, "list").mockResolvedValue({
      ok: false,
      error: {
        code: "DATABASE_ERROR",
        message: "a message the page must not parse",
        retryable: true,
      },
      warnings: [],
      requestId: "test-error",
    });
    render(<App initialEntries={["/tools"]} />);
    expect(await screen.findByText("DATABASE_ERROR")).toBeInTheDocument();
    expect(
      screen.queryByText("a message the page must not parse"),
    ).not.toBeInTheDocument();
  });
});

describe("VC, VS, and plugins", () => {
  it("restricts untrusted plugins and gives incompatible upgrade advice", async () => {
    render(<App initialEntries={["/extensions"]} />);
    expect(await screen.findByText("Audit Helper")).toBeInTheDocument();
    expect(screen.getByText("Executable: doctor")).toBeInTheDocument();
    expect(
      screen.getByText(/Upgrade the plugin to protocol 1.x/),
    ).toBeInTheDocument();
  });

  it("reports unavailable offline VC without falling back to a provider", async () => {
    render(<App initialEntries={["/extensions"]} />);
    fireEvent.change(await screen.findByLabelText("Command to explain"), {
      target: { value: "git status" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Analyze risk" }));
    expect(await screen.findByText("DEPENDENCY_MISSING")).toBeInTheDocument();
    expect(
      screen.getByText(/Hub does not send the command to a provider/),
    ).toBeInTheDocument();
  });

  it("labels VS sources and displays the remote privacy boundary", async () => {
    render(<App initialEntries={["/extensions"]} />);
    fireEvent.click(await screen.findByRole("button", { name: "Search" }));
    expect(await screen.findByText("Private DevOps")).toBeInTheDocument();
    expect(screen.getByText("GitOps · llm")).toBeInTheDocument();
    expect(
      screen.getByText(/Private content and local indexes are not sent/),
    ).toBeInTheDocument();
  });
});

describe("tasks", () => {
  it("shows progress and the cancelled stable state", async () => {
    render(<App initialEntries={["/tasks"]} />);
    expect(
      await screen.findByRole("progressbar", { name: "Task progress: 64%" }),
    ).toHaveAttribute("value", "64");
    expect(screen.getAllByText("Cancelled").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText("PROCESS_CANCELLED")).toBeInTheDocument();
    expect(
      screen.getAllByText(/redacted by the default security policy/).length,
    ).toBeGreaterThan(0);
  });

  it("filters tasks by status", async () => {
    render(<App initialEntries={["/tasks"]} />);
    await screen.findByText("Read repository status");
    fireEvent.change(screen.getByRole("combobox", { name: "Task status" }), {
      target: { value: "cancelled" },
    });
    expect(
      await screen.findByText("Read repository status"),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("Detect approved CLI tools"),
    ).not.toBeInTheDocument();
  });

  it("renders audit entries from the camelCase IPC contract", async () => {
    vi.spyOn(mockIpc.tasks, "listAudit").mockResolvedValue({
      ok: true,
      data: {
        entries: [
          {
            id: "audit-failed",
            taskId: null,
            eventType: "task_failed",
            summary: "A task failed safely",
            details: {},
            createdAt: "2026-08-22T00:00:00Z",
          },
        ],
        total: 1,
      },
      warnings: [],
      requestId: "audit-test",
    });

    render(<App initialEntries={["/tasks"]} />);
    fireEvent.click(await screen.findByRole("button", { name: "Audit" }));

    expect(await screen.findByText("task_failed")).toBeInTheDocument();
    expect(screen.getByText("A task failed safely")).toBeInTheDocument();
    expect(
      screen.getByText("failed", { selector: ".status-tag" }),
    ).toBeInTheDocument();
  });

  it("does not crash when a legacy audit entry has no eventType", async () => {
    vi.spyOn(mockIpc.tasks, "listAudit").mockResolvedValue({
      ok: true,
      data: {
        entries: [
          {
            id: "legacy-audit",
            taskId: null,
            summary: "Legacy audit entry",
            details: {},
            createdAt: "2026-08-22T00:00:00Z",
          },
        ],
        total: 1,
      },
      warnings: [],
      requestId: "legacy-audit-test",
    } as unknown as Awaited<ReturnType<typeof mockIpc.tasks.listAudit>>);

    render(<App initialEntries={["/tasks"]} />);
    fireEvent.click(await screen.findByRole("button", { name: "Audit" }));

    expect(await screen.findByText("unknown")).toBeInTheDocument();
    expect(screen.getByText("Legacy audit entry")).toBeInTheDocument();
  });

  it("filters by risk and retries a failed task with an audit link", async () => {
    render(<App initialEntries={["/tasks"]} />);
    await screen.findByText("VibeRemote doctor");
    fireEvent.change(screen.getByLabelText(translate("en", "ui.taskRisk")), {
      target: { value: "remote_change" },
    });
    expect(screen.getByText("VibeRemote doctor")).toBeInTheDocument();
    expect(
      screen.queryByText("Detect approved CLI tools"),
    ).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "↻ Retry" }));
    expect(
      await screen.findByText("Retry: VibeRemote doctor"),
    ).toBeInTheDocument();
  });

  it("binds confirmation token to the plan hash and rejects stale input", async () => {
    render(<App initialEntries={["/tasks"]} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Review and confirm" }),
    );
    const confirm = await screen.findByRole("button", {
      name: "Confirm bound plan",
    });
    expect(confirm).toBeDisabled();
    fireEvent.change(
      screen.getByLabelText(translate("en", "ui.confirmationToken")),
      {
        target: { value: "STALE TOKEN" },
      },
    );
    expect(confirm).toBeDisabled();
    fireEvent.change(
      screen.getByLabelText(translate("en", "ui.confirmationToken")),
      {
        target: { value: "RESTORE snap-release" },
      },
    );
    expect(confirm).toBeEnabled();
    fireEvent.click(confirm);
    await waitFor(() =>
      expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument(),
    );
  });
});

describe("preferences", () => {
  it("starts in English without a saved language preference", async () => {
    localStorage.clear();
    await useUiStore.persist.rehydrate();
    render(<App initialEntries={["/settings"]} />);
    expect(await screen.findByLabelText("Language")).toHaveValue("en");
    expect(document.documentElement).toHaveAttribute("lang", "en");
  });

  it("restores a saved locale and falls back from invalid persisted values", async () => {
    for (const [saved, expected] of [
      ["zh-CN", "zh-CN"],
      ["zh-TW", "zh-TW"],
      ["ja", "ja"],
      ["ko", "ko"],
      ["fr", "en"],
    ]) {
      localStorage.setItem(
        "vibegui-ui",
        JSON.stringify({ state: { locale: saved }, version: 0 }),
      );
      await useUiStore.persist.rehydrate();
      expect(useUiStore.getState().locale).toBe(expected);
    }
  });

  it("switches between all five languages using stable native labels", async () => {
    render(<App initialEntries={["/settings"]} />);
    const language = await screen.findByLabelText("Language");
    const options = supportedLocales;

    for (const { locale } of options) {
      fireEvent.change(language, { target: { value: locale } });
      expect(document.documentElement).toHaveAttribute("lang", locale);
      expect(language).toHaveValue(locale);
      for (const { label } of options) {
        expect(screen.getByRole("option", { name: label })).toBeInTheDocument();
      }
    }

    expect(language).toBeInTheDocument();
    expect(
      screen.queryByRole("option", { name: "Simplified Chinese" }),
    ).not.toBeInTheDocument();
  });

  it("applies light and dark themes", async () => {
    render(<App initialEntries={["/settings"]} />);
    const theme = await screen.findByLabelText("Theme");
    fireEvent.change(theme, { target: { value: "light" } });
    await waitFor(() =>
      expect(document.documentElement).toHaveAttribute("data-theme", "light"),
    );
    fireEvent.change(screen.getByLabelText("Theme"), {
      target: { value: "dark" },
    });
    await waitFor(() =>
      expect(document.documentElement).toHaveAttribute("data-theme", "dark"),
    );
  });
});
