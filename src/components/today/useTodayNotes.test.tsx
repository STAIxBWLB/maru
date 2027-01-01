// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { todayNotes } from "../../lib/testing/todayNotes";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import { readTodayNotes, type TodayNotes, type TodaySnapshot } from "../../lib/today";
import { TodayContext, type TodayContextValue } from "./todayContext";
import { useTodayNotes, type TodayNotesState } from "./useTodayNotes";

vi.mock("../../lib/today", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/today")>()),
  readTodayNotes: vi.fn(),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
afterEach(async () => {
  if (root) await unmountReactRoot(root);
  root = null;
});

it.each([
  ["workspace", "/tmp/other", "2026-07-21"],
  ["day", "/tmp/work", "2026-07-22"],
])("answers a refresh in flight with null after a change of %s, without the next read", async (_what, workPath, logicalDay) => {
  const answers: ((notes: TodayNotes) => void)[] = [];
  vi.mocked(readTodayNotes).mockImplementation(() => new Promise((resolve) => answers.push(resolve)));
  let state: TodayNotesState | null = null;
  const Probe = () => {
    state = useTodayNotes();
    return null;
  };
  root = createRoot(document.createElement("div"));
  const show = (path: string, day: string) =>
    act(async () =>
      root!.render(
        <TodayContext.Provider
          value={{ workPath: path, snapshot: { logicalDay: day, revision: "rev-1" } as TodaySnapshot } as TodayContextValue}
        >
          <Probe />
        </TodayContext.Provider>,
      ),
    );
  await show("/tmp/work", "2026-07-21");
  let answer: TodayNotes | null | undefined;
  act(() => void state!.refresh().then((notes) => (answer = notes)));
  await show(workPath, logicalDay);
  expect(readTodayNotes).toHaveBeenLastCalledWith(workPath, logicalDay);

  await act(async () => answers[1](todayNotes([])));
  expect(answer).toBeNull();
  expect(state!.notes).toBeNull();
});
