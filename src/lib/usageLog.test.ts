// @vitest-environment jsdom
import { act, createElement, StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { createUsageLog, useSurfaceOpen } from "./usageLog";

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

it("counts surface activation without counting workspace-only changes", async () => {
  vi.useFakeTimers();
  const capture = vi.fn();
  window.__MARU_E2E_INVOKE__ = { usage_record: capture };
  const container = document.createElement("div");
  const root = createRoot(container);
  const env = globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean };
  const prior = env.IS_REACT_ACT_ENVIRONMENT;
  env.IS_REACT_ACT_ENVIRONMENT = true;
  function Surface({ workspace, id }: { workspace: string | null; id: string | null }) {
    useSurfaceOpen(workspace, id);
    return null;
  }
  async function show(workspace: string | null, id: string | null) {
    await act(async () => root.render(createElement(StrictMode, null, createElement(Surface, { workspace, id }))));
    await vi.runAllTimersAsync();
  }
  try {
    await show(null, "terminal");
    await show("/first", "terminal");
    await show("/second", "terminal");
    await show(null, "terminal");
    await show("/second", "terminal");
    expect(capture).toHaveBeenCalledTimes(1);
    expect(capture).toHaveBeenLastCalledWith(expect.objectContaining({ workPath: "/first" }));
    await show("/second", null);
    await show("/second", "terminal");
    expect(capture).toHaveBeenCalledTimes(2);
    expect(capture).toHaveBeenLastCalledWith(expect.objectContaining({ workPath: "/second" }));
  } finally {
    await act(async () => root.unmount());
    delete window.__MARU_E2E_INVOKE__;
    env.IS_REACT_ACT_ENVIRONMENT = prior;
  }
});
