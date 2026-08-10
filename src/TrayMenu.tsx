import { useCallback, useEffect, useState } from "react";
import type { AccountInfo, DockDisplayMode, UsageInfo } from "./types";
import { invokeBackend, isTauriRuntime } from "./lib/platform";
import {
  applyTheme,
  syncThemeFromStorage,
  THEME_CHANGED_EVENT,
  type ThemeMode,
} from "./lib/theme";
import {
  AUTO_WARMUP_ALL_CHANGED_EVENT,
  readAutoWarmupAllEnabled,
  writeAutoWarmupAllEnabled,
} from "./lib/autoWarmup";
import { formatError, formatResetCountdown, remainingTone } from "./lib/formatting";
import { CheckIcon, RefreshIcon } from "./components/icons";
import { useLocale } from "./lib/i18n/LocaleProvider";

const TRAY_REFRESH_EVENT = "tray-refresh";
const ACCOUNTS_CHANGED_EVENT = "accounts-changed";
const SWITCH_ACCOUNT_BLOCKED_EVENT = "switch-account-blocked";
// Mirrors the backend guard message in process.rs (ensure_codex_not_running).
const CODEX_RUNNING_PREFIX = "Cannot switch accounts while";

// "plus" -> "Plus". Returns null when there is no usable plan label.
function formatPlan(plan: string | null): string | null {
  const trimmed = plan?.trim();
  if (!trimmed) return null;
  return trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
}

function retainUsageForAccounts(
  usageById: Record<string, UsageInfo>,
  accounts: AccountInfo[]
): Record<string, UsageInfo> {
  return Object.fromEntries(
    accounts.flatMap((account) =>
      usageById[account.id] ? [[account.id, usageById[account.id]]] : []
    )
  );
}

