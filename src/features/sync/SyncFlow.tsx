import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { PathDisplay } from "../../app/components/Primitives";
import { useI18n } from "../../lib/i18n/I18nProvider";
import type { ProjectPair, SyncProfile } from "../../types/contracts";

export function SyncFlow({
  pair,
  source,
  target,
  profile,
  loading = false,
}: {
  pair: ProjectPair;
  source?: { name: string; path: string };
  target?: { name: string; path: string };
  profile?: SyncProfile;
  loading?: boolean;
}) {
  const { t } = useI18n();
  const [compact, setCompact] = useState(false);
  const missing = t(loading ? "flow.checking" : "flow.missing");
  const arrow = (
    <div className="sync-flow-arrow">
      <span aria-hidden="true">→</span>
      <small>{t("flow.preview")}</small>
    </div>
  );
  return (
    <section className="sync-flow" aria-label={t("flow.title")}>
      <div className="section-heading">
        <h3>{pair.name}</h3>
        <button
          type="button"
          className="secondary-button"
          aria-expanded={!compact}
          onClick={() => setCompact(!compact)}
        >
          {t(compact ? "flow.expand" : "flow.compact")}
        </button>
      </div>
      <p>{t("flow.scope")}</p>
      <div
        className={`sync-path-map sync-flow-grid${compact ? " is-compact" : ""}`}
      >
        <section className={!source ? "is-missing" : ""}>
          <h4>{t("sourceRoot")}</h4>
          <b>{source?.name ?? missing}</b>
          {!compact && source && <PathDisplay path={source.path} />}
          <Link to="/projects">{t("flow.sourceAction")}</Link>
        </section>
        {arrow}
        <section className={!profile ? "is-missing" : ""}>
          <h4>{t("flow.rules")}</h4>
          <b>{profile?.name ?? missing}</b>
          {!compact && profile && (
            <dl>
              <dt>{t("flow.includes")}</dt>
              <dd>{profile.includeRules.length}</dd>
              <dt>{t("flow.excludes")}</dt>
              <dd>{profile.excludeRules.length}</dd>
              <dt>{t("flow.sensitive")}</dt>
              <dd>{profile.sensitiveRules.length}</dd>
            </dl>
          )}
          <Link to="/pairs">{t("flow.rulesAction")}</Link>
        </section>
        {arrow}
        <section className={!target ? "is-missing" : ""}>
          <h4>{t("targetRoot")}</h4>
          <b>{target?.name ?? missing}</b>
          {!compact && target && <PathDisplay path={target.path} />}
          <Link to="/projects">{t("flow.targetAction")}</Link>
        </section>
      </div>
      {!compact && <small>{t("flow.rulesHint")}</small>}
    </section>
  );
}
