import { createContext, useContext, useMemo, type ReactNode } from "react";
import {
  DEFAULT_LOCALE,
  normalizeLocale,
  translate,
  type Locale,
  type Translate,
} from "./messages";
import { useUiStore } from "../../store/uiStore";

interface I18nValue {
  locale: Locale;
  t: Translate;
}

const defaultI18nValue: I18nValue = {
  locale: DEFAULT_LOCALE,
  t: (key, params) => translate(DEFAULT_LOCALE, key, params),
};

const I18nContext = createContext<I18nValue>(defaultI18nValue);

export function I18nProvider({ children }: { children: ReactNode }) {
  const locale = normalizeLocale(useUiStore((state) => state.locale));
  const value = useMemo<I18nValue>(
    () => ({
      locale,
      t: (key, params) => translate(locale, key, params),
    }),
    [locale],
  );
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nValue {
  return useContext(I18nContext);
}
