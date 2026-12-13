import { useQuery } from "@tanstack/react-query";
import { Link, Outlet, useRouterState } from "@tanstack/react-router";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { version as appVersion } from "../../../package.json";
import { useUiStore } from "../../store/uiStore";
import { RelaySessionProvider } from "../../features/relay/RelaySession";

const icons: Record<string, ReactNode> = {
  dashboard: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z" />
    </svg>
  ),
  relay: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 8h16m-4-4 4 4-4 4M21 16H5m4-4-4 4 4 4" />
    </svg>
  ),
  workspaces: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 6h7l2 2h9v11H3z" />
    </svg>
  ),
  projects: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M5 4h14v16H5zM8 8h8M8 12h8M8 16h5" />
    </svg>
  ),
  pairs: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M8 7H5a3 3 0 0 0 0 6h3M16 7h3a3 3 0 0 1 0 6h-3M8 10h8" />
    </svg>
  ),
  localSync: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <rect x="3" y="4" width="18" height="16" rx="3" />
      <path d="M7 9.5h10M14.5 7l2.5 2.5-2.5 2.5M17 14.5H7M9.5 12 7 14.5 9.5 17" />
    </svg>
  ),
  snapshots: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M4 7h16v13H4zM7 4h10M8 11h8M8 15h5" />
    </svg>
  ),
  git: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="6" cy="5" r="2" />
      <circle cx="18" cy="8" r="2" />
      <circle cx="6" cy="19" r="2" />
      <path d="M6 7v10M8 9c5 0 5-1 8-1" />
    </svg>
  ),
  tools: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="m14.7 6.3 3-3a5 5 0 0 1-6.4 6.4l-6.6 6.6a2.1 2.1 0 0 0 3 3l6.6-6.6a5 5 0 0 1 6.4-6.4l-3 3-3-3Z" />
    </svg>
  ),
  extensions: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M8 4v4H4v8h4v4h8v-4h4V8h-4V4zM9 9h6v6H9z" />
    </svg>
  ),
  tasks: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M9 6h11M9 12h11M9 18h11M4 6h.01M4 12h.01M4 18h.01" />
    </svg>
  ),
  settings: (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1-2.8 2.8-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.6v.2h-4V21a1.7 1.7 0 0 0-1-1.6 1.7 1.7 0 0 0-1.9.3l-.1.1L4.2 17l.1-.1a1.7 1.7 0 0 0 .3-1.9A1.7 1.7 0 0 0 3 14H2.8v-4H3a1.7 1.7 0 0 0 1.6-1 1.7 1.7 0 0 0-.3-1.9L4.2 7 7 4.2l.1.1A1.7 1.7 0 0 0 9 4.6a1.7 1.7 0 0 0 1-1.6v-.2h4V3a1.7 1.7 0 0 0 1 1.6 1.7 1.7 0 0 0 1.9-.3l.1-.1L19.8 7l-.1.1a1.7 1.7 0 0 0-.3 1.9 1.7 1.7 0 0 0 1.6 1h.2v4H21a1.7 1.7 0 0 0-1.6 1Z" />
    </svg>
  ),
};

type NavGroupId = "resources" | "delivery" | "automation";

export function AppLayout() {
  const { locale } = useI18n();
  const pathname = useRouterState({
    select: (state) => state.location.pathname,
  });
  const theme = useUiStore((state) => state.theme);

  useEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);

  useEffect(() => {
    const media = window.matchMedia?.("(prefers-color-scheme: dark)");
    const apply = () => {
      const resolved =
        theme === "system" ? (media?.matches ? "dark" : "light") : theme;
      document.documentElement.dataset.theme = resolved;
      document.documentElement.dataset.themePreference = theme;
    };
    apply();
    media?.addEventListener?.("change", apply);
    return () => media?.removeEventListener?.("change", apply);
  }, [theme]);

  const route = pathname.replace(/\/+$/, "");
  return (
    <RelaySessionProvider>
      {route === "" || route === "/relay" ? (
        <Outlet />
      ) : (
        <LegacyLayout pathname={pathname} />
      )}
    </RelaySessionProvider>
  );
}

