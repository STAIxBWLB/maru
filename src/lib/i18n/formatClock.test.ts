import { describe, expect, it } from "vitest";
import { formatClock } from "./formatClock";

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

  it("preserves an unparseable value", () => {
    expect(formatClock("unknown", "ko")).toBe("unknown");
  });
});
