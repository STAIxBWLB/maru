// @vitest-environment jsdom

import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IpcError } from "../../lib/ipcError";
import { LocaleContext, t as translate } from "../../lib/i18n";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import type { TodayRoute, TodaySnapshot } from "../../lib/today";
import type { TodayContextValue } from "./todayContext";
import { emptyPlanShell, planEdit } from "./todayPrepareUtils";
import { TodayPane } from "./TodayPane";

vi.mock("../../lib/today", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/today")>();
  return {
    ...original,
    todayOpen: vi.fn(),
    todayMutate: vi.fn(),
    todayFinalizeSetup: vi.fn(),
    todayCalendarPublish: vi.fn(),
  };
});

const syncPanel = vi.hoisted(() => ({
  reload: null as null | (() => Promise<unknown>),
  mutate: null as null | TodayContextValue["mutate"],
  finalizeSetup: null as null | TodayContextValue["finalizeSetup"],
}));
vi.mock("./TodaySyncStatus", async () => {
  const { useToday } = await import("./todayContext");
  return {
    TodaySyncStatus: () => {
      const today = useToday();
      syncPanel.reload = today.reload;
      syncPanel.mutate = today.mutate;
      syncPanel.finalizeSetup = today.finalizeSetup;
      return null;
    },
  };
});

