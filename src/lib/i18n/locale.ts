// Mirrors lib/theme.ts's shape: storage key + read/apply/sync trio, plus a
// first-run OS-locale detector since (unlike theme) there's no universal
// "light" default that makes sense for every user.

export const LOCALE_CHANGED_EVENT = "locale-changed";
const LOCALE_STORAGE_KEY = "codex-switcher-locale";

export type Locale = "en" | "ja";

export function readStoredLocale(): Locale | null {
  if (typeof window === "undefined") return null;
  try {
    const value = window.localStorage.getItem(LOCALE_STORAGE_KEY);
    return value === "en" || value === "ja" ? value : null;
  } catch {
    return null;
  }
}

export function writeStoredLocale(locale: Locale): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  } catch {
    // Storage unavailable (e.g. privacy mode) — locale just won't persist.
  }
}

export function detectSystemLocale(): Locale {
  if (typeof navigator === "undefined") return "en";
  return navigator.language?.toLowerCase().startsWith("ja") ? "ja" : "en";
}

/** Stored preference if the user has set one, otherwise the OS locale. */
export function resolveLocale(): Locale {
  return readStoredLocale() ?? detectSystemLocale();
}
