import type { UsageInfo } from "../types";
import { formatResetCountdown, remainingTone } from "../lib/formatting";
import { formatAbsoluteDateTime } from "../lib/dateFormat";
import { useLocale } from "../lib/i18n/LocaleProvider";
import type { Dictionary } from "../lib/i18n/dictionary";
import type { Locale } from "../lib/i18n/locale";

interface UsageBarProps {
  usage?: UsageInfo;
  loading?: boolean;
}

function formatWindowDuration(minutes: number | null | undefined): string {
  if (!minutes) return "";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

function RateLimitBar({
  label,
  usedPercent,
  windowMinutes,
  resetsAt,
  strings,
  locale,
}: {
  label: string;
  usedPercent: number;
  windowMinutes?: number | null;
  resetsAt?: number | null;
  strings: Dictionary;
  locale: Locale;
}) {
  // Calculate remaining percentage
  const remainingPercent = Math.max(0, 100 - usedPercent);
  const tone = remainingTone(remainingPercent);

  const windowLabel = formatWindowDuration(windowMinutes);
  const resetLabel = formatResetCountdown(resetsAt, locale);
  const exactResetLabel = formatAbsoluteDateTime(resetsAt, locale);

  return (
    <div className="space-y-1">
      <div className="flex justify-between text-xs text-gray-500 dark:text-gray-400">
        <span>{label} {windowLabel && `(${windowLabel})`}</span>
        <span>
          {strings.usage.percentLeft(remainingPercent.toFixed(0))}
          {resetLabel &&
            ` • ${resetLabel === "now" ? strings.usage.resetsNow : strings.usage.resetsIn(resetLabel)}`}
          {resetLabel && resetLabel !== "now" && exactResetLabel && ` (${exactResetLabel})`}
        </span>
      </div>
      <div className="h-1.5 bg-gray-100 dark:bg-gray-800 rounded-full overflow-hidden">
        <div
          className={`h-full transition-all duration-300 ${tone.bar}`}
          style={{ width: `${Math.min(remainingPercent, 100)}%` }}
        ></div>
      </div>
    </div>
  );
}

export function UsageBar({ usage, loading }: UsageBarProps) {
  const { locale, strings } = useLocale();

  if (loading && !usage) {
    return (
      <div className="space-y-2">
        <div className="text-xs text-gray-400 dark:text-gray-500 italic animate-pulse">
          {strings.usage.fetching}
        </div>
        <div className="h-1.5 bg-gray-100 dark:bg-gray-800 rounded-full overflow-hidden animate-pulse">
          <div className="h-full w-2/3 bg-gray-200 dark:bg-gray-700"></div>
        </div>
      </div>
    );
  }

  if (!usage) {
    return (
      <div className="text-xs text-gray-400 dark:text-gray-500 italic py-1 animate-pulse">
        {strings.usage.fetching}
      </div>
    );
  }

  if (usage.error) {
    return (
      <div className="text-xs text-gray-400 dark:text-gray-500 italic py-1">
        {usage.error}
      </div>
    );
  }

  const hasPrimary = usage.primary_used_percent !== null && usage.primary_used_percent !== undefined;
  const hasSecondary = usage.secondary_used_percent !== null && usage.secondary_used_percent !== undefined;

  if (!hasPrimary && !hasSecondary) {
    return (
      <div className="text-xs text-gray-400 dark:text-gray-500 italic py-1">
        {strings.usage.noData}
      </div>
    );
  }

  return (
    <div className="space-y-2">
      {hasPrimary && (
        <RateLimitBar
          label={strings.usage.sessionLabel}
          usedPercent={usage.primary_used_percent!}
          windowMinutes={usage.primary_window_minutes}
          resetsAt={usage.primary_resets_at}
          strings={strings}
          locale={locale}
        />
      )}
      {hasSecondary && (
        <RateLimitBar
          label={strings.usage.weeklyLabel}
          usedPercent={usage.secondary_used_percent!}
          windowMinutes={usage.secondary_window_minutes}
          resetsAt={usage.secondary_resets_at}
          strings={strings}
          locale={locale}
        />
      )}
      {usage.credits_balance && (
        <div className="text-xs text-gray-500 dark:text-gray-400">
          {strings.usage.credits(String(usage.credits_balance))}
        </div>
      )}
    </div>
  );
}
