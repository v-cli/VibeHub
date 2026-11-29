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
