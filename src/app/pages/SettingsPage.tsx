import { useQuery } from "@tanstack/react-query";
import { ipc } from "../../lib/ipc";
import { unwrapResult } from "../../lib/ipc/result";
import { queryKeys } from "../../lib/query/keys";
import { useI18n } from "../../lib/i18n/I18nProvider";
import { supportedLocales } from "../../lib/i18n/messages";
import {
  useUiStore,
  type Locale,
  type ThemePreference,
} from "../../store/uiStore";
import { ErrorState, LoadingState } from "../components/AsyncStates";
import { Page } from "./DashboardPage";

export function SettingsPage() {
  const { t, locale } = useI18n();
  const theme = useUiStore((state) => state.theme);
  const setTheme = useUiStore((state) => state.setTheme);
  const setLocale = useUiStore((state) => state.setLocale);
  const query = useQuery({
    queryKey: queryKeys.settings.detail(),
    queryFn: () => ipc.settings.get().then(unwrapResult),
  });
  return (
    <Page title={t("settings")} intro={t("settingsIntro")}>
      <div className="settings-grid">
        <section className="settings-card">
          <h2>{t("overview")}</h2>
          <label>
            {t("theme")}
            <select
              value={theme}
              onChange={(event) =>
                setTheme(event.target.value as ThemePreference)
              }
            >
              <option value="system">{t("system")}</option>
              <option value="light">{t("light")}</option>
              <option value="dark">{t("dark")}</option>
            </select>
          </label>
          <label>
            {t("language")}
            <select
              value={locale}
              onChange={(event) => setLocale(event.target.value as Locale)}
            >
              {supportedLocales.map(({ locale: optionLocale, label }) => (
                <option key={optionLocale} value={optionLocale}>
                  {label}
                </option>
              ))}
            </select>
          </label>
        </section>
        <section className="settings-card">
          <h2>{t("securityPolicy")}</h2>
          <p>{t("securityPolicyText")}</p>
        </section>
        <section className="settings-card settings-wide">
          <h2>{t("vibeHome")}</h2>
          {query.isPending ? (
            <LoadingState />
          ) : query.isError ? (
            <ErrorState error={query.error} />
          ) : (
            <>
              <output className="readonly-field">{query.data.vibeHome}</output>
              <h3>{t("allowedPaths")}</h3>
              <ul className="path-list">
                {query.data.allowedToolPaths.map((path) => (
                  <li key={path}>
                    <code>{path}</code>
                    <span>🔒</span>
                  </li>
                ))}
              </ul>
            </>
          )}
        </section>
      </div>
    </Page>
  );
}