function LegacyLayout({ pathname }: { pathname: string }) {
  const { t } = useI18n();
  const collapsed = useUiStore((state) => state.sidebarCollapsed);
  const toggleSidebar = useUiStore((state) => state.toggleSidebar);
  const directNavItems = {
    dashboard: {
      to: "/dashboard",
      label: t("dashboard"),
      icon: icons.dashboard,
    },
    settings: {
      to: "/settings",
      label: t("settings"),
      icon: icons.settings,
    },
  } as const;

  const navGroups = [
    {
      id: "resources",
      label: t("AppLayout.resources"),
      items: [
        { to: "/workspaces", label: t("workspaces"), icon: icons.workspaces },
        { to: "/projects", label: t("projects"), icon: icons.projects },
      ],
    },
    {
      id: "delivery",
      label: t("AppLayout.versionDelivery"),
      items: [
        { to: "/pairs", label: t("pairs"), icon: icons.pairs },
        { to: "/sync", label: t("localSync"), icon: icons.localSync },
        { to: "/snapshots", label: t("snapshots"), icon: icons.snapshots },
        { to: "/git", label: t("gitRemotes"), icon: icons.git },
        { to: "/tasks", label: t("tasksAudit"), icon: icons.tasks },
      ],
    },
    {
      id: "automation",
      label: t("AppLayout.toolsAutomation"),
      items: [
        { to: "/tools", label: t("tools"), icon: icons.tools },
        { to: "/extensions", label: t("extensions"), icon: icons.extensions },
        {
          to: "/automation",
          label: t("AppLayout.automation"),
          icon: icons.tasks,
        },
      ],
    },
  ] as const;

  const groupForPath = (path: string): NavGroupId | null => {
    if (path.startsWith("/workspaces") || path.startsWith("/projects"))
      return "resources";
    if (
      path.startsWith("/pairs") ||
      path.startsWith("/sync") ||
      path.startsWith("/advanced-sync") ||
      path.startsWith("/snapshots") ||
      path.startsWith("/git") ||
      path.startsWith("/tasks")
    )
      return "delivery";
    if (
      path.startsWith("/tools") ||
      path.startsWith("/extensions") ||
      path.startsWith("/automation")
    )
      return "automation";
    return null;
  };

  const routeGroup = groupForPath(pathname);
  const navigationConfig = useQuery({
    queryKey: ["navigation", "configuration-state"],
    enabled: routeGroup === null,
    queryFn: async () => {
      const [workspaceResult, visibleProjectResult, hiddenProjectResult] =
        await Promise.all([
          ipc.workspaces.list(),
          ipc.projects.list({ page: 1, pageSize: 1, hidden: false }),
          ipc.projects.list({ page: 1, pageSize: 1, hidden: true }),
        ]);
      const workspaces = unwrapResult(workspaceResult);
      const visibleProjects = unwrapResult(visibleProjectResult);
      const hiddenProjects = unwrapResult(hiddenProjectResult);
      return {
        workspacesEmpty: workspaces.length === 0,
        projectsEmpty:
          visibleProjects.total === 0 && hiddenProjects.total === 0,
      };
    },
  });
  const appliedStartupDefault = useRef(false);
  const [expandedGroup, setExpandedGroup] = useState<NavGroupId>(
    () => routeGroup ?? "delivery",
  );

  useEffect(() => {
    if (routeGroup) {
      setExpandedGroup(routeGroup);
      return;
    }
    if (!appliedStartupDefault.current && navigationConfig.data) {
      appliedStartupDefault.current = true;
      setExpandedGroup(
        navigationConfig.data.workspacesEmpty &&
          navigationConfig.data.projectsEmpty
          ? "resources"
          : "delivery",
      );
    }
  }, [routeGroup, navigationConfig.data]);

  return (
    <div className={`app-shell ${collapsed ? "sidebar-collapsed" : ""}`}>
      <aside className="sidebar">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true" />
          <span>VibeHub</span>
        </div>
        <nav aria-label={t("ui.mainNavigation")} className="nav-groups">
          <Link
            to={directNavItems.dashboard.to}
            aria-label={directNavItems.dashboard.label}
            title={directNavItems.dashboard.label}
            data-tooltip={directNavItems.dashboard.label}
            className="nav-item nav-item-direct"
            activeProps={{ className: "nav-item nav-item-direct active" }}
            activeOptions={{ exact: true }}
          >
            <span className="nav-icon" aria-hidden="true">
              {directNavItems.dashboard.icon}
            </span>
            <span className="nav-label">{directNavItems.dashboard.label}</span>
          </Link>
          <Link
            to="/"
            aria-label="Relay"
            title="Relay"
            data-tooltip="Relay"
            className="nav-item nav-item-direct"
            activeProps={{ className: "nav-item nav-item-direct active" }}
            activeOptions={{ exact: true }}
          >
            <span className="nav-icon" aria-hidden="true">
              {icons.relay}
            </span>
            <span className="nav-label">Relay</span>
          </Link>
          {navGroups.map((group) => {
            const expanded = expandedGroup === group.id;
            const panelId = `nav-group-${group.id}`;
            return (
              <section className="nav-group" key={group.id}>
                <button
                  type="button"
                  className="nav-group-toggle"
                  aria-expanded={expanded}
                  aria-controls={panelId}
                  onClick={() => {
                    appliedStartupDefault.current = true;
                    setExpandedGroup(group.id);
                  }}
                >
                  <span>{group.label}</span>
                  <span className="nav-group-chevron" aria-hidden="true">
                    ›
                  </span>
                </button>
                <div
                  id={panelId}
                  className="nav-group-items"
                  hidden={!expanded}
                >
                  {group.items.map((item) => (
                    <Link
                      key={item.to}
                      to={item.to}
                      aria-label={item.label}
                      title={item.label}
                      data-tooltip={item.label}
                      className="nav-item"
                      activeProps={{ className: "nav-item active" }}
                    >
                      <span className="nav-icon" aria-hidden="true">
                        {item.icon}
                      </span>
                      <span className="nav-label">{item.label}</span>
                    </Link>
                  ))}
                </div>
              </section>
            );
          })}
          <Link
            to={directNavItems.settings.to}
            aria-label={directNavItems.settings.label}
            title={directNavItems.settings.label}
            data-tooltip={directNavItems.settings.label}
            className="nav-item nav-item-direct"
            activeProps={{ className: "nav-item nav-item-direct active" }}
          >
            <span className="nav-icon" aria-hidden="true">
              {directNavItems.settings.icon}
            </span>
            <span className="nav-label">{directNavItems.settings.label}</span>
          </Link>
        </nav>
        <button
          className="collapse-button"
          type="button"
          onClick={toggleSidebar}
          aria-label={collapsed ? t("expand") : t("collapse")}
          aria-expanded={!collapsed}
        >
          ⇤
        </button>
        <div className="sidebar-foot">
          <div>
            <span className="status-dot" />
            {t("localOnly")}
          </div>
          <span className="sidebar-version">
            {t("ui.versionProtocol", { version: appVersion })}
          </span>
        </div>
      </aside>
      <main className="main-content">
        <Outlet />
      </main>
    </div>
  );
}
