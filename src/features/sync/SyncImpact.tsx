import { useEffect, useState } from "react";
import type { SyncPlan } from "../../types/contracts";
import { useI18n } from "../../lib/i18n/I18nProvider";

export function SyncImpact({
  plan,
  refreshing,
  onRefresh,
}: {
  plan: SyncPlan;
  refreshing: boolean;
  onRefresh: () => void;
}) {
  const { t } = useI18n();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const expiry = Date.parse(plan.binding?.expiresAt ?? "");
  const expired = Number.isFinite(expiry) && now >= expiry;
  const blocked = plan.stats.sensitive > 0 || plan.stats.conflict > 0;
  return (
    <section className="baseline-warning" aria-label={t("flow.impact")}>
      <h3>{t("flow.impact")}</h3>
      <p role="status">
        {t(
          refreshing
            ? "flow.checking"
            : expired
              ? "flow.expired"
              : blocked
                ? "flow.blocked"
                : "flow.review",
        )}
      </p>
      <dl className="sync-impact-stats">
        {(
          [
            "added",
            "modified",
            "deleted",
            "ignored",
            "sensitive",
            "conflict",
          ] as const
        ).map((kind) => (
          <div key={kind}>
            <dt>{t(kind)}</dt>
            <dd>{plan.stats[kind]}</dd>
          </div>
        ))}
      </dl>
      <p>{t("flow.scope")}</p>
      <small>{t("flow.freshness")}</small>
      <button
        className="secondary-button"
        type="button"
        onClick={onRefresh}
        disabled={refreshing}
      >
        {t("flow.refresh")}
      </button>
    </section>
  );
}
