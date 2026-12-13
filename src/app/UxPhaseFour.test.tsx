import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "./App";
import { mockIpc, resetMockIpc } from "../lib/ipc/mock";
import { useUiStore } from "../store/uiStore";
import { resolveProjectId } from "../features/projects/useProjectContext";

const key = "vibegui:selected-project";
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

async function projectFixture() {
  const result = await mockIpc.projects.list({ page: 1, pageSize: 100 });
  if (!result.ok) throw new Error("fixture");
  return result.data.items[0];
}

it("resolves explicit project URL before session and persistent selection", () => {
  localStorage.setItem(key, "local");
  expect(resolveProjectId("")).toBe("local");
  sessionStorage.setItem(key, "session");
  expect(resolveProjectId("")).toBe("session");
  expect(resolveProjectId("?projectId=url")).toBe("url");
  expect(resolveProjectId("?projectId=")).toBe("");
});
it("restores a validated project and opens snapshots scoped by ID", async () => {
  const project = await projectFixture();
  localStorage.setItem(key, project.id);
  expect(resolveProjectId("")).toBe(project.id);
  const snapshots = vi.spyOn(mockIpc.snapshots, "list");
  render(<App initialEntries={["/project-center"]} />);
  await screen.findByRole("heading", { name: project.name });
  expect(sessionStorage.getItem(key)).toBe(project.id);
  fireEvent.click(
    screen
      .getAllByRole("link", { name: "Snapshots" })
      .find((link) => link.getAttribute("href")?.includes("projectId="))!,
  );
  await waitFor(() =>
    expect(snapshots).toHaveBeenCalledWith(
      expect.objectContaining({ projectId: project.id }),
    ),
  );
  expect(
    screen.getByRole("combobox", { name: "Snapshot project" }),
  ).toBeDisabled();
});
it("inspects ACF only on request and asks for explanation only on an active mount", async () => {
  const projects = await mockIpc.projects.list({ page: 1, pageSize: 100 });
  if (!projects.ok) throw new Error("fixture");
  const project = projects.data.items.find((item) => item.status === "ready")!;
  const ok = <T,>(data: T) => ({
    ok: true as const,
    data,
    warnings: [],
    requestId: "acf-test",
  });
  const status = vi
    .spyOn(mockIpc.acf, "status")
    .mockResolvedValueOnce(ok({ declared: false, mount: null }))
    .mockResolvedValueOnce(
      ok({
        declared: false,
        mount: {
          active: true,
          external: true,
          grants: [{ path: "Guide.md", required: true }],
        },
      }),
    );
  const explain = vi.spyOn(mockIpc.acf, "explain").mockResolvedValue(
    ok({
      fragments: [
        {
          source: { path: "Guide.md", sha256: "fixture" },
          reason: "path match",
          required: true,
        },
      ],
      deferred: [],
      unavailable: [],
    }),
  );
  render(<App initialEntries={[`/project-center?projectId=${project.id}`]} />);
  const inspect = await screen.findByRole("button", {
    name: "Inspect ACF access",
  });
  expect(status).not.toHaveBeenCalled();
  fireEvent.click(inspect);
  await screen.findByText(/No ACF mount for this project/);
  expect(
    screen.queryByRole("button", { name: "Explain source selection" }),
  ).toBeNull();
  fireEvent.click(inspect);
  await screen.findByText(/Active external mount/);
  expect(explain).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("Context goal"), {
    target: { value: "Guide release" },
  });
  fireEvent.click(
    screen.getByRole("button", { name: "Explain source selection" }),
  );
  await screen.findByText(/path match/);
  expect(status.mock.calls).toEqual([[project.id], [project.id]]);
  expect(explain).toHaveBeenCalledExactlyOnceWith(project.id, "Guide release");
});

