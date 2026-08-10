// Shared formatting helpers. Previously duplicated (with small inconsistencies)
// across UsageBar.tsx, TrayMenu.tsx, and AccountUsageStats.tsx.

import type { Locale } from "./i18n/locale";

export function formatTokens(tokens: number | null | undefined): string {
  if (tokens === null || tokens === undefined || !Number.isFinite(tokens)) return "--";
  const abs = Math.abs(tokens);
  if (abs >= 1_000_000_000) return `${(tokens / 1_000_000_000).toFixed(1)}B`;
  if (abs >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1)}M`;
  if (abs >= 1_000) return `${(tokens / 1_000).toFixed(1)}K`;
  return `${tokens}`;
}

export function formatNumber(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "--";
  return new Intl.NumberFormat().format(value);
}

export function formatPercent(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "--";
  return `${Math.round(value)}%`;
}

export interface RelativeDurationOptions {
  /** Once the duration crosses 24h, render "4d 18h" instead of capping at hours. */
  showDays?: boolean;
}

/** "4h 55m" / "12m" / "30s" (en) or "4時間55分" / "12分" / "30秒" (ja), optionally crossing into day units with showDays. */
export function formatRelativeDuration(
  seconds: number | null | undefined,
  locale: Locale,
  options: RelativeDurationOptions = {}
): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds)) return "--";
  const ja = locale === "ja";
  if (seconds <= 0) return ja ? "0秒" : "0s";
  if (seconds < 60) {
    const s = Math.floor(seconds);
    return ja ? `${s}秒` : `${s}s`;
  }
  if (seconds < 3600) {
    const m = Math.floor(seconds / 60);
    return ja ? `${m}分` : `${m}m`;
  }
  if (options.showDays && seconds >= 86_400) {
    const d = Math.floor(seconds / 86_400);
    const h = Math.floor((seconds % 86_400) / 3600);
    return ja ? `${d}日${h}時間` : `${d}d ${h}h`;
  }
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (ja) {
    return minutes > 0 ? `${hours}時間${minutes}分` : `${hours}時間`;
  }
  return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
}

/** Time remaining until a unix-seconds timestamp. Null if unknown, "now" if due. */
export function formatResetCountdown(
  resetAt: number | null | undefined,
  locale: Locale
): string | null {
  if (!resetAt) return null;
  const diff = resetAt - Math.floor(Date.now() / 1000);
  if (diff <= 0) return "now";
  return formatRelativeDuration(diff, locale, { showDays: true });
}

export interface RemainingTone {
  text: string;
  bar: string;
  dot: string;
}

/**
 * Tone for a rate-limit window based on % remaining. The palette is
 * monochrome plus a single accent color: plenty-left uses the accent,
 * low/critical fall back to grayscale weight (darker + bolder) instead of
 * additional hues.
 */
export function remainingTone(remainingPercent: number): RemainingTone {
  if (remainingPercent <= 10) {
    return {
      text: "text-gray-900 dark:text-gray-100 font-semibold",
      bar: "bg-gray-900 dark:bg-gray-100",
      dot: "bg-gray-900 dark:bg-gray-100",
    };
  }
  if (remainingPercent <= 30) {
    return {
      text: "text-gray-600 dark:text-gray-400 font-medium",
      bar: "bg-gray-500 dark:bg-gray-400",
      dot: "bg-gray-500 dark:bg-gray-400",
    };
  }
  return {
    text: "text-emerald-600 dark:text-emerald-400",
    bar: "bg-emerald-500",
    dot: "bg-emerald-500",
  };
}

export function formatError(err: unknown, fallback = "Unknown error"): string {
  if (!err) return fallback;
  if (err instanceof Error && err.message) return err.message;
  if (typeof err === "string") return err;
  try {
    return JSON.stringify(err);
  } catch {
    return fallback;
  }
}

/** YYYY-MM-DD for `offset` days before today, in local time. */
export function dayKey(offset: number): string {
  const date = new Date();
  date.setDate(date.getDate() - offset);
  const year = date.getFullYear();
  const month = `${date.getMonth() + 1}`.padStart(2, "0");
  const day = `${date.getDate()}`.padStart(2, "0");
  return `${year}-${month}-${day}`;
}

export function sumDailyTokens(daily: { date: string; tokens: number }[], days: number): number {
  const keys = new Set(Array.from({ length: days }, (_, index) => dayKey(index)));
  return daily.reduce((total, day) => (keys.has(day.date) ? total + day.tokens : total), 0);
}
