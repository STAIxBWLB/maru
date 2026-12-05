import { t, type Locale } from "../i18n";

export function formatClock(value: string, locale: Locale, options?: { seconds?: boolean }): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;

  const parts = new Intl.DateTimeFormat(locale === "ko" ? "ko-KR" : "en-US", {
    hour: "2-digit",
    minute: "2-digit",
    second: options?.seconds ? "2-digit" : undefined,
    hour12: true,
  }).formatToParts(date);
  const period = t(locale, date.getHours() < 12 ? "clock.period.am" : "clock.period.pm");
  return parts.map(({ type, value }) => type === "dayPeriod" ? period : value).join("");
}
