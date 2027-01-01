// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { loadLocale, LocaleContext, t as translate } from "../../lib/i18n";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import { readTaskMetadata } from "../../lib/api";
import { todayNotes } from "../../lib/testing/todayNotes";
import {
  calendarSyncRun,
  readTodayNotes,
  type CalendarSyncOutcome,
  type TodaySnapshot,
} from "../../lib/today";
import { TodayCalendarSyncPanel } from "./TodayCalendarSyncPanel";
import { TodayContext, type TodayContextValue } from "./todayContext";

vi.mock("../../lib/today", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/today")>()),
  calendarSyncRun: vi.fn(),
  readTodayNotes: vi.fn(),
}));
vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  readTaskMetadata: vi.fn(),
}));
vi.mock("./useCalendarCommitments", () => ({
  useCalendarCommitments: () => ({ commitments: [], loading: false }),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const itemRef = { kind: "task", taskId: "t1" } as const;
const SNAPSHOT = {
  logicalDay: "2026-07-21",
  revision: "rev-1",
  plan: {
    top: [
      {
        itemRef,
        proposedBlock: {
          startIso: "2026-07-21T10:00:00+09:00",
          endIso: "2026-07-21T11:00:00+09:00",
        },
        calendarSync: {
          status: "error",
          destination: "cal-1",
          message: "provider_outcome_unknown: gws gave no answer",
        },
      },
    ],
    flexible: [],
    overflow: [],
  },
  captures: [],
} as unknown as TodaySnapshot;

let root: Root | undefined;
const mutate = vi.fn(async () => null);

async function renderPanel(snapshot: TodaySnapshot): Promise<HTMLElement> {
  const container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () =>
    root!.render(
      <LocaleContext.Provider
        value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
      >
        <TodayContext.Provider
          value={
            {
              workPath: "/tmp/work",
              settings: DEFAULT_MARU_SETTINGS.tasks.today,
              timezone: "Asia/Seoul",
              snapshot,
              mutate,
              reload: async () => null,
            } as unknown as TodayContextValue
          }
        >
          <TodayCalendarSyncPanel />
        </TodayContext.Provider>
      </LocaleContext.Provider>,
    ),
  );
  return container;
}

const button = (container: HTMLElement, label: string) =>
  [...container.querySelectorAll("button")].find((entry) => entry.textContent?.includes(label));

describe("TodayCalendarSyncPanel", () => {
  beforeEach(async () => {
    await loadLocale("ko");
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([]));
  });

  afterEach(async () => {
    if (root) await unmountReactRoot(root);
    root = undefined;
    vi.clearAllMocks();
    document.body.innerHTML = "";
  });

  it("shows and opens the note that Rust names, not the one at its old path", async () => {
    const OLD = "tasks/active/alpha.md";
    const row = (relPath: string, title: string) => ({
      path: `/tmp/work/${relPath}`,
      relPath,
      fileName: "alpha.md",
      revision: `hash:${relPath}`,
      bucket: "active" as const,
      sizeBytes: 1,
      updatedAt: null,
      frontmatter: { title },
    });
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([
        row(OLD, "다른 작업"),
        { ...row("tasks/waiting/alpha.md", "알파 작업"), earlierPaths: [OLD] },
      ]),
    );
    vi.mocked(readTaskMetadata).mockReturnValue(new Promise(() => {}));
    const snapshot = structuredClone(SNAPSHOT);
    snapshot.plan!.top[0].itemRef = { kind: "task", taskId: OLD };
    const container = await renderPanel(snapshot);
    expect(container.textContent).not.toContain("다른 작업");
    await act(async () => button(container, "알파 작업")!.click());
    expect(vi.mocked(readTaskMetadata).mock.calls.map(([, path]) => path)).toEqual([
      "tasks/waiting/alpha.md",
    ]);
  });

  it("offers to clear an item whose event may exist, not to publish it again", async () => {
    const container = await renderPanel(SNAPSHOT);
    expect(container.textContent).toContain(translate("ko", "today.calendar.status.unconfirmed"));
    expect(button(container, translate("ko", "today.calendar.retry"))).toBeUndefined();
    await act(async () =>
      button(container, translate("ko", "today.calendar.clearUnconfirmed"))!.click(),
    );
    expect(mutate).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "setCalendarSync",
        itemRef,
        selected: false,
        confirmed: true,
      }),
    );
  });

  it("does not claim a check when an item only leaves the queue", async () => {
    const snapshot = structuredClone(SNAPSHOT);
    snapshot.plan!.top[0].calendarSync = { status: "selected", destination: "cal-1" };
    const container = await renderPanel(snapshot);
    await act(async () => button(container, translate("ko", "today.calendar.remove"))!.click());
    expect(mutate).toHaveBeenCalledTimes(1);
    expect(mutate).toHaveBeenCalledWith(
      expect.not.objectContaining({ confirmed: expect.anything() }),
    );
  });

  it("lets go of an event that Google refused, so that it can go to another calendar", async () => {
    const snapshot = structuredClone(SNAPSHOT);
    snapshot.plan!.top[0].calendarSync = {
      status: "error",
      destination: "deleted-calendar",
      message: "404 notFound",
    };
    const container = await renderPanel(snapshot);
    expect(button(container, translate("ko", "today.calendar.retry"))).toBeDefined();
    await act(async () => button(container, translate("ko", "today.calendar.remove"))!.click());
    expect(mutate).toHaveBeenCalledExactlyOnceWith({
      type: "setCalendarSync",
      itemRef,
      selected: false,
      destination: null,
    });
  });

  it("shows unknown inserts and the notes that wait for them after a sync", async () => {
    vi.mocked(calendarSyncRun).mockResolvedValue({
      inserts: 3,
      patches: 0,
      deletes: 0,
      sent: { inserts: 1, patches: 0, deletes: 0 },
      adopted: 0,
      unchanged: 0,
      failed: 1,
      blocked: 1,
      unconfirmed: 1,
      pending: 2,
      signInRequired: false,
      changes: [
        { relPath: "tasks/active/new.md", action: "insert" },
        { relPath: "tasks/active/copy.md", action: "pending", reason: "Remove the line here" },
        { relPath: "tasks/active/gone.md", action: "refused", reason: "Not Found" },
      ],
    } as unknown as CalendarSyncOutcome);
    const container = await renderPanel(SNAPSHOT);
    await act(async () => button(container, translate("ko", "today.calendar.syncNotes"))!.click());
    const outcome = container.querySelector('[data-testid="today-calendar-sync-outcome"]')!;
    // Three planned inserts: one created, one failed, one unknown.
    expect(outcome.textContent).toContain(
      translate("ko", "today.calendar.syncNotes.outcome", {
        inserts: 1,
        patches: 0,
        deletes: 0,
        unchanged: 0,
        failed: 1,
      }),
    );
    expect(outcome.textContent).toContain(
      translate("ko", "today.calendar.syncNotes.unconfirmed", { count: 1 }),
    );
    expect(outcome.textContent).toContain(
      translate("ko", "today.calendar.syncNotes.pending", { count: 2 }),
    );
    const reasons = container.querySelectorAll('[data-testid="today-calendar-sync-reason"]');
    expect(Array.from(reasons, (reason) => reason.textContent)).toEqual([
      "tasks/active/copy.md: Remove the line here",
      "tasks/active/gone.md: Not Found",
    ]);
    expect(container.textContent).not.toContain(translate("ko", "today.calendar.blocked"));
  });

  it("names what stopped a sync and drops the result of the sync before it", async () => {
    vi.mocked(calendarSyncRun).mockResolvedValueOnce({
      sent: { inserts: 1, patches: 0, deletes: 0 },
      adopted: 0,
      unchanged: 0,
      failed: 0,
      blocked: 0,
      pending: 0,
      changes: [],
    } as unknown as CalendarSyncOutcome);
    const container = await renderPanel(SNAPSHOT);
    const sync = () => button(container, translate("ko", "today.calendar.syncNotes"))!;
    const outcome = () => container.querySelector('[data-testid="today-calendar-sync-outcome"]');
    await act(async () => sync().click());
    expect(outcome()).not.toBeNull();

    const error = "cli_missing: /opt/gws does not start, set the gws path";
    vi.mocked(calendarSyncRun).mockRejectedValueOnce(error);
    await act(async () => sync().click());
    expect(outcome()).toBeNull();
    expect(container.querySelector('[role="alert"]')!.textContent).toBe(
      translate("ko", "today.calendar.syncStopped", { error }),
    );
  });
});
