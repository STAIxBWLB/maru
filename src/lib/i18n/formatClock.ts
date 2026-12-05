import type { Locale } from "../i18n";

export function formatClock(value: string, locale: Locale, options?: { seconds?: boolean }): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;

  return date.toLocaleTimeString(locale === "ko" ? "ko-KR" : "en-US", {
    hour: "2-digit",
    minute: "2-digit",
    second: options?.seconds ? "2-digit" : undefined,
    hour12: true,
  });
}
