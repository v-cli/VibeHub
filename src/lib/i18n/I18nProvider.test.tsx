import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useI18n } from "./I18nProvider";

describe("useI18n", () => {
  it("falls back to English when a component is rendered without a provider", () => {
    const { result } = renderHook(() => useI18n());

    expect(result.current.locale).toBe("en");
    expect(result.current.t("settings")).toBe("Settings");
    expect(result.current.t("pageOf", { page: 1, pages: 3 })).toBe(
      "Page 1 of 3",
    );
  });
});
