import en from "./locales/en.json";
import ja from "./locales/ja.json";
import ko from "./locales/ko.json";
import zhCN from "./locales/zh-CN.json";
import zhTW from "./locales/zh-TW.json";
import supportedLocaleData from "./locales/supported.json";

export type Locale = "en" | "ja" | "ko" | "zh-CN" | "zh-TW";
export type MessageKey = keyof typeof en;
export type MessageParams = Record<string, string | number>;
export type Translate = (key: MessageKey, params?: MessageParams) => string;
export const DEFAULT_LOCALE: Locale = "en";

export interface SupportedLocale {
  locale: Locale;
  label: string;
}

export const supportedLocales = supportedLocaleData as SupportedLocale[];

export const messages: Record<Locale, Record<MessageKey, string>> = {
  en,
  ja,
  ko,
  "zh-CN": zhCN,
  "zh-TW": zhTW,
};

const localeSet = new Set<Locale>(["en", "ja", "ko", "zh-CN", "zh-TW"]);

export function normalizeLocale(locale: unknown): Locale {
  return typeof locale === "string" && localeSet.has(locale as Locale)
    ? (locale as Locale)
    : DEFAULT_LOCALE;
}

export function translate(
  locale: Locale,
  key: MessageKey,
  params: MessageParams = {},
): string {
  const template = messages[normalizeLocale(locale)][key] ?? messages.en[key];
  return template.replace(/\{(\w+)\}/g, (placeholder, name: string) =>
    Object.prototype.hasOwnProperty.call(params, name)
      ? String(params[name])
      : placeholder,
  );
}
