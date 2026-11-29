import type { ReactNode } from "react";
import { Link } from "@tanstack/react-router";
import { useI18n } from "../../lib/i18n/I18nProvider";

export function LoadingState() {
  const { t } = useI18n();
  return (
    <div className="state-card" role="status">
      <span className="spinner" aria-hidden="true" />
      {t("loading")}
    </div>
  );
}

export function EmptyState({ children }: { children?: ReactNode }) {
  const { t } = useI18n();
  return (
    <div className="state-card">
      <span aria-hidden="true">◇</span>
      {children ?? t("empty")}
    </div>
  );
}

export function PermissionDeniedState() {
  const { t } = useI18n();
  return (
    <div className="state-card state-error" role="alert">
      <b>⛔ {t("permissionDenied")}</b>
      <span>{t("permissionHint")}</span>
      <code>SECURITY_BLOCKED</code>
      <Link to="/settings">{t("ux.checkSecurity")}</Link>
    </div>
  );
}

export function ErrorState({
  error,
  onRetry,
}: {
  error: unknown;
  onRetry?: () => void;
}) {
  const { t } = useI18n();
  const code =
    error &&
    typeof error === "object" &&
    "code" in error &&
    typeof error.code === "string"
      ? error.code
      : "INTERNAL_ERROR";
  if (code === "SECURITY_BLOCKED") return <PermissionDeniedState />;
  if (code === "AUTH_REQUIRED")
    return (
      <div className="state-card state-error" role="alert">
        <b>{t("ux.authRequired")}</b>
        <span>{t("ux.authHint")}</span>
        <code>{code}</code>
        <Link to="/git">{t("ux.checkIdentity")}</Link>
      </div>
    );
  return (
    <div className="state-card state-error" role="alert">
      <b>⚠ {t("error")}</b>
      <span>
        {t("errorCode")}: <code>{code}</code>
      </span>
      {onRetry && (
        <button className="secondary-button" type="button" onClick={onRetry}>
          {t("retry")}
        </button>
      )}
    </div>
  );
}
