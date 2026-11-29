import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { TaskStatus } from "../lib/ipc/types";
import {
  DEFAULT_LOCALE,
  normalizeLocale,
  type Locale,
} from "../lib/i18n/messages";

export type ThemePreference = "light" | "dark" | "system";
export type { Locale } from "../lib/i18n/messages";

interface UiState {
  theme: ThemePreference;
  locale: Locale;
  sidebarCollapsed: boolean;
  taskFilter: TaskStatus | "all";
  setTheme: (theme: ThemePreference) => void;
  setLocale: (locale: Locale) => void;
  toggleSidebar: () => void;
  setTaskFilter: (filter: TaskStatus | "all") => void;
}

export const useUiStore = create<UiState>()(
  persist(
    (set) => ({
      theme: "system",
      locale: DEFAULT_LOCALE,
      sidebarCollapsed: false,
      taskFilter: "all",
      setTheme: (theme) => set({ theme }),
      setLocale: (locale) => set({ locale: normalizeLocale(locale) }),
      toggleSidebar: () =>
        set((state) => ({ sidebarCollapsed: !state.sidebarCollapsed })),
      setTaskFilter: (taskFilter) => set({ taskFilter }),
    }),
    {
      name: "vibegui-ui",
      merge: (persisted, current) => {
        const saved = persisted as Partial<UiState> | undefined;
        return { ...current, ...saved, locale: normalizeLocale(saved?.locale) };
      },
      partialize: ({ theme, locale, sidebarCollapsed }) => ({
        theme,
        locale,
        sidebarCollapsed,
      }),
    },
  ),
);
