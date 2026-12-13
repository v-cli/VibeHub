import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "./App";
import { mockIpc, resetMockIpc } from "../lib/ipc/mock";
import { useUiStore } from "../store/uiStore";
import {
  clearRecentProjects,
  readRecentProjects,
  rememberProject,
} from "../features/projects/recentProjects";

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
async function fixture() {
  const result = await mockIpc.projects.list({ page: 1, pageSize: 100 });
  if (!result.ok) throw new Error("fixture");
  return result.data.items[0];
}
it("bounds and deduplicates ID-only history and tolerates corrupt storage", () => {
  localStorage.setItem("vibegui:recent-projects:v1", "broken");
  expect(readRecentProjects()).toEqual([]);
  for (let index = 0; index < 9; index++) rememberProject(`id-${index}`);
  rememberProject("id-5");
  expect(readRecentProjects()).toEqual([
    "id-5",
    "id-8",
    "id-7",
    "id-6",
    "id-4",
    "id-3",
  ]);
  expect(clearRecentProjects()).toBe(true);
  expect(readRecentProjects()).toEqual([]);
});
it("does not throw when history storage is unavailable", () => {
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
    throw new Error("denied");
  });
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new Error("denied");
  });
  vi.spyOn(Storage.prototype, "removeItem").mockImplementation(() => {
    throw new Error("denied");
  });
  expect(readRecentProjects()).toEqual([]);
  expect(() => rememberProject("id")).not.toThrow();
  expect(clearRecentProjects()).toBe(false);
});
it("records only validated project visits", async () => {
  const project = await fixture();
  render(<App initialEntries={[`/project-center?projectId=${project.id}`]} />);
  await waitFor(() => expect(readRecentProjects()).toEqual([project.id]));
  cleanup();
  render(<App initialEntries={["/project-center?projectId=deleted"]} />);
  await screen.findByText("NOT_FOUND");
  expect(readRecentProjects()).toEqual([project.id]);
});
it("restores navigation from recent history and uses backend favorites", async () => {
  const project = await fixture();
  await mockIpc.projects.setFavorite(project.id, true);
  rememberProject(project.id);
  const list = vi.spyOn(mockIpc.projects, "list");
  render(<App initialEntries={["/dashboard"]} />);
  const section = await screen.findByRole("region", {
    name: "Return to your projects",
  });
  const link = await within(section).findByRole("link", {
    name: "Return to last project",
  });
  expect(link.getAttribute("href")).toBe(
    `/project-center?projectId=${project.id}`,
  );
  expect(list).toHaveBeenCalledWith({ favorite: true, page: 1, pageSize: 6 });
  fireEvent.click(link);
  await screen.findByRole("heading", { name: "Project center" });
});
it("clears visit history without removing favorites or the selected project", async () => {
  const project = await fixture();
  rememberProject(project.id);
  localStorage.setItem("vibegui:selected-project", project.id);
  const favorite = vi.spyOn(mockIpc.projects, "setFavorite");
  render(<App initialEntries={["/dashboard"]} />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Clear recent visits" }),
  );
  expect(readRecentProjects()).toEqual([]);
  expect(localStorage.getItem("vibegui:selected-project")).toBe(project.id);
  expect(favorite).not.toHaveBeenCalled();
  expect(
    screen.queryByRole("link", { name: "Return to last project" }),
  ).not.toBeInTheDocument();
});
it("does not substitute a different project for a failed recent lookup", async () => {
  rememberProject("deleted");
  render(<App initialEntries={["/dashboard"]} />);
  const section = await screen.findByRole("region", {
    name: "Return to your projects",
  });
  await within(section).findByText("NOT_FOUND");
  expect(
    within(section).queryByRole("link", { name: "Return to last project" }),
  ).not.toBeInTheDocument();
  expect(readRecentProjects()).toEqual(["deleted"]);
});
it("does not expose hidden recent projects as resumable navigation", async () => {
  const project = await fixture();
  rememberProject(project.id);
  vi.spyOn(mockIpc.projects, "get").mockResolvedValue({
    ok: true,
    data: { ...project, hidden: true },
    warnings: [],
    requestId: "test",
  });
  render(<App initialEntries={["/dashboard"]} />);
  const section = await screen.findByRole("region", {
    name: "Return to your projects",
  });
  await within(section).findByText(
    /This project is hidden, missing, or offline/,
  );
  expect(
    within(section).queryByRole("link", { name: "Return to last project" }),
  ).not.toBeInTheDocument();
});
it("keeps history on transient lookup failure and allows read-only retry", async () => {
  const project = await fixture();
  rememberProject(project.id);
  vi.spyOn(mockIpc.projects, "get").mockResolvedValue({
    ok: false,
    error: { code: "IO_ERROR", message: "offline", retryable: true },
    warnings: [],
    requestId: "test",
  });
  render(<App initialEntries={["/dashboard"]} />);
  const section = await screen.findByRole("region", {
    name: "Return to your projects",
  });
  await within(section).findByText("IO_ERROR");
  expect(readRecentProjects()).toEqual([project.id]);
  expect(
    within(section).queryByRole("link", { name: "Return to last project" }),
  ).not.toBeInTheDocument();
});
it("explains safe diagnosis without scanning or repairing automatically", async () => {
  const project = await fixture();
  vi.spyOn(mockIpc.projects, "get").mockResolvedValue({
    ok: true,
    data: { ...project, status: "offline" },
    warnings: [],
    requestId: "test",
  });
  const scan = vi.spyOn(mockIpc.workspaces, "scan");
  render(<App initialEntries={[`/project-center?projectId=${project.id}`]} />);
  await screen.findByRole("heading", {
    name: "Project context needs attention",
  });
  expect(
    screen.getByText(/Do not expand directory permissions/),
  ).toBeInTheDocument();
  expect(scan).not.toHaveBeenCalled();
});
