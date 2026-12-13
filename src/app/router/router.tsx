import {
  createHashHistory,
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
} from "@tanstack/react-router";
import { AppLayout } from "../components/AppLayout";
import { DashboardPage } from "../pages/DashboardPage";
import { GettingStartedPage } from "../pages/GettingStartedPage";
import { SettingsPage } from "../pages/SettingsPage";
import { TasksPage } from "../pages/TasksPage";
import { ToolsPage } from "../pages/ToolsPage";
import { VrCorePage } from "../../features/sync/VrCorePage";
import { SnapshotsPage } from "../../features/snapshots/SnapshotsPage";
import { WorkspacesPage } from "../../features/workspaces/WorkspacesPage";
import { ProjectCenterPage } from "../../features/projects/ProjectCenterPage";
import { ProjectsPage } from "../../features/projects/ProjectsPage";
import { ExtensionsPage } from "../../features/extensions/ExtensionsPage";
import { AutomationPage } from "../../features/automation/AutomationPage";
import { RelayEntry } from "../../features/relay/RelayEntry";

const rootRoute = createRootRoute({ component: AppLayout });
const validateRelaySearch = (
  search: Record<string, unknown>,
): { projectId?: string } => ({
  projectId:
    typeof search.projectId === "string" ? search.projectId : undefined,
});
const indexRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  validateSearch: validateRelaySearch,
  component: RelayEntry,
});
const relayRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/relay",
  validateSearch: validateRelaySearch,
  component: RelayEntry,
});
const dashboardRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/dashboard",
  component: DashboardPage,
});
const gettingStartedRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/getting-started",
  component: GettingStartedPage,
});
const workspacesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/workspaces",
  component: WorkspacesPage,
});
const projectsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/projects",
  component: ProjectsPage,
});
const projectCenterRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/project-center",
  validateSearch: (
    search: Record<string, unknown>,
  ): { projectId?: string } => ({
    projectId:
      typeof search.projectId === "string" ? search.projectId : undefined,
  }),
  component: ProjectCenterPage,
});
const pairsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/pairs",
  component: () => <VrCorePage view="pairs" />,
});
const syncRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/sync",
  validateSearch: (search: Record<string, unknown>): { pairId?: string } => ({
    pairId: typeof search.pairId === "string" ? search.pairId : undefined,
  }),
  component: () => <VrCorePage view="sync" />,
});
const syncPreviewRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/sync-preview",
  component: () => <VrCorePage view="sync" />,
});
const advancedSyncRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/advanced-sync",
  component: () => <VrCorePage view="sync" />,
});
const snapshotsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/snapshots",
  validateSearch: (
    search: Record<string, unknown>,
  ): { projectId?: string } => ({
    projectId:
      typeof search.projectId === "string" ? search.projectId : undefined,
  }),
  component: SnapshotsPage,
});
const gitRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/git",
  validateSearch: (search: Record<string, unknown>): { pairId?: string } => ({
    pairId: typeof search.pairId === "string" ? search.pairId : undefined,
  }),
  component: () => <VrCorePage view="git" />,
});
const toolsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/tools",
  component: ToolsPage,
});
const extensionsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/extensions",
  component: ExtensionsPage,
});
const automationRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/automation",
  component: AutomationPage,
});
const tasksRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/tasks",
  component: TasksPage,
});
const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings",
  component: SettingsPage,
});
const routeTree = rootRoute.addChildren([
  indexRoute,
  relayRoute,
  dashboardRoute,
  gettingStartedRoute,
  workspacesRoute,
  projectsRoute,
  projectCenterRoute,
  pairsRoute,
  syncRoute,
  syncPreviewRoute,
  advancedSyncRoute,
  snapshotsRoute,
  gitRoute,
  toolsRoute,
  extensionsRoute,
  automationRoute,
  tasksRoute,
  settingsRoute,
]);

export function createAppRouter(initialEntries?: string[]) {
  const history = initialEntries
    ? createMemoryHistory({ initialEntries })
    : createHashHistory();
  return createRouter({ routeTree, history, defaultPreload: "intent" });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof createAppRouter>;
  }
}
