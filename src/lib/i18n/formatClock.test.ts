import { beforeAll, describe, expect, it, vi } from "vitest";
import { formatClock } from "./formatClock";
import { registerDictionaries } from "../i18n";
import { en } from "./locales/en";
import { ko } from "./locales/ko";

beforeAll(() => registerDictionaries({ ko, en }));

describe("formatClock", () => {
  it.each([
    ["2026-12-05T09:05:07", "오전", "AM"],
    ["2026-12-05T15:05:07", "오후", "PM"],
  ])("formats %s using the selected app locale", (value, ko, en) => {
    expect(formatClock(value, "ko")).toContain(ko);
    expect(formatClock(value, "ko")).not.toContain(en);
    expect(formatClock(value, "en")).toContain(en);
    expect(formatClock(value, "en")).not.toContain(ko);
    expect(formatClock(value, "en", { seconds: true })).toContain(":05:07");
    expect(formatClock(value, "en")).not.toContain(":05:07");
  });

  it("replaces an English ICU day period without changing its position", () => {
    const parts = vi.spyOn(Intl.DateTimeFormat.prototype, "formatToParts").mockReturnValue([
      { type: "dayPeriod", value: "PM" },
      { type: "literal", value: " " },
      { type: "hour", value: "03" },
      { type: "literal", value: ":" },
      { type: "minute", value: "05" },
    ]);
    try {
      expect(formatClock("2026-12-05T15:05:00", "ko")).toBe("오후 03:05");
    } finally {
      parts.mockRestore();
    }
  });

  it("preserves an unparseable value", () => {
    expect(formatClock("unknown", "ko")).toBe("unknown");
  });
});
