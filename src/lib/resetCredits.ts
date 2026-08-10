import type { AccountResetCredit, AccountResetCredits } from "../types";
import type { Locale } from "./i18n/locale";

const INTL_LOCALE: Record<Locale, string> = { en: "en-US", ja: "ja-JP" };

interface ResetCreditDateTimeFormatOptions {
  compact?: boolean;
  locale?: Locale;
  timeZone?: string;
}

export type ResetCreditDateTimeResult =
  | { status: "ok"; formatted: string }
  | { status: "none" }
  | { status: "invalid" };

function expiryTimestamp(credit: AccountResetCredit): number | null {
  if (!credit.expires_at) return null;
  const timestamp = new Date(credit.expires_at).getTime();
  return Number.isNaN(timestamp) ? null : timestamp;
}

export function getAvailableResetCredits(
  resetCredits: AccountResetCredits | null,
  now = Date.now(),
): AccountResetCredit[] {
  if (!resetCredits) return [];

  return resetCredits.credits
    .map((credit, index) => ({ credit, index, timestamp: expiryTimestamp(credit) }))
    .filter(({ credit, timestamp }) => {
      if (credit.status.toLowerCase() !== "available") return false;
      return timestamp === null || timestamp > now;
    })
    .sort((a, b) => {
      if (a.timestamp === null && b.timestamp === null) return a.index - b.index;
      if (a.timestamp === null) return 1;
      if (b.timestamp === null) return -1;
      return a.timestamp - b.timestamp || a.index - b.index;
    })
    .map(({ credit }) => credit);
}

export function formatResetCreditDateTime(
  expiresAt: string | null,
  options: ResetCreditDateTimeFormatOptions = {},
): ResetCreditDateTimeResult {
  if (!expiresAt) return { status: "none" };

  const expiry = new Date(expiresAt);
  if (Number.isNaN(expiry.getTime())) return { status: "invalid" };

  const formatted = new Intl.DateTimeFormat(options.locale ? INTL_LOCALE[options.locale] : undefined, {
    month: "short",
    day: "numeric",
    ...(options.compact ? {} : { year: "numeric" }),
    hour: "numeric",
    minute: "2-digit",
    ...(options.timeZone ? { timeZone: options.timeZone } : {}),
  }).format(expiry);

  return { status: "ok", formatted };
}
