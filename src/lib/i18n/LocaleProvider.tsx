import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { invokeBackend, isTauriRuntime } from "../platform";
import {
  LOCALE_CHANGED_EVENT,
  resolveLocale,
  writeStoredLocale,
  type Locale,
} from "./locale";
import { en } from "./en";
import { ja } from "./ja";
import type { Dictionary } from "./dictionary";

const DICTIONARIES: Record<Locale, Dictionary> = { en, ja };

interface LocaleContextValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  /** Re-read locale from storage. Call when a window that may have missed
   * the change event (e.g. the tray popup while hidden) becomes visible. */
  resync: () => void;
  strings: Dictionary;
}

const LocaleContext = createContext<LocaleContextValue | null>(null);

export function LocaleProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<Locale>(resolveLocale);
  // Avoid re-emitting/re-invoking the backend when the locale changes only
  // because we received our own change from another window.
  const isApplyingRemoteChange = useRef(false);

  const setLocale = useCallback((next: Locale) => {
    setLocaleState(next);
  }, []);

  const resync = useCallback(() => {
    setLocaleState(resolveLocale());
  }, []);

  useEffect(() => {
    writeStoredLocale(locale);

    if (isApplyingRemoteChange.current) {
      isApplyingRemoteChange.current = false;
      return;
    }

    if (isTauriRuntime()) {
      void import("@tauri-apps/api/event")
        .then(({ emit }) => emit(LOCALE_CHANGED_EVENT, locale))
        .catch((err) => console.error("Failed to sync tray locale:", err));
      void invokeBackend("set_locale", { locale }).catch((err) => {
        console.error("Failed to persist locale to backend settings:", err);
      });
    }
  }, [locale]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let unlisten: (() => void) | undefined;

    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      unlisten = await listen<Locale>(LOCALE_CHANGED_EVENT, ({ payload }) => {
        if (payload === "en" || payload === "ja") {
          isApplyingRemoteChange.current = true;
          setLocaleState(payload);
        }
      });
    })();

    return () => unlisten?.();
  }, []);

  return (
    <LocaleContext.Provider value={{ locale, setLocale, resync, strings: DICTIONARIES[locale] }}>
      {children}
    </LocaleContext.Provider>
  );
}

export function useLocale(): LocaleContextValue {
  const ctx = useContext(LocaleContext);
  if (!ctx) throw new Error("useLocale must be used within a LocaleProvider");
  return ctx;
}
