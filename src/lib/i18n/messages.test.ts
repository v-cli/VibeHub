import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  DEFAULT_LOCALE,
  messages,
  normalizeLocale,
  supportedLocales,
  translate,
  type MessageKey,
} from "./messages";
import { useUiStore } from "../../store/uiStore";

const placeholders = (value: string) =>
  [...new Set(value.match(/\{\w+\}/g) ?? [])].sort();

describe("i18n resources", () => {
  it("uses stable native language labels", () => {
    expect(supportedLocales.map(({ locale }) => locale)).toEqual([
      "en",
      "zh-CN",
      "zh-TW",
      "ja",
      "ko",
    ]);
    expect(supportedLocales[0]?.label).toBe("English");
    for (const { locale, label } of supportedLocales) {
      expect(label.trim(), locale).not.toBe("");
      if (locale === "zh-CN" || locale === "zh-TW") {
        expect(label, locale).toMatch(/\p{Script=Han}/u);
      }
    }
    expect(new Set(supportedLocales.map(({ label }) => label)).size).toBe(
      supportedLocales.length,
    );
  });

  it("uses English by default and normalizes unsupported preferences", () => {
    expect(DEFAULT_LOCALE).toBe("en");
    expect(useUiStore.getInitialState().locale).toBe("en");
    for (const value of [undefined, null, "fr", "", 123]) {
      expect(normalizeLocale(value)).toBe("en");
    }
    for (const locale of ["en", "zh-CN", "zh-TW", "ja", "ko"] as const) {
      expect(normalizeLocale(locale)).toBe(locale);
    }
  });

  it("keeps translation keys and interpolation parameters in sync", () => {
    for (const [locale, catalog] of Object.entries(messages)) {
      expect(Object.keys(catalog).sort(), locale).toEqual(
        Object.keys(messages.en).sort(),
      );
      for (const key of Object.keys(messages.en) as MessageKey[]) {
        expect(catalog[key].trim(), `${locale}:${key}`).not.toBe("");
        expect(placeholders(catalog[key]), `${locale}:${key}`).toEqual(
          placeholders(messages.en[key]),
        );
      }
    }
  });

  it("interpolates safely without treating values as replacement syntax", () => {
    expect(translate("en", "pageOf", { page: 2, pages: 10 })).toBe(
      "Page 2 of 10",
    );
    for (const locale of ["zh-CN", "zh-TW"] as const) {
      const result = translate(locale, "pageOf", { page: 2, pages: 10 });
      expect(result, locale).toMatch(/\p{Script=Han}/u);
      expect(result, locale).toMatch(/\b2\b.*\b10\b/u);
      expect(placeholders(result), locale).toEqual([]);
    }
    expect(translate("ja", "pageOf", { page: 2, pages: 10 })).toBe(
      "2 / 10 ページ",
    );
    expect(translate("ko", "pageOf", { page: 2, pages: 10 })).toBe(
      "2 / 10 페이지",
    );
    expect(translate("en", "typeToConfirm", { text: "$& {page}" })).toBe(
      "Type $& {page} to confirm",
    );
    expect(translate("en", "pageOf")).toBe("Page {page} of {pages}");
  });

  it("keeps Chinese UI literals and inline bilingual helpers out of production source", () => {
    const root = resolve("src");
    const files = readdirSync(root, { recursive: true }) as string[];
    for (const file of files.filter(
      (file) => /\.tsx?$/.test(file) && !file.includes(".test."),
    )) {
      const source = readFileSync(resolve(root, file), "utf8");
      expect(source, file).not.toMatch(/\p{Script=Han}/u);
      expect(source, file).not.toMatch(/\btext\(\s*["'`]/);
    }
  });
});