it("reports a missing VV index without offering to rebuild or restore it", async () => {
  const project = await projectFixture();
  const diagnose = vi.spyOn(mockIpc.snapshots, "diagnose").mockResolvedValue({
    ok: true,
    data: { state: "index_missing" },
    warnings: [],
    requestId: "test",
  });
  vi.spyOn(mockIpc.snapshots, "list").mockResolvedValue({
    ok: true,
    data: [],
    warnings: [],
    requestId: "test",
  });
  const restore = vi.spyOn(mockIpc.snapshots, "previewRestore");
  render(<App initialEntries={[`/snapshots?projectId=${project.id}`]} />);
  expect(
    await screen.findByText(/Archive index missing\. ZIPs may still exist/),
  ).toBeInTheDocument();
  expect(screen.getByText("vv list --rescan")).toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: /rescan|rebuild|restore/i }),
  ).toBeNull();
  expect(diagnose).toHaveBeenCalledWith(project.id);
  expect(restore).not.toHaveBeenCalled();
});

it("shows a VV save preview for the selected project without an apply action", async () => {
  const project = await projectFixture();
  const preview = vi.spyOn(mockIpc.snapshots, "previewSave").mockResolvedValue({
    ok: true,
    requestId: "fixture",
    warnings: [],
    data: {
      project: project.path,
      archiveDirectory: "/archives/demo",
      tag: "fixture-tag",
      indexState: "missing",
      fileCount: 2,
      totalUncompressedBytes: 30,
      files: [{ path: "README.md", bytes: 20 }],
      omittedFiles: 1,
      versionUpdate: {
        path: "VERSION",
        kind: "replace",
        includedInZip: false,
        after: "archive_and_index",
      },
      archiveCreated: false,
      hooksRun: false,
      cloudCopied: false,
      applySupported: false,
    },
  });
  render(<App initialEntries={[`/snapshots?projectId=${project.id}`]} />);
  const button = await screen.findByRole("button", {
    name: "Preview save scope",
  });
  expect(preview).not.toHaveBeenCalled();
  expect(button).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Version tag"), {
    target: { value: "fixture-tag" },
  });
  fireEvent.click(button);
  expect(await screen.findByText("/archives/demo")).toBeInTheDocument();
  expect(
    screen.getByText(/VERSION is excluded from the ZIP scope/),
  ).toBeInTheDocument();
  expect(screen.getByText(/1 additional files/)).toBeInTheDocument();
  expect(screen.getByText(/did not scan ZIPs/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /apply/i })).toBeNull();
  expect(preview).toHaveBeenCalledExactlyOnceWith(project.id, "fixture-tag");
});