import { todayCalendarPublish, todayFinalizeSetup, todayMutate, todayOpen } from "../../lib/today";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type SetupRequest = Parameters<typeof todayFinalizeSetup>[1];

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

  it("names the unreadable file when an event cannot be cleared", async () => {
    vi.mocked(todayOpen).mockResolvedValue({
      ...SNAPSHOT,
      unconfirmedEvents: [
        {
          itemRef: { kind: "task", taskId: "t1" },
          title: "회의",
          block: { startIso: "2026-07-21T10:00:00+09:00", endIso: "2026-07-21T11:00:00+09:00" },
        },
      ],
    } as unknown as TodaySnapshot);
    vi.mocked(todayMutate).mockRejectedValueOnce(
      "today_inserts_unreadable: Maru cannot read .maru/today/2026-07-21.inserts.json",
    );
    const { container } = await renderPane({ route: "calendar", workPath: "/tmp/work" });
    const clear = () =>
      container.querySelector<HTMLButtonElement>(".today-unconfirmed-events button")!;
    const refusal = translate("ko", "today.calendar.selectionRefused", {
      error: "Maru cannot read .maru/today/2026-07-21.inserts.json",
    });
    await act(async () => clear().click());
    expect(container.textContent).toContain(refusal);
    await act(async () => clear()?.click());
    expect(container.textContent).not.toContain(refusal);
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

  /** Puts one more warning into the plan: an edit that shows what it was built on. */
  const addWarning = (text: string) =>
    planEdit(SNAPSHOT.logicalDay, (plan) => ({ ...plan, warnings: [...plan.warnings, text] }));
  const sentWarnings = () =>
    vi.mocked(todayMutate).mock.calls.map(([path, , revision, mutation]) => [
      path, revision, mutation.type === "setPlan" ? mutation.plan.warnings : null,
    ]);
  const openExecute = () => {
    let stored: TodaySnapshot = { ...SNAPSHOT, dayState: "executing", route: "execute" };
    let revision = 1;
    vi.mocked(todayOpen).mockImplementation(async () => stored);
    vi.mocked(todayMutate).mockImplementation(async (_path, _day, _revision, mutation) => {
      revision += 1;
      stored = {
        ...stored,
        revision: `rev-${revision}`,
        plan: mutation.type === "setPlan" ? mutation.plan : stored.plan,
      };
      return stored;
    });
    return {
      change: (next: Partial<TodaySnapshot>) => (stored = { ...stored, ...next }),
      pane: renderPane({ route: "execute", workPath: "/tmp/work" }),
    };
  };

  it("builds a queued plan edit on the result of the one before", async () => {
    await openExecute().pane;
    await act(async () => {
      const first = syncPanel.mutate!(addWarning("a"));
      const second = syncPanel.mutate!(addWarning("b"));
      await Promise.all([first, second]);
    });
    expect(sentWarnings()).toEqual([
      ["/tmp/work", "rev-1", ["a"]],
      ["/tmp/work", "rev-2", ["a", "b"]],
    ]);
  });

  it("builds a plan edit again after a conflict, and writes nothing when the day is another one", async () => {
    const day = openExecute();
    await day.pane;
    const conflict = () =>
      vi.mocked(todayMutate).mockRejectedValueOnce(new IpcError({ code: "today_conflict", message: "changed" }));
    conflict();
    day.change({ revision: "rev-9", plan: { ...emptyPlanShell(SNAPSHOT), warnings: ["elsewhere"] } });
    await act(async () => void (await syncPanel.mutate!(addWarning("a"))));
    expect(sentWarnings()).toEqual([
      ["/tmp/work", "rev-1", ["a"]],
      ["/tmp/work", "rev-9", ["elsewhere", "a"]],
    ]);

    vi.mocked(todayMutate).mockClear();
    conflict();
    day.change({ logicalDay: "2026-07-22", revision: "rev-20", plan: null });
    await act(async () => {
      expect(await syncPanel.mutate!(addWarning("b"))).toBeNull();
    });
    expect(todayMutate).toHaveBeenCalledTimes(1);
    // The next edit gets the day that the conflict brought, not the old one.
    const seen: string[] = [];
    await act(async () => {
      await syncPanel.mutate!((current) => {
        seen.push(current.revision);
        return null;
      });
    });
    expect(seen).toEqual(["rev-20"]);
  });

  it.each(["save", "finished setup"])("does not bring the day before back when its %s ends after the rollover", async (what) => {
    const day = openExecute();
    const { root } = await day.pane;
    let answer: () => void = () => {};
    const late: TodaySnapshot = { ...SNAPSHOT, revision: "late" };
    const held = new Promise<void>((resolve) => (answer = resolve));
    if (what === "save") vi.mocked(todayMutate).mockImplementationOnce(() => held.then(() => late));
    vi.mocked(todayFinalizeSetup).mockImplementation(() =>
      held.then(() => ({ snapshot: late, materialized: [], replayed: false })),
    );
    let edit: Promise<unknown> = Promise.resolve();
    await act(async () => {
      edit =
        what === "save"
          ? syncPanel.mutate!(addWarning("a"))
          : syncPanel.finalizeSetup!({ logicalDay: SNAPSHOT.logicalDay } as SetupRequest);
    });
    day.change({ logicalDay: "2026-07-22", revision: "rev-20" });
    await act(async () => {
      root.render(
        <LocaleContext.Provider
          value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
        >
          <TodayPane
            route="execute"
            onRouteChange={() => {}}
            workPath="/tmp/work"
            effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
            onOpenTasksMode={() => {}}
            rolloverEpoch={1}
          />
        </LocaleContext.Provider>,
      );
    });
    const seen: string[] = [];
    await act(async () => {
      answer();
      // A setup that ended for the day before must not lead to Execute.
      const ended = await edit;
      if (what === "finished setup") expect(ended).toBeNull();
      await syncPanel.mutate!((current) => {
        seen.push(current.logicalDay);
        return null;
      });
    });
    expect(seen).toEqual(["2026-07-22"]);
  });

  it("keeps the next day when the reload of a conflict ends after the rollover", async () => {
    const day = openExecute();
    await day.pane;
    const before = await vi.mocked(todayOpen).getMockImplementation()!("", "", "", "", "");
    let answer: () => void = () => {};
    vi.mocked(todayMutate).mockRejectedValueOnce(new IpcError({ code: "today_conflict", message: "changed" }));
    vi.mocked(todayOpen).mockImplementationOnce(
      () => new Promise((resolve) => (answer = () => resolve(before))),
    );
    let edit: Promise<unknown> = Promise.resolve();
    await act(async () => void (edit = syncPanel.mutate!(addWarning("a"))));
    day.change({ logicalDay: "2026-07-22", revision: "rev-20" });
    await act(async () => void (await syncPanel.reload!()));
    vi.mocked(todayMutate).mockResolvedValueOnce({ ...before, revision: "late" });
    const seen: string[] = [];
    await act(async () => {
      answer();
      await edit;
      await syncPanel.mutate!((current) => {
        seen.push(current.logicalDay);
        return null;
      });
    });
    // The edit is stored on its own day.
    expect(vi.mocked(todayMutate).mock.calls.map(([, logicalDay]) => logicalDay)).toEqual([
      SNAPSHOT.logicalDay, SNAPSHOT.logicalDay,
    ]);
    expect(seen).toEqual(["2026-07-22"]);
  });

  it.each(["ends", "meets a conflict"])(
    "does not lead to Execute when a setup %s after Today was left",
    async (how) => {
      const { root } = await openExecute().pane;
      const before = await vi.mocked(todayOpen).getMockImplementation()!("", "", "", "", "");
      let answer: () => void = () => {};
      vi.mocked(todayFinalizeSetup).mockImplementationOnce(
        () =>
          new Promise((resolve, reject) => {
            answer = () =>
              how === "ends"
                ? resolve({ snapshot: before, materialized: [], replayed: false })
                : reject(new IpcError({ code: "today_conflict", message: "changed" }));
          }),
      );
      let setup: Promise<unknown> = Promise.resolve();
      await act(async () => {
        setup = syncPanel.finalizeSetup!({ logicalDay: SNAPSHOT.logicalDay } as SetupRequest);
      });
      await act(async () => root.unmount());
      vi.mocked(todayOpen).mockClear();
      await act(async () => {
        answer();
        expect(await setup).toBeNull();
      });
      expect(todayOpen).not.toHaveBeenCalled();
    },
  );

  it("does not show on the next day that the setup of the day before failed", async () => {
    const day = openExecute();
    const { container } = await day.pane;
    vi.spyOn(console, "warn").mockImplementation(() => {});
    let answer: () => void = () => {};
    vi.mocked(todayFinalizeSetup).mockImplementationOnce(
      () => new Promise((_, reject) => (answer = () => reject(new Error("late failure")))),
    );
    let setup: Promise<unknown> = Promise.resolve();
    await act(async () => {
      setup = syncPanel.finalizeSetup!({ logicalDay: SNAPSHOT.logicalDay } as SetupRequest);
    });
    day.change({ logicalDay: "2026-07-22", revision: "rev-20" });
    await act(async () => void (await syncPanel.reload!()));
    await act(async () => {
      answer();
      await setup;
    });
    expect(container.textContent).not.toContain("late failure");
    vi.mocked(console.warn).mockRestore();
  });

  it("does not finish a setup of the workspace that was left", async () => {
    const { root } = await openExecute().pane;
    const finalizeOfFirst = syncPanel.finalizeSetup!;
    await act(async () => {
      root.render(
        <LocaleContext.Provider
          value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
        >
          <TodayPane
            route="execute"
            onRouteChange={() => {}}
            workPath="/tmp/other"
            effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
            onOpenTasksMode={() => {}}
          />
        </LocaleContext.Provider>,
      );
    });
    await act(async () => {
      expect(await finalizeOfFirst({ logicalDay: SNAPSHOT.logicalDay } as SetupRequest)).toBeNull();
    });
    expect(todayFinalizeSetup).not.toHaveBeenCalled();
  });

  it.each(["before", "during"])(
    "does not try a plan edit again in the workspace that was left %s the reload of the conflict",
    async (moment) => {
      const day = openExecute();
      const { root } = await day.pane;
      const stored = vi.mocked(todayOpen).getMockImplementation()!;
      let answer: () => void = () => {};
      const held = () => new Promise<void>((resolve) => (answer = resolve));
      vi.mocked(todayMutate).mockImplementationOnce(async () => {
        if (moment === "before") await held();
        throw new IpcError({ code: "today_conflict", message: "changed" });
      });
      if (moment === "during") {
        vi.mocked(todayOpen).mockImplementationOnce(async (...args) => {
          await held();
          return stored(...args);
        });
      }
      let edit: Promise<TodaySnapshot | null> = Promise.resolve(null);
      await act(async () => void (edit = syncPanel.mutate!(addWarning("a"))));
      await act(async () => {
        root.render(
          <LocaleContext.Provider
            value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
          >
            <TodayPane
              route="execute"
              onRouteChange={() => {}}
              workPath="/tmp/other"
              effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
              onOpenTasksMode={() => {}}
            />
          </LocaleContext.Provider>,
        );
      });
      vi.mocked(todayOpen).mockClear();
      await act(async () => {
        answer();
        expect(await edit).toBeNull();
      });
      expect(sentWarnings()).toEqual([["/tmp/work", "rev-1", ["a"]]]);
      expect(todayOpen).not.toHaveBeenCalled();
    },
  );

  it("does not open the workspace of an old reload after a change of workspace", async () => {
    vi.mocked(todayOpen).mockResolvedValue({ ...SNAPSHOT, dayState: "executing", route: "execute" });
    const { root } = await renderPane({ route: "execute", workPath: "/tmp/work" });
    const reloadOfFirst = syncPanel.reload!;
    const mutateOfFirst = syncPanel.mutate!;
    await act(async () => {
      root.render(
        <LocaleContext.Provider
          value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
        >
          <TodayPane
            route="execute"
            onRouteChange={() => {}}
            workPath="/tmp/other"
            effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
            onOpenTasksMode={() => {}}
          />
        </LocaleContext.Provider>,
      );
    });
    vi.mocked(todayOpen).mockClear();
    await act(async () => {
      expect(await reloadOfFirst()).toBeNull();
      expect(await mutateOfFirst({ type: "setBrainDump", brainDump: "a" })).toBeNull();
    });
    expect(todayOpen).not.toHaveBeenCalled();
    expect(todayMutate).not.toHaveBeenCalled();

    await act(async () => {
      await syncPanel.reload!();
    });
    expect(vi.mocked(todayOpen).mock.calls.map(([path]) => path)).toEqual(["/tmp/other"]);
  });

  it.each([
    ["calendar", "today.calendar.publishSelected"],
    ["execute", "today.calendar.publishNow"],
  ] as const)(
    "keeps the result of a publish out of another workspace (%s)",
    async (route, label) => {
      const itemRef = { kind: "task", taskId: "t1" };
      vi.mocked(todayOpen).mockResolvedValue({
        ...SNAPSHOT,
        dayState: "executing",
        route: "execute",
        plan: {
          top: [
            {
              itemRef,
              titleSnapshot: "회의",
              lane: "top",
              order: 0,
              proposedBlock: {
                startIso: "2026-07-21T10:00:00+09:00",
                endIso: "2026-07-21T11:00:00+09:00",
              },
              calendarSync: { status: "selected", destination: null },
            },
          ],
          flexible: [],
          overflow: [],
        },
      } as unknown as TodaySnapshot);
      const refusal = translate("ko", "today.calendar.publishStopped", {
        error: "Maru cannot read .maru/today/2026-07-21.inserts.json",
      });
      const publish = (container: HTMLElement) => {
        const text = translate("ko", label, { count: 1 });
        [...container.querySelectorAll("button")]
          .find((entry) => entry.textContent?.includes(text))!
          .click();
      };
      const show = (workPath: string) =>
        act(async () =>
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
                onRouteChange={() => {}}
                workPath={workPath}
                effectiveSettings={DEFAULT_MARU_SETTINGS.tasks}
                onOpenTasksMode={() => {}}
              />
            </LocaleContext.Provider>,
          ),
        );
      const { container, root } = await renderPane({ route, workPath: "/tmp/work" });

      const error = "today_inserts_unreadable: Maru cannot read .maru/today/2026-07-21.inserts.json";
      vi.mocked(todayCalendarPublish).mockRejectedValueOnce(error);
      await act(async () => publish(container));
      expect(container.textContent).toContain(refusal);
      await show("/tmp/other");
      expect(container.textContent).not.toContain(refusal);

      // A run that ends after the change of workspace.
      let fail!: (reason: unknown) => void;
      vi.mocked(todayCalendarPublish).mockReturnValueOnce(
        new Promise((_, reject) => {
          fail = reject;
        }),
      );
      await act(async () => publish(container));
      await show("/tmp/work");
      await act(async () => fail(error));
      expect(todayCalendarPublish).toHaveBeenCalledTimes(2);
      expect(container.textContent).not.toContain(refusal);
    },
  );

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
