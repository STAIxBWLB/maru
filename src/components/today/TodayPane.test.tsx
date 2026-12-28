// @vitest-environment jsdom

import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleContext, t as translate } from "../../lib/i18n";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import type { TodayRoute, TodaySnapshot } from "../../lib/today";
import { TodayPane } from "./TodayPane";

vi.mock("../../lib/today", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/today")>();
  return {
    ...original,
    todayOpen: vi.fn(),
    todayMutate: vi.fn(),
    calendarSyncRun: vi.fn(),
  };
});

import { calendarSyncRun, todayMutate, todayOpen } from "../../lib/today";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const SNAPSHOT: TodaySnapshot = {
  logicalDay: "2026-07-21",
  generatedAt: "2026-07-21T03:30:00+09:00",
  revision: "rev-1",
  dayState: "preparing",
  route: "prepare",
  stage: "prepare",
  timezone: "Asia/Seoul",
  dayStart: "03:30",
  sleepStart: "21:30",
  brainDump: "",
  plan: null,
  yesterday: [],
  capacity: null,
  carryovers: [],
  sources: [],
  unconfirmedContent: false,
};

interface RenderOptions {
  route: TodayRoute;
  workPath?: string | null;
  onRouteChange?: (route: TodayRoute) => void;
  rolloverEpoch?: number;
}

async function renderPane({
  route,
  workPath = null,
  onRouteChange = () => {},
  rolloverEpoch = 0,
}: RenderOptions) {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  await act(async () => {
    root.render(
      <LocaleContext.Provider
        value={{
          locale: "ko",
          setLocale: () => {},
          t: (key, vars) => translate("ko", key, vars),
        }}
      >
        <TodayPane
          route={route}
          onRouteChange={onRouteChange}
          workPath={workPath}
          effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
          rolloverEpoch={rolloverEpoch}
          onOpenTasksMode={() => {}}
        />
      </LocaleContext.Provider>,
    );
  });
  return { container, root };
}

async function renderManagedPane() {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  function Harness() {
    const [route, setRoute] = useState<TodayRoute>("prepare");
    return (
      <LocaleContext.Provider
        value={{
          locale: "ko",
          setLocale: () => {},
          t: (key, vars) => translate("ko", key, vars),
        }}
      >
        <TodayPane
          route={route}
          onRouteChange={setRoute}
          workPath="/tmp/work"
          effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
          onOpenTasksMode={() => {}}
        />
      </LocaleContext.Provider>
    );
  }
  await act(async () => {
    root.render(<Harness />);
  });
  return { container, root };
}