it("confirms a reviewed VV save only once and displays partial publication separately", async () => {
  const project = await projectFixture();
  const ok = <T,>(data: T) => ({
    ok: true as const,
    data,
    warnings: [],
    requestId: "vv-save",
  });
  const review = vi
    .spyOn(mockIpc.snapshots, "reviewSave")
    .mockImplementation(async (_id, tag, message) =>
      ok({
        preview: {
          project: project.path,
          archiveDirectory: "/archives/demo",
          tag,
          indexState: "checked",
          fileCount: 1,
          totalUncompressedBytes: 20,
          files: [{ path: "README.md", bytes: 20 }],
          omittedFiles: 0,
          versionUpdate: {
            path: "VERSION",
            kind: "replace",
            includedInZip: false,
            after: "archive_and_index",
          },
          archiveCreated: false,
          hooksRun: false,
          cloudCopied: false,
          applySupported: false,
        },
        message,
        reviewedFiles: [{ path: "README.md", bytes: 20, executable: false }],
        confirmationId: `review-${message}`,
      }),
    );
  const discard = vi
    .spyOn(mockIpc.snapshots, "discardSave")
    .mockResolvedValue(ok(true));
  const apply = vi.spyOn(mockIpc.snapshots, "applySave").mockResolvedValue(
    ok({
      state: "partial",
      stage: "VERSION",
      indexUpdated: true,
      archivePath: "/archives/demo/test.zip",
    }),
  );
  render(<App initialEntries={[`/snapshots?projectId=${project.id}`]} />);
  const tag = await screen.findByLabelText("Version tag");
  const message = screen.getByLabelText("Save message");
  fireEvent.change(tag, { target: { value: "test-tag" } });
  fireEvent.change(message, { target: { value: "initial" } });
  fireEvent.click(screen.getByRole("button", { name: "Review local save" }));
  await screen.findByRole("button", { name: "Confirm and save local ZIP" });
  expect(apply).not.toHaveBeenCalled();
  expect(screen.getByText("Full reviewed file list")).toBeInTheDocument();
  fireEvent.change(message, { target: { value: "updated" } });
  expect(discard).toHaveBeenCalledWith("review-initial");
  expect(
    screen.queryByRole("button", { name: "Confirm and save local ZIP" }),
  ).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Review local save" }));
  fireEvent.click(
    await screen.findByRole("button", { name: "Confirm and save local ZIP" }),
  );
  await screen.findByText(/VERSION update failed/);
  expect(screen.getByText("/archives/demo/test.zip")).toBeInTheDocument();
  expect(screen.queryByText(/Saved and confirmed/)).toBeNull();
  expect(
    screen.queryByRole("button", { name: "Confirm and save local ZIP" }),
  ).toBeNull();
  expect(review).toHaveBeenLastCalledWith(project.id, "test-tag", "updated");
  expect(apply).toHaveBeenCalledExactlyOnceWith("review-updated");
});

it("never falls back from a deleted URL project to a stored project", async () => {
  const project = await projectFixture();
  localStorage.setItem(key, project.id);
  render(<App initialEntries={["/project-center?projectId=deleted"]} />);
  await screen.findByText("NOT_FOUND");
  expect(
    screen.queryByRole("heading", { name: project.name }),
  ).not.toBeInTheDocument();
  expect(localStorage.getItem(key)).toBe(project.id);
});
it("shows legacy relationships without passing their IDs into VR routes", async () => {
  const project = await projectFixture();
  vi.spyOn(mockIpc.pairs, "list").mockResolvedValue({
    ok: true,
    data: [
      {
        id: "related",
        name: "Related relationship",
        privateProjectId: project.id,
        gitProjectId: project.id,
        sourceSubpath: "docs",
        syncDirection: "bidirectional",
        syncProfileId: "missing",
        defaultGitIdentityId: null,
        autoSnapshotBeforeSync: false,
        createdAt: "",
        updatedAt: "",
      },
    ],
    warnings: [],
    requestId: "test",
  });
  render(<App initialEntries={[`/project-center?projectId=${project.id}`]} />);
  await screen.findByRole("region", { name: "Related relationship" });
  expect(
    await screen.findByText(/Bidirectional configuration/),
  ).toBeInTheDocument();
  expect(
    screen.getByRole("link", { name: /explicit VR migration/ }),
  ).toHaveAttribute("href", "/pairs");
  expect(
    screen
      .getAllByRole("link")
      .some((link) => link.getAttribute("href")?.includes("pairId=related")),
  ).toBe(false);
});
it("clears a deleted saved project reference", async () => {
  localStorage.setItem(key, "deleted");
  render(<App initialEntries={["/project-center"]} />);
  await waitFor(() => expect(localStorage.getItem(key)).toBeNull());
});
it("preserves the saved project on lookup failures", async () => {
  localStorage.setItem(key, "offline");
  vi.spyOn(mockIpc.projects, "get").mockResolvedValue({
    ok: false,
    error: { code: "IO_ERROR", message: "offline", retryable: true },
    warnings: [],
    requestId: "test",
  });
  render(<App initialEntries={["/project-center"]} />);
  await screen.findByText("IO_ERROR");
  expect(localStorage.getItem(key)).toBe("offline");
});
