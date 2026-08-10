import type { Locale } from "./i18n/locale";

const INTL_LOCALE: Record<Locale, string> = {
  en: "en-US",
  ja: "ja-JP",
};

/**
 * Absolute date+time for a unix-seconds timestamp, e.g. "August 15, 2:30 PM"
 * (en) or "8月15日 14:30" (ja). Uses Intl.DateTimeFormat's locale-aware hour
 * cycle instead of hand-rolled AM/PM math, so Japanese renders 24-hour and
 * English renders 12-hour automatically.
 */
export function formatAbsoluteDateTime(
  timestampSeconds: number | null | undefined,
  locale: Locale
): string {
  if (!timestampSeconds) return "";
  const date = new Date(timestampSeconds * 1000);
  return new Intl.DateTimeFormat(INTL_LOCALE[locale], {
    month: "long",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  }).format(date);
}

/** Short date, e.g. "Aug 15" (en) / "8月15日" (ja). Accepts a Date or ISO string. */
export function formatShortDate(value: string | Date, locale: Locale): string {
  const date = typeof value === "string" ? new Date(value) : value;
  if (Number.isNaN(date.getTime())) return typeof value === "string" ? value : "";
  return new Intl.DateTimeFormat(INTL_LOCALE[locale], { month: "short", day: "numeric" }).format(
    date
  );
}

/** Longer date, e.g. "August 15, 2026" (en) / "2026年8月15日" (ja). */
export function formatLongDate(value: string | Date, locale: Locale): string {
  const date = typeof value === "string" ? new Date(value) : value;
  if (Number.isNaN(date.getTime())) return typeof value === "string" ? value : "";
  return new Intl.DateTimeFormat(INTL_LOCALE[locale], {
    month: "long",
    day: "numeric",
    year: "numeric",
  }).format(date);
}
