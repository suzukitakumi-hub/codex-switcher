import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  AccountDailyUsage,
  AccountTopInvocation,
  AccountUsageStats as AccountUsageStatsInfo,
} from "../types";
import { invokeBackend } from "../lib/platform";
import {
  dayKey,
  formatNumber,
  formatPercent,
  formatRelativeDuration,
  formatTokens,
  sumDailyTokens,
} from "../lib/formatting";
import { formatShortDate } from "../lib/dateFormat";
import { useLocale } from "../lib/i18n/LocaleProvider";
import type { Dictionary } from "../lib/i18n/dictionary";
import type { Locale } from "../lib/i18n/locale";
import { ChevronDownIcon, RefreshIcon } from "./icons";

const PROFILE_REFRESH_INTERVAL_MS = 6 * 60 * 60 * 1000;

interface AccountUsageStatsProps {
  accountId: string;
  enabled: boolean;
  defaultOpen?: boolean;
  onStatsLoaded?: (stats: AccountUsageStatsInfo | null) => void;
}

function emptyStats(
  accountId: string,
  error: string
): AccountUsageStatsInfo {
  return {
    account_id: accountId,
    available: false,
    source: "Codex usage stats via ChatGPT backend",
    generated_at: null,
    stats_as_of: null,
    summary: {
      lifetime_tokens: null,
      peak_daily_tokens: null,
      longest_task_seconds: null,
      current_streak_days: null,
      longest_streak_days: null,
    },
    activity: {
      fast_mode_percent: null,
      reasoning_effort: null,
      reasoning_effort_percent: null,
      skills_explored: null,
      total_skills_used: null,
      total_threads: null,
    },
    daily: [],
    top_invocations: [],
    reset_credits: null,
    error,
  };
}

function formatDateLabel(date: string, locale: Locale): string {
  const parsed = new Date(`${date}T12:00:00`);
  if (Number.isNaN(parsed.getTime())) return date;
  return formatShortDate(parsed, locale);
}

function formatGeneratedAt(value: string | null, strings: Dictionary, locale: Locale): string {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const diff = Date.now() - date.getTime();
  if (diff < 60_000) return strings.usageStats.justNow;
  if (diff < 60 * 60_000) return strings.usageStats.minutesAgo(Math.floor(diff / 60_000));
  if (diff < 24 * 60 * 60_000) return strings.usageStats.hoursAgo(Math.floor(diff / (60 * 60_000)));
  return formatShortDate(date, locale);
}

type ActivityRange = 30 | 90 | 180 | "all";

function activityRangeOptions(
  strings: Dictionary
): { value: ActivityRange; label: string }[] {
  return [
    { value: 30, label: strings.usageStats.range30d },
    { value: 90, label: strings.usageStats.range3mo },
    { value: 180, label: strings.usageStats.range6mo },
    { value: "all", label: strings.usageStats.rangeAllShort },
  ];
}

function activityRangeDays(range: ActivityRange, daily: AccountDailyUsage[]): number {
  if (range !== "all") return range;
  return Math.max(30, daily.length);
}

function activityRangeLabel(range: ActivityRange, strings: Dictionary): string {
  switch (range) {
    case 30:
      return strings.usageStats.rangeLast30Days;
    case 90:
      return strings.usageStats.rangeLast3Months;
    case 180:
      return strings.usageStats.rangeLast6Months;
    case "all":
      return strings.usageStats.rangeAll;
  }
}

function recentDailyBars(daily: AccountDailyUsage[], range: ActivityRange): AccountDailyUsage[] {
  if (range === "all") {
    return [...daily].sort((a, b) => a.date.localeCompare(b.date));
  }

  const byDate = new Map(daily.map((day) => [day.date, day.tokens]));
  return Array.from({ length: range }, (_, index) => {
    const date = dayKey(range - index - 1);
    return { date, tokens: byDate.get(date) ?? 0 };
  });
}

function StatTile({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="min-w-0 rounded-lg border border-gray-200 bg-gray-50 px-3 py-2 dark:border-gray-800 dark:bg-gray-950/50">
      <div className="truncate text-[11px] font-medium text-gray-500 dark:text-gray-400">
        {label}
      </div>
      <div className="mt-1 truncate text-sm font-semibold text-gray-900 dark:text-gray-100">
        {value}
      </div>
      {sub && (
        <div className="mt-0.5 truncate text-[11px] text-gray-500 dark:text-gray-400">
          {sub}
        </div>
      )}
    </div>
  );
}

