import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { useI18n } from "../../lib/i18n/I18nProvider";

const views = ["desk", "journal", "tools", "accounts"] as const;
export type RelayView = (typeof views)[number];

export function RelayHeader({
  view,
  select,
  actions,
}: {
  view: RelayView;
  select: (view: RelayView) => void;
  actions: ReactNode;
}) {
  const { t } = useI18n();
  return (
    <header className="relay-header">
      <button
        type="button"
        className="relay-brand"
        onClick={() => select("desk")}
      >
        <span aria-hidden="true">
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            strokeLinejoin="round"
          >
            <path d="m3 15 6-9h5l-6 9H3Zm7 3 6-9h5l-6 9h-5Z" />
          </svg>
        </span>
        VibeHub
      </button>
      <nav className="relay-tabs" aria-label="Relay navigation">
        {views.map((id) => (
          <button
            key={id}
            aria-pressed={id === view}
            onClick={() => select(id)}
          >
            {t(`relay.${id}`)}
          </button>
        ))}
      </nav>
      <div className="relay-header-actions">
        {actions}
        <Link to="/settings">{t("settings")}</Link>
        <details className="relay-menu">
          <summary>{t("relay.more")}</summary>
          <div className="relay-panel">
            <Link to="/projects">{t("projects")}</Link>
            <Link to="/workspaces">{t("workspaces")}</Link>
            <Link to="/tools">{t("tools")}</Link>
            <Link to="/dashboard">{t("dashboard")}</Link>
          </div>
        </details>
      </div>
    </header>
  );
}

export function RelayHeading({
  title,
  mode,
  children,
}: {
  title: string;
  mode: string;
  children?: ReactNode;
}) {
  return (
    <div className="relay-heading">
      <p className="relay-kicker">{mode}</p>
      <h1>{title}</h1>
      {children && <p className="relay-description">{children}</p>}
    </div>
  );
}
