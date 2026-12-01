import { afterEach, expect, it, vi } from "vitest";
import { createUsageLog } from "./usageLog";

afterEach(() => { vi.useRealTimers(); });

it("debounces repeated activations and keeps workspace counts separate", async () => {
  vi.useFakeTimers();
  const send = vi.fn(async () => {});
  const record = createUsageLog(send, () => new Date(2026, 11, 2, 12));
  record("/a", "files");
  await vi.advanceTimersByTimeAsync(200);
  record("/a", "files");
  record("/b", "terminal");
  await vi.advanceTimersByTimeAsync(399);
  expect(send).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(send.mock.calls).toEqual([
    ["/a", [{ day: "2026-12-02", surface: "files", count: 2 }]],
    ["/b", [{ day: "2026-12-02", surface: "terminal", count: 1 }]],
  ]);
});

it("assigns local dates at activation and writes each month separately", async () => {
  vi.useFakeTimers();
  const send = vi.fn(async () => {});
  let now = new Date(2026, 10, 30, 23, 59);
  const record = createUsageLog(send, () => now);
  record("/a", "right:sites");
  now = new Date(2026, 11, 1, 0, 1);
  record("/a", "right:sites");
  record(null, "terminal");
  await vi.runAllTimersAsync();
  expect(send.mock.calls).toEqual([
    ["/a", [{ day: "2026-11-30", surface: "right:sites", count: 1 }]],
    ["/a", [{ day: "2026-12-01", surface: "right:sites", count: 1 }]],
  ]);
});