describe("TodayPane", () => {
  beforeEach(() => {
    Element.prototype.scrollIntoView = vi.fn();
    vi.mocked(todayOpen).mockResolvedValue(SNAPSHOT);
    vi.mocked(todayMutate).mockResolvedValue({ ...SNAPSHOT, revision: "rev-2" });
  });

  afterEach(() => {
    vi.clearAllMocks();
    document.body.innerHTML = "";
  });

  it("redirects the retired route 'all' to the day-state stage", async () => {
    // The standalone task list now lives in the separate "tasks" app mode;
    // the planner normalizes "all" to prepare/execute based on the snapshot.
    const { container } = await renderPane({ route: "all" });
    expect(container.querySelector('[data-today-section="braindump"]')).not.toBeNull();
    expect(container.querySelector(".today-pane")).not.toBeNull();
  });

  it("renders a real Calendar Sync surface instead of the placeholder", async () => {
    const { container } = await renderPane({ route: "calendar" });
    expect(container.querySelector(".today-calendar-sync")).not.toBeNull();
    expect(container.querySelector(".today-sub-panel")).toBeNull();
    expect(container.querySelector(".today-calendar-sync-header h2")?.textContent).toBe(
      translate("ko", "today.calendar.panel.title"),
    );
  });

  it("clears a held event from the panel instead of publishing it again", async () => {
    const itemRef = { kind: "task", taskId: "t1" } as const;
    vi.mocked(todayOpen).mockResolvedValue({
      ...SNAPSHOT,
      plan: {
        logicalDay: "2026-07-21",
        inputRevision: "rev-1",
        top: [
          {
            itemRef,
            lane: "top",
            order: 0,
            outcome: "Held block",
            estimateProvisional: false,
            pinned: false,
            proposedBlock: {
              startIso: "2026-07-21T10:00:00+09:00",
              endIso: "2026-07-21T11:00:00+09:00",
            },
            calendarSync: { status: "error", message: "provider_outcome_unknown: reply lost" },
          },
        ],
        flexible: [],
        overflow: [],
        reasons: [],
        warnings: [],
      },
    });
    const { container } = await renderPane({ route: "calendar", workPath: "/tmp/work" });
    const queue = container.querySelector(".today-calendar-queue")!;
    expect(queue.textContent).toContain(translate("ko", "today.calendar.status.unconfirmed"));
    expect(queue.textContent).not.toContain(translate("ko", "today.calendar.retry"));
    const clear = Array.from(queue.querySelectorAll("button")).find((button) =>
      button.textContent?.includes(translate("ko", "today.calendar.clearUnconfirmed")),
    )!;
    await act(async () => {
      clear.click();
    });
    expect(vi.mocked(todayMutate)).toHaveBeenCalledWith("/tmp/work", "2026-07-21", "rev-1", {
      type: "setCalendarSync",
      itemRef,
      selected: false,
      destination: null,
    });
  });

  it("tells an unconfirmed calendar insert apart from a sign-in problem", async () => {
    for (const [blocked, unconfirmed, keys] of [
      [1, 0, ["today.calendar.blocked"]],
      [1, 1, ["today.calendar.unconfirmed"]],
      // Both need the person: signing in again does not settle the unknown insert.
      [2, 1, ["today.calendar.blocked", "today.calendar.unconfirmed"]],
    ] as const) {
      vi.mocked(calendarSyncRun).mockResolvedValue({
        destination: "primary",
        dryRun: false,
        scanned: 2,
        inserts: 2,
        patches: 0,
        deletes: 0,
        adopted: 0,
        unchanged: 0,
        skippedForeign: 0,
        pending: 0,
        drained: 0,
        failed: 0,
        blocked,
        unconfirmed,
        changes: [],
      });
      const { container, root } = await renderPane({ route: "calendar", workPath: "/tmp/work" });
      const button = Array.from(
        container.querySelectorAll<HTMLButtonElement>(".today-calendar-sync button"),
      ).find((item) => item.textContent?.includes(translate("ko", "today.calendar.syncNotes")));
      await act(async () => {
        button!.click();
      });
      expect(container.querySelector(".today-calendar-sync [role='alert']")?.textContent).toBe(
        keys.map((key) => translate("ko", key)).join(" "),
      );
      await act(async () => {
        root.unmount();
      });
    }
  });

  it("normalizes retired placeholder routes to a planner stage", async () => {
    const { container } = await renderPane({ route: "capture" });
    expect(container.querySelector('[data-today-section="braindump"]')).not.toBeNull();
    expect(
      Array.from(container.querySelectorAll(".today-sidebar .today-nav-item")).some(
        (item) => item.getAttribute("aria-label") === translate("ko", "today.nav.inbox"),
      ),
    ).toBe(false);
  });

  it("renders the stepper with 3 steps and an active step on route 'prepare'", async () => {
    const { container } = await renderPane({ route: "prepare" });
    const steps = container.querySelectorAll(".today-stepper .today-step");
    expect(steps).toHaveLength(3);
    const active = container.querySelector('.today-step-button[aria-current="step"]');
    expect(active).not.toBeNull();
    expect(active?.closest(".today-step")?.getAttribute("data-step-id")).toBe("yesterday");
    expect(container.querySelector('[data-today-section="braindump"]')).not.toBeNull();
  });

  it("switches routes via the sidebar nav", async () => {
    const onRouteChange = vi.fn();
    const { container } = await renderPane({ route: "prepare", onRouteChange });
    const executeButton = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".today-sidebar .today-nav-item"),
    ).find((button) => button.getAttribute("aria-label") === translate("ko", "today.nav.execute"));
    expect(executeButton).toBeDefined();
    await act(async () => {
      executeButton!.click();
    });
    expect(onRouteChange).toHaveBeenCalledWith("execute");
  });

  it("marks the active sidebar item with aria-current", async () => {
    const { container } = await renderPane({ route: "prepare" });
    const current = container.querySelector('.today-nav-item[aria-current="page"]');
    expect(current).not.toBeNull();
    expect(current?.getAttribute("aria-label")).toBe(translate("ko", "today.nav.prepare"));
  });

  it("persists the route into the snapshot when one is loaded", async () => {
    const { container } = await renderPane({ route: "prepare", workPath: "/tmp/work" });
    // Snapshot loads async; todayMutate fires on the next route change.
    expect(vi.mocked(todayOpen)).toHaveBeenCalledTimes(1);
    const reviewButton = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".today-sidebar .today-nav-item"),
    ).find((button) => button.getAttribute("aria-label") === translate("ko", "today.nav.review"));
    await act(async () => {
      reviewButton!.click();
    });
    expect(vi.mocked(todayMutate)).toHaveBeenCalledWith("/tmp/work", "2026-07-21", "rev-1", {
      type: "setRoute",
      route: "review",
    });
  });

  it("skips route persistence in degraded mode (no snapshot)", async () => {
    const { container } = await renderPane({ route: "prepare", workPath: null });
    expect(vi.mocked(todayOpen)).not.toHaveBeenCalled();
    const reviewButton = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".today-sidebar .today-nav-item"),
    ).find((button) => button.getAttribute("aria-label") === translate("ko", "today.nav.review"));
    await act(async () => {
      reviewButton!.click();
    });
    expect(vi.mocked(todayMutate)).not.toHaveBeenCalled();
  });

  it("serializes a route change with the pending Brain Dump flush", async () => {
    let server = { ...SNAPSHOT };
    let mutationIndex = 0;
    let releaseFirst: (() => void) | null = null;
    const applyMutation = (mutation: Parameters<typeof todayMutate>[3]) => {
      mutationIndex += 1;
      server = {
        ...server,
        revision: `rev-${mutationIndex + 1}`,
        route: mutation.type === "setRoute" ? mutation.route : server.route,
        brainDump:
          mutation.type === "setBrainDump" ? mutation.brainDump : server.brainDump,
      };
      return server;
    };
    vi.mocked(todayMutate).mockImplementation(
      async (_workPath, _logicalDay, _revision, mutation) => {
        if (mutationIndex === 0) {
          return new Promise<TodaySnapshot>((resolve) => {
            releaseFirst = () => resolve(applyMutation(mutation));
          });
        }
        return applyMutation(mutation);
      },
    );

    const { container } = await renderManagedPane();
    const textarea = container.querySelector<HTMLTextAreaElement>(
      ".today-braindump-textarea",
    )!;
    const execute = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".today-sidebar .today-nav-item"),
    ).find((button) => button.getAttribute("aria-label") === translate("ko", "today.nav.execute"))!;

    await act(async () => {
      const valueSetter = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!;
      valueSetter.call(textarea, "끝까지 저장할 내용");
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
      execute.click();
    });

    expect(vi.mocked(todayMutate)).toHaveBeenCalledTimes(1);
    await act(async () => {
      releaseFirst!();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(vi.mocked(todayMutate)).toHaveBeenCalledTimes(2);
    expect(vi.mocked(todayMutate).mock.calls[1][2]).toBe("rev-2");
    expect(server.route).toBe("execute");
    expect(server.brainDump).toBe("끝까지 저장할 내용");
  });

  it("reloads and re-routes when the logical day rolls over", async () => {
    const onRouteChange = vi.fn();
    const { root } = await renderPane({
      route: "execute",
      workPath: "/tmp/work",
      onRouteChange,
    });
    const nextDay = {
      ...SNAPSHOT,
      logicalDay: "2026-07-22",
      generatedAt: "2026-07-22T03:30:00+09:00",
      revision: "day-22",
      dayState: "unstarted" as const,
      route: "prepare" as const,
    };
    vi.mocked(todayOpen).mockResolvedValue(nextDay);

    await act(async () => {
      root.render(
        <LocaleContext.Provider
          value={{
            locale: "ko",
            setLocale: () => {},
            t: (key, vars) => translate("ko", key, vars),
          }}
        >
          <TodayPane
            route="execute"
            onRouteChange={onRouteChange}
            workPath="/tmp/work"
            effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
            onOpenTasksMode={() => {}}
            rolloverEpoch={1}
          />
        </LocaleContext.Provider>,
      );
    });

    expect(vi.mocked(todayOpen)).toHaveBeenCalledTimes(2);
    expect(onRouteChange).toHaveBeenCalledWith("prepare");
  });

  it("does not re-route on a fresh mount after an earlier rollover", async () => {
    // A mode switch remounts the pane; a rollover that happened before the
    // mount must not override the route the user navigated to.
    const onRouteChange = vi.fn();
    await renderPane({
      route: "review",
      workPath: "/tmp/work",
      onRouteChange,
      rolloverEpoch: 3,
    });
    expect(onRouteChange).not.toHaveBeenCalled();
  });
});