function TokenActivity({
  daily,
  strings,
  locale,
}: {
  daily: AccountDailyUsage[];
  strings: Dictionary;
  locale: Locale;
}) {
  const [range, setRange] = useState<ActivityRange>(30);
  const [hoveredDate, setHoveredDate] = useState<string | null>(null);
  const bars = useMemo(() => recentDailyBars(daily, range), [daily, range]);
  const rangeDays = activityRangeDays(range, daily);
  const maxTokens = Math.max(1, ...bars.map((day) => day.tokens));

  if (bars.length === 0 || !bars.some((day) => day.tokens > 0)) {
    return (
      <div className="flex h-14 items-center justify-center rounded-lg border border-dashed border-gray-200 text-[11px] text-gray-400 dark:border-gray-800 dark:text-gray-500">
        {strings.usageStats.dailyActivityUnavailable}
      </div>
    );
  }

  return (
    <div className="rounded-lg border border-gray-200 bg-white px-3 pb-3 pt-2 dark:border-gray-800 dark:bg-gray-950/40">
      <div className="mb-2 flex items-center justify-between text-[11px]">
        <span className="font-medium text-gray-600 dark:text-gray-300">{strings.usageStats.tokenActivity}</span>
        <div className="flex items-center gap-2">
          <span className="text-gray-400 dark:text-gray-500">{activityRangeLabel(range, strings)}</span>
          <select
            value={range}
            onChange={(event) => {
              const value = event.target.value;
              setRange(value === "all" ? "all" : (Number(value) as ActivityRange));
            }}
            className="h-6 rounded-md border border-gray-200 bg-gray-50 px-1.5 text-[11px] text-gray-600 outline-none dark:border-gray-800 dark:bg-gray-900 dark:text-gray-300"
            aria-label={strings.usageStats.activityRangeAriaLabel}
          >
            {activityRangeOptions(strings).map((option) => (
              <option key={option.label} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </div>
      </div>
      <div
        className="relative grid h-14 grid-flow-col auto-cols-fr items-end gap-px sm:gap-1"
        onMouseLeave={() => setHoveredDate(null)}
      >
        {bars.map((day) => {
          const height = day.tokens > 0 ? Math.max(8, Math.round((day.tokens / maxTokens) * 52)) : 3;
          const isEmpty = day.tokens === 0;
          const maxWidth = rangeDays > 90 ? "max-w-1.5" : rangeDays > 45 ? "max-w-2" : "max-w-3";
          const isHovered = hoveredDate === day.date;
          return (
            <div
              key={day.date}
              className="relative flex h-14 items-end justify-center"
              onMouseEnter={() => setHoveredDate(day.date)}
            >
              {isHovered && (
                <div className="pointer-events-none absolute bottom-full left-1/2 z-10 mb-2 min-w-max -translate-x-1/2 rounded-md bg-gray-950 px-2 py-1 text-[11px] text-white shadow-lg dark:bg-gray-100 dark:text-gray-950">
                  {formatDateLabel(day.date, locale)} · {formatTokens(day.tokens)}
                </div>
              )}
              <div
                className={`w-full ${maxWidth} rounded-t transition-colors ${
                  isEmpty
                    ? "bg-gray-200 dark:bg-gray-800"
                    : "bg-emerald-500 hover:bg-emerald-400"
                }`}
                style={{ height }}
              />
            </div>
          );
        })}
      </div>
    </div>
  );
}

function DetailPanel({
  activity,
  thirtyDayTokens,
  summary,
  topInvocations,
  strings,
  locale,
}: {
  activity: AccountUsageStatsInfo["activity"];
  thirtyDayTokens: number | null;
  summary: AccountUsageStatsInfo["summary"];
  topInvocations: AccountTopInvocation[];
  strings: Dictionary;
  locale: Locale;
}) {
  const hasActivity =
    activity.fast_mode_percent !== null ||
    activity.reasoning_effort !== null ||
    activity.skills_explored !== null ||
    activity.total_threads !== null;

  return (
    <div className="rounded-lg border border-gray-200 bg-gray-50 dark:border-gray-800 dark:bg-gray-950/50">
      <div className="grid gap-3 p-3 sm:grid-cols-2">
        <div className="grid grid-cols-3 gap-2 sm:col-span-2">
          <StatTile
            label={strings.usageStats.last30Days}
            value={formatTokens(thirtyDayTokens)}
            sub={strings.usageStats.reported}
          />
          <StatTile
            label={strings.usageStats.longestTask}
            value={formatRelativeDuration(summary.longest_task_seconds, locale)}
          />
          <StatTile
            label={strings.usageStats.longestStreak}
            value={strings.usageStats.days(summary.longest_streak_days ?? 0)}
          />
        </div>

        {hasActivity && (
          <div className="space-y-1.5">
            <div className="mb-1 text-[11px] font-semibold text-gray-600 dark:text-gray-300">
              {strings.usageStats.activityInsights}
            </div>
            <div className="flex justify-between gap-2 text-[11px]">
              <span className="text-gray-500 dark:text-gray-400">{strings.usageStats.fastMode}</span>
              <span className="text-gray-800 dark:text-gray-100">{formatPercent(activity.fast_mode_percent)}</span>
            </div>
            <div className="flex justify-between gap-2 text-[11px]">
              <span className="text-gray-500 dark:text-gray-400">{strings.usageStats.reasoning}</span>
              <span className="text-gray-800 dark:text-gray-100">
                {activity.reasoning_effort ?? "--"}
                {activity.reasoning_effort_percent !== null && ` · ${formatPercent(activity.reasoning_effort_percent)}`}
              </span>
            </div>
            <div className="flex justify-between gap-2 text-[11px]">
              <span className="text-gray-500 dark:text-gray-400">{strings.usageStats.skillsExplored}</span>
              <span className="text-gray-800 dark:text-gray-100">{formatNumber(activity.skills_explored)}</span>
            </div>
            <div className="flex justify-between gap-2 text-[11px]">
              <span className="text-gray-500 dark:text-gray-400">{strings.usageStats.totalThreads}</span>
              <span className="text-gray-800 dark:text-gray-100">{formatNumber(activity.total_threads)}</span>
            </div>
          </div>
        )}

        {topInvocations.length > 0 && (
          <div className="space-y-1.5">
            <div className="mb-1 text-[11px] font-semibold text-gray-600 dark:text-gray-300">
              {strings.usageStats.mostUsedPlugins}
            </div>
            {topInvocations.slice(0, 5).map((invocation) => (
              <InvocationRow
                key={`${invocation.kind}-${invocation.display_name}-${invocation.usage_count}`}
                invocation={invocation}
                strings={strings}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function InvocationRow({
  invocation,
  strings,
}: {
  invocation: AccountTopInvocation;
  strings: Dictionary;
}) {
  const prefix = invocation.kind === "plugin" ? "@" : "$";
  return (
    <div className="flex items-center justify-between gap-2 text-[11px]">
      <span className="min-w-0 truncate text-gray-700 dark:text-gray-200">
        {prefix}{invocation.display_name}
      </span>
      <span className="shrink-0 text-gray-500 dark:text-gray-400">
        {strings.usageStats.runs(invocation.usage_count)}
      </span>
    </div>
  );
}

export function AccountUsageStats({
  accountId,
  enabled,
  defaultOpen = false,
  onStatsLoaded,
}: AccountUsageStatsProps) {
  const { locale, strings } = useLocale();
  const [panelOpen, setPanelOpen] = useState(defaultOpen);
  const [stats, setStats] = useState<AccountUsageStatsInfo | null>(null);
  const [loading, setLoading] = useState(false);
  const requestSeq = useRef(0);

  const loadStats = useCallback(async () => {
    const requestId = ++requestSeq.current;

    if (!enabled) {
      const next = emptyStats(accountId, strings.usageStats.chatGptOnly);
      setStats(next);
      onStatsLoaded?.(next);
      setLoading(false);
      return;
    }

    setLoading(true);
    try {
      const next = await invokeBackend<AccountUsageStatsInfo>("get_account_usage_stats", {
        accountId,
      });
      if (requestId !== requestSeq.current) return;
      setStats(next);
      onStatsLoaded?.(next);
    } catch (err) {
      if (requestId !== requestSeq.current) return;
      const next = emptyStats(accountId, err instanceof Error ? err.message : String(err));
      setStats(next);
      onStatsLoaded?.(next);
    } finally {
      if (requestId === requestSeq.current) {
        setLoading(false);
      }
    }
  }, [accountId, enabled, onStatsLoaded, strings]);

  useEffect(() => {
    requestSeq.current += 1;
    setStats(null);
    onStatsLoaded?.(null);
    setLoading(false);
    setPanelOpen(defaultOpen);
  }, [accountId, defaultOpen, onStatsLoaded]);

  useEffect(() => {
    if (!panelOpen) return;
    void loadStats();
  }, [loadStats, panelOpen]);

  useEffect(() => {
    if (!enabled || !panelOpen) return;
    const timer = window.setInterval(() => {
      void loadStats();
    }, PROFILE_REFRESH_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [enabled, loadStats, panelOpen]);

  const currentStats = stats?.account_id === accountId ? stats : null;
  const generatedAt = currentStats ? formatGeneratedAt(currentStats.generated_at, strings, locale) : "";
  const todayTokens = currentStats ? sumDailyTokens(currentStats.daily, 1) : null;
  const sevenDayTokens = currentStats ? sumDailyTokens(currentStats.daily, 7) : null;
  const thirtyDayTokens = currentStats ? sumDailyTokens(currentStats.daily, 30) : null;

  return (
    <details
      open={panelOpen}
      onToggle={(event) => setPanelOpen(event.currentTarget.open)}
      className="group mt-4 border-t border-gray-200 pt-3 dark:border-gray-800"
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-3 rounded-lg px-1 py-1 text-sm font-semibold text-gray-900 dark:text-gray-100">
        <span className="flex min-w-0 items-center gap-2">
            <svg className="h-4 w-4 text-gray-500 dark:text-gray-400" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
              <path d="M4 19V5" strokeLinecap="round" />
              <path d="M4 19h16" strokeLinecap="round" />
              <path d="M8 15l3-4 3 2 4-6" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
          <span className="truncate">{strings.usageStats.title}</span>
          {generatedAt && (
            <span className="truncate text-[11px] font-normal text-gray-500 dark:text-gray-400">
              {strings.usageStats.updated(generatedAt)}
            </span>
          )}
        </span>
        <ChevronDownIcon className="h-4 w-4 shrink-0 text-gray-400 transition-transform group-open:rotate-180" />
      </summary>

      <div className="pt-3">
        <div className="mb-3 flex items-center justify-between gap-3">
          <p className="truncate text-[11px] text-gray-500 dark:text-gray-400">
            {currentStats?.stats_as_of
              ? strings.usageStats.statsAsOf(currentStats.stats_as_of)
              : currentStats?.source ?? strings.usageStats.backendSource}
            {generatedAt && ` · ${strings.usageStats.updated(generatedAt)}`}
          </p>
          <button
            onClick={() => void loadStats()}
            disabled={loading || !enabled}
            className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-gray-100 text-gray-600 transition-colors hover:bg-gray-200 disabled:opacity-50 dark:bg-gray-800 dark:text-gray-300 dark:hover:bg-gray-700"
            title={strings.usageStats.refreshTooltip}
          >
            <RefreshIcon className="h-4 w-4" spinning={loading} />
          </button>
        </div>

        {loading && !currentStats ? (
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
            {[0, 1, 2, 3, 4].map((item) => (
              <div key={item} className="h-16 animate-pulse rounded-lg bg-gray-100 dark:bg-gray-800" />
            ))}
          </div>
        ) : currentStats?.available ? (
          <div className="space-y-3">
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
              <StatTile
                label={strings.usageStats.lifetime}
                value={formatTokens(currentStats.summary.lifetime_tokens)}
                sub={strings.usageStats.tokens}
              />
              <StatTile
                label={strings.usageStats.today}
                value={formatTokens(todayTokens)}
                sub={strings.usageStats.reported}
              />
              <StatTile
                label={strings.usageStats.last7Days}
                value={formatTokens(sevenDayTokens)}
                sub={strings.usageStats.reported}
              />
              <StatTile
                label={strings.usageStats.currentStreak}
                value={strings.usageStats.days(currentStats.summary.current_streak_days ?? 0)}
              />
              <StatTile
                label={strings.usageStats.peakDay}
                value={formatTokens(currentStats.summary.peak_daily_tokens)}
                sub={strings.usageStats.tokens}
              />
            </div>

            <TokenActivity daily={currentStats.daily} strings={strings} locale={locale} />

            <DetailPanel
              activity={currentStats.activity}
              thirtyDayTokens={thirtyDayTokens}
              summary={currentStats.summary}
              topInvocations={currentStats.top_invocations}
              strings={strings}
              locale={locale}
            />
          </div>
        ) : (
          <div className="rounded-lg border border-dashed border-gray-200 px-3 py-3 text-xs text-gray-500 dark:border-gray-800 dark:text-gray-400">
            {currentStats?.error ?? strings.usageStats.unavailable}
          </div>
        )}
      </div>
    </details>
  );
}
