// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import { calendarSyncRun, type CalendarSyncOutcome } from "../../lib/today";
import { TodayContext, type TodayContextValue } from "./todayContext";
import { useTodayCalendarSync } from "./useTodayCalendarSync";

vi.mock("../../lib/today", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/today")>()),
  calendarSyncRun: vi.fn(),
}));

let root: Root | undefined;
let sync: ReturnType<typeof useTodayCalendarSync>;

function Probe() {
  sync = useTodayCalendarSync();
  return null;
}

afterEach(async () => {
  if (root) await unmountReactRoot(root);
  root = undefined;
});

describe("useTodayCalendarSync", () => {
  it.each([
    [0, false, null],
    // Only a task request sent along needs the sign-in.
    [0, true, "calendarBlocked"],
    [1, false, "syncHeld"],
    [1, true, "calendarBlocked"],
  ])("maps %i held, sign-in %s to notice %s", async (blocked, signInRequired, notice) => {
    vi.mocked(calendarSyncRun).mockResolvedValue({
      blocked,
      signInRequired,
    } as CalendarSyncOutcome);
    root = createRoot(document.createElement("div"));
    await act(async () =>
      root!.render(
        <TodayContext.Provider
          value={
            {
              workPath: "/tmp/work",
              settings: DEFAULT_MARU_SETTINGS.tasks.today,
              snapshot: null,
              reload: async () => {},
            } as unknown as TodayContextValue
          }
        >
          <Probe />
        </TodayContext.Provider>,
      ),
    );
    await act(async () => sync.syncNotes());
    expect(sync.notice).toBe(notice);
  });
});