function TrayMenu() {
  const { locale, resync: resyncLocale, strings } = useLocale();
  const [accounts, setAccounts] = useState<AccountInfo[]>([]);
  const [loading, setLoading] = useState(true);
  const [switchingId, setSwitchingId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [usageById, setUsageById] = useState<Record<string, UsageInfo>>({});
  const [refreshing, setRefreshing] = useState(false);
  const [autoWarmupAllEnabled, setAutoWarmupAllEnabled] = useState(readAutoWarmupAllEnabled);
  const [dockDisplayMode, setDockDisplayMode] = useState<DockDisplayMode | null>(null);

  // Fetch each account's rate-limit usage in parallel; rows fill in as they land.
  const loadUsage = useCallback(async (list: AccountInfo[]) => {
    await Promise.all(
      list.map(async (account) => {
        try {
          const usage = await invokeBackend<UsageInfo>("get_usage", {
            accountId: account.id,
          });
          setUsageById((prev) => ({ ...prev, [account.id]: usage }));
        } catch (err) {
          setUsageById((prev) => ({
            ...prev,
            [account.id]: {
              account_id: account.id,
              plan_type: account.plan_type,
              primary_used_percent: null,
              primary_window_minutes: null,
              primary_resets_at: null,
              secondary_used_percent: null,
              secondary_window_minutes: null,
              secondary_resets_at: null,
              has_credits: null,
              unlimited_credits: null,
              credits_balance: null,
              error: formatError(err),
            },
          }));
        }
      })
    );
  }, []);

  const loadDockDisplayMode = useCallback(async () => {
    try {
      const mode = await invokeBackend<DockDisplayMode | null>("get_dock_display_mode");
      setDockDisplayMode(mode);
    } catch {
      setDockDisplayMode(null);
    }
  }, []);

  const load = useCallback(async () => {
    try {
      void loadDockDisplayMode();
      const list = await invokeBackend<AccountInfo[]>("list_accounts");
      setAccounts(list);
      setUsageById((prev) => retainUsageForAccounts(prev, list));
      setError(null);
      void loadUsage(list); // Don't block the list render on the usage calls.
    } catch (err) {
      setError(formatError(err));
    } finally {
      setLoading(false);
    }
  }, [loadDockDisplayMode, loadUsage]);

  // Manual refresh: re-pull accounts and actively fetch fresh usage once.
  const handleRefresh = useCallback(async () => {
    setRefreshing(true);
    try {
      const list = await invokeBackend<AccountInfo[]>("list_accounts");
      setAccounts(list);
      setUsageById((prev) => retainUsageForAccounts(prev, list));
      setError(null);
      await loadUsage(list);
    } catch (err) {
      setError(formatError(err));
    } finally {
      setRefreshing(false);
    }
  }, [loadUsage]);

  const handleAutoWarmupToggle = useCallback(async () => {
    const next = !autoWarmupAllEnabled;
    setAutoWarmupAllEnabled(next);
    try {
      writeAutoWarmupAllEnabled(next);
      if (isTauriRuntime()) {
        const { emit } = await import("@tauri-apps/api/event");
        await emit(AUTO_WARMUP_ALL_CHANGED_EVENT, next);
      }
    } catch (err) {
      setAutoWarmupAllEnabled(!next);
      setError(formatError(err));
    }
  }, [autoWarmupAllEnabled]);

  const handleDockDisplayMode = useCallback(
    async (mode: DockDisplayMode) => {
      const previous = dockDisplayMode;
      setDockDisplayMode(mode);
      try {
        const next = await invokeBackend<DockDisplayMode | null>("set_dock_display_mode", {
          mode,
        });
        setDockDisplayMode(next);
      } catch (err) {
        setDockDisplayMode(previous);
        setError(formatError(err));
      }
    },
    [dockDisplayMode]
  );

  // Reload when the tray is reopened or accounts change elsewhere.
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let unlistenRefresh: (() => void) | undefined;
    let unlistenChanged: (() => void) | undefined;
    let unlistenTheme: (() => void) | undefined;
    let unlistenAutoWarmup: (() => void) | undefined;

    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      unlistenRefresh = await listen(TRAY_REFRESH_EVENT, () => {
        syncThemeFromStorage();
        resyncLocale();
        setAutoWarmupAllEnabled(readAutoWarmupAllEnabled());
        void load();
      });
      unlistenChanged = await listen(ACCOUNTS_CHANGED_EVENT, () => void load());
      unlistenTheme = await listen<ThemeMode>(THEME_CHANGED_EVENT, ({ payload }) => {
        if (payload === "light" || payload === "dark") {
          applyTheme(payload);
        }
      });
      unlistenAutoWarmup = await listen<boolean>(
        AUTO_WARMUP_ALL_CHANGED_EVENT,
        ({ payload }) => {
          if (typeof payload === "boolean") {
            setAutoWarmupAllEnabled(payload);
          }
        }
      );
    })();

    return () => {
      unlistenRefresh?.();
      unlistenChanged?.();
      unlistenTheme?.();
      unlistenAutoWarmup?.();
    };
  }, [load, resyncLocale]);

  const handleSwitch = useCallback(async (account: AccountInfo) => {
    if (account.is_active) {
      void invokeBackend("hide_tray_window");
      return;
    }
    try {
      setSwitchingId(account.id);
      setError(null);
      await invokeBackend("switch_account", { accountId: account.id });
      // Notify the main window immediately so its active-account state stays in
      // sync without waiting on the backend accounts-file watcher (~1s poll).
      const { emit } = await import("@tauri-apps/api/event");
      await emit(ACCOUNTS_CHANGED_EVENT);
      void invokeBackend("hide_tray_window");
    } catch (err) {
      const message = formatError(err);
      // Codex is running: hand off to the main window's force-close flow.
      if (message.startsWith(CODEX_RUNNING_PREFIX)) {
        const { emit } = await import("@tauri-apps/api/event");
        await emit(SWITCH_ACCOUNT_BLOCKED_EVENT, {
          accountId: account.id,
          error: message,
        });
        void invokeBackend("open_main_window"); // focus main + hide tray
        return;
      }
      setError(message);
    } finally {
      setSwitchingId(null);
    }
  }, []);

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden rounded-xl border border-gray-200 bg-white text-gray-900 shadow-2xl dark:border-gray-700 dark:bg-gray-900 dark:text-gray-100">
      <div className="flex items-center gap-2 border-b border-gray-100 px-3 py-2 dark:border-gray-800">
        <div className="flex h-6 w-6 items-center justify-center rounded-md bg-black text-xs font-bold text-white">
          C
        </div>
        <span className="text-sm font-semibold">Codex Switcher Plus</span>
        <button
          onClick={() => void handleAutoWarmupToggle()}
          disabled={accounts.length === 0}
          title={
            autoWarmupAllEnabled
              ? strings.header.disableAutoWarmupAll
              : strings.header.enableAutoWarmupAll
          }
          className={`ml-auto rounded-md px-2 py-1 text-[11px] font-semibold transition-colors disabled:opacity-50 ${
            autoWarmupAllEnabled
              ? "bg-emerald-50 text-emerald-700 hover:bg-emerald-100 dark:bg-emerald-900/20 dark:text-emerald-300 dark:hover:bg-emerald-900/30"
              : "bg-gray-100 text-gray-700 hover:bg-gray-200 dark:bg-gray-800 dark:text-gray-200 dark:hover:bg-gray-700"
          }`}
        >
          {strings.accountCard.autoLabel(autoWarmupAllEnabled)}
        </button>
        <button
          onClick={() => void handleRefresh()}
          disabled={refreshing}
          title={strings.accountCard.refreshUsage}
          className="flex h-6 w-6 items-center justify-center rounded-md text-gray-500 transition-colors hover:bg-gray-100 hover:text-gray-900 disabled:opacity-50 dark:text-gray-400 dark:hover:bg-gray-800 dark:hover:text-gray-100"
        >
          <RefreshIcon className="h-3.5 w-3.5" spinning={refreshing} />
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-1.5">
        {loading ? (
          <div className="px-2 py-6 text-center text-xs text-gray-500 dark:text-gray-400">
            {strings.tray.loading}
          </div>
        ) : accounts.length === 0 ? (
          <div className="px-2 py-6 text-center text-xs text-gray-500 dark:text-gray-400">
            {strings.tray.noAccountsConfigured}
          </div>
        ) : (
          accounts.map((account) => {
            const plan = formatPlan(account.plan_type);
            const usage = usageById[account.id];
            const windows =
              usage && !usage.error
                ? ([
                    {
                      label: strings.usage.sessionLabel,
                      used: usage.primary_used_percent,
                      resetAt: usage.primary_resets_at,
                    },
                    {
                      label: strings.usage.weeklyLabel,
                      used: usage.secondary_used_percent,
                      resetAt: usage.secondary_resets_at,
                    },
                  ].filter((w) => w.used != null) as {
                    label: string;
                    used: number;
                    resetAt: number | null;
                  }[])
                : [];

            return (
              <button
                key={account.id}
                onClick={() => void handleSwitch(account)}
                disabled={switchingId !== null}
                className={`flex w-full items-start gap-2 rounded-lg px-2 py-1.5 text-left transition-colors disabled:opacity-60 ${
                  account.is_active
                    ? "bg-gray-100 dark:bg-gray-800"
                    : "hover:bg-gray-100 dark:hover:bg-gray-800"
                }`}
              >
                <span className="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center">
                  {account.is_active && <CheckIcon className="h-4 w-4 text-emerald-500" />}
                </span>
                <span className="min-w-0 flex-1">
                  <span className="flex items-center gap-1.5">
                    <span className="min-w-0 flex-1 truncate text-sm font-medium">
                      {account.name}
                    </span>
                    {plan && (
                      <span className="shrink-0 rounded bg-gray-200 px-1.5 py-0.5 text-[10px] font-medium text-gray-700 dark:bg-gray-700 dark:text-gray-200">
                        {plan}
                      </span>
                    )}
                  </span>
                  {windows.length > 0 ? (
                    <span className="mt-1 block space-y-1">
                      {windows.map((w) => {
                        const remaining = Math.max(0, 100 - w.used);
                        const tone = remainingTone(remaining);
                        const reset = formatResetCountdown(w.resetAt, locale);
                        return (
                          <span key={w.label} className="block">
                            <span className="flex items-center gap-1.5">
                              <span
                                className={`h-1.5 w-1.5 shrink-0 rounded-full ${tone.dot}`}
                              />
                              <span className="text-[11px] font-medium text-gray-700 dark:text-gray-200">
                                {w.label}
                              </span>
                              <span className="ml-auto text-[11px]">
                                <span className={tone.text}>{remaining.toFixed(0)}%</span>
                                {reset && (
                                  <span className="text-gray-400 dark:text-gray-500">
                                    {" "}
                                    · {reset === "now" ? strings.tray.resetsNow : strings.tray.resetsIn(reset)}
                                  </span>
                                )}
                              </span>
                            </span>
                            <span className="mt-0.5 block h-1 w-full overflow-hidden rounded-full bg-gray-200 dark:bg-gray-800">
                              <span
                                className={`block h-full rounded-full ${tone.bar}`}
                                style={{ width: `${Math.min(remaining, 100)}%` }}
                              />
                            </span>
                          </span>
                        );
                      })}
                    </span>
                  ) : usage?.error ? (
                    <span className="block truncate text-xs text-gray-900 dark:text-gray-100 font-medium">
                      {strings.tray.usageUnavailable}
                    </span>
                  ) : account.email ? (
                    <span className="block truncate text-xs text-gray-500 dark:text-gray-400">
                      {account.email}
                    </span>
                  ) : null}
                </span>
                {switchingId === account.id && (
                  <span className="shrink-0 text-xs text-gray-400">...</span>
                )}
              </button>
            );
          })
        )}
      </div>

      {error && (
        <div className="border-t border-gray-100 px-3 py-2 text-xs text-gray-900 dark:border-gray-800 dark:text-gray-100 font-medium">
          {error}
        </div>
      )}

      {dockDisplayMode && (
        <div className="flex items-center gap-1 border-t border-gray-100 px-1.5 py-1.5 dark:border-gray-800">
          <span className="px-1.5 text-[11px] font-medium text-gray-500 dark:text-gray-400">
            {strings.tray.dockLabel}
          </span>
          <button
            onClick={() => void handleDockDisplayMode("show_in_dock")}
            className={`rounded-md px-2 py-1 text-[11px] font-semibold transition-colors ${
              dockDisplayMode === "show_in_dock"
                ? "bg-gray-900 text-white dark:bg-gray-100 dark:text-gray-900"
                : "bg-gray-100 text-gray-700 hover:bg-gray-200 dark:bg-gray-800 dark:text-gray-200 dark:hover:bg-gray-700"
            }`}
          >
            {strings.tray.dockShow}
          </button>
          <button
            onClick={() => void handleDockDisplayMode("menu_bar_only")}
            className={`rounded-md px-2 py-1 text-[11px] font-semibold transition-colors ${
              dockDisplayMode === "menu_bar_only"
                ? "bg-gray-900 text-white dark:bg-gray-100 dark:text-gray-900"
                : "bg-gray-100 text-gray-700 hover:bg-gray-200 dark:bg-gray-800 dark:text-gray-200 dark:hover:bg-gray-700"
            }`}
          >
            {strings.tray.dockMenuBar}
          </button>
        </div>
      )}

      <div className="flex items-center gap-1 border-t border-gray-100 p-1.5 dark:border-gray-800">
        <button
          onClick={() => void invokeBackend("open_main_window")}
          className="flex-1 rounded-lg px-2 py-1.5 text-left text-sm transition-colors hover:bg-gray-100 dark:hover:bg-gray-800"
        >
          {strings.tray.openApp}
        </button>
        <button
          onClick={() => void invokeBackend("quit_app")}
          className="rounded-lg px-2 py-1.5 text-sm text-gray-500 transition-colors hover:bg-gray-900 hover:text-white dark:text-gray-400 dark:hover:bg-gray-100 dark:hover:text-gray-900"
        >
          {strings.tray.quit}
        </button>
      </div>
    </div>
  );
}

export default TrayMenu;
