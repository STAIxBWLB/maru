// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleContext, t as translate } from "../../lib/i18n";
import "../../lib/i18n/testing";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import type {
  CaptureCandidate,
  DailyPlanItem,
  DailyPlanV1,
  PlanItemRef,
  TodayMutation,
  TodayNotes,
  TodaySnapshot,
} from "../../lib/today";
import type { TodayContextValue } from "./todayContext";
import { TodayContext } from "./todayContext";
import { queuedMutate } from "./queuedMutate.testing";
import { TodayPrepare } from "./TodayPrepare";

vi.mock("../../lib/api", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/api")>();
  return {
    ...original,
    scanTaskNotes: vi.fn(),
    readTaskMetadata: vi.fn(),
  };
});

vi.mock("../../lib/todayCapture", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/todayCapture")>();
  return {
    ...original,
    buildCaptureCandidates: vi.fn(),
  };
});

vi.mock("../../lib/maruDir", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/maruDir")>();
  return {
    ...original,
    writeRecoveryCopy: vi.fn(async () => "/recovery/copy.txt"),
  };
});

vi.mock("../../lib/today", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/today")>()),
  taskTransition: vi.fn(),
  readTodayNotes: vi.fn(),
}));

import { readTodayNotes, taskTransition } from "../../lib/today";
import { todayNotes, type FixtureRow } from "../../lib/testing/todayNotes";
import { IpcError } from "../../lib/ipcError";
import { readTaskMetadata, scanTaskNotes } from "../../lib/api";
import { writeRecoveryCopy } from "../../lib/maruDir";
import { flushPendingSavesForQuit, type QuitFlushOutcome } from "../../lib/teardownSave";
import { buildCaptureCandidates } from "../../lib/todayCapture";
import { requestsChanged } from "../../lib/todaySyncStore";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function planItem(ref: PlanItemRef, order: number, estimateMinutes: number): DailyPlanItem {
  return {
    itemRef: ref,
    lane: "top",
    order,
    outcome: null,
    estimateMinutes,
    estimateProvisional: false,
    pinned: false,
    proposedBlock: null,
    calendarSync: { status: "none" },
  };
}

const PLAN: DailyPlanV1 = {
  logicalDay: "2026-07-21",
  inputRevision: "rev-1",
  top: [
    planItem({ kind: "task", taskId: "t1" }, 0, 120),
    planItem({ kind: "task", taskId: "t2" }, 1, 90),
    planItem({ kind: "task", taskId: "t3" }, 2, 60),
  ],
  flexible: [],
  overflow: [],
  reasons: [],
  warnings: [],
};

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
  plan: PLAN,
  yesterday: [
    { taskId: "y1", title: "완료된 일", status: "done" },
    { taskId: "y2", title: "진행 중인 일", status: "in-progress", progress: 40 },
    { taskId: "y3", title: "이월된 일", status: "todo", resolution: null },
  ],
  capacity: null,
  carryovers: [],
  sources: [],
  unconfirmedContent: false,
};

function candidate(
  captureId: string,
  provider: string,
  title: string,
  confidence: CaptureCandidate["confidence"],
): CaptureCandidate {
  return {
    captureId,
    provider,
    providerItemId: captureId,
    fingerprint: `fp-${captureId}`,
    confidence,
    category: "action",
    title,
    summary: `${title} 요약`,
    dueDate: null,
    estimateMinutes: 30,
    project: null,
    reason: "action_requested",
    receivedAt: "2026-07-20T21:14:00+09:00",
  };
}

const CANDIDATES: CaptureCandidate[] = [
  candidate("c1", "gws", "공유대학 예산안 검토 요청", "high"),
  candidate("c2", "gws", "사업계획서 초안 확인 부탁", "high"),
  candidate("c3", "telegram", "연구계약서 검토 회신", "high"),
  candidate("c4", "kakao", "인사팀 근무제도 안내", "medium"),
];

function noteRow(taskId: string, over: Partial<FixtureRow> = {}): FixtureRow {
  return {
    path: `/tmp/work/tasks/active/${taskId}.md`, relPath: `tasks/active/${taskId}.md`,
    fileName: `${taskId}.md`, bucket: "active", sizeBytes: 10, updatedAt: null,
    revision: "displayed", frontmatter: { taskId, title: "검토" }, ...over,
  };
}

const YESTERDAY_ROWS: FixtureRow[] = [
  noteRow("y1", { frontmatter: { taskId: "y1", title: "완료된 일", status: "done" } }),
  noteRow("y2", { frontmatter: { taskId: "y2", title: "진행 중인 일" } }),
  noteRow("y3", { frontmatter: { taskId: "y3", title: "이월된 일" } }),
];

interface RenderResult {
  container: HTMLElement;
  root: ReturnType<typeof createRoot>;
  mutate: ReturnType<typeof vi.fn<(mutation: TodayMutation) => Promise<TodaySnapshot | null>>>;
  finalizeSetup: ReturnType<typeof vi.fn>;
  onNavigate: ReturnType<typeof vi.fn>;
  /** Renders a later snapshot. */
  show: (next: TodaySnapshot | null, workPath?: string) => Promise<void>;
  /** A later snapshot that is stored, but not rendered yet. */
  stored: (next: TodaySnapshot) => void;
}

const roots: Root[] = [];

async function renderPrepare(
  snapshot: TodaySnapshot = SNAPSHOT,
  mutate: RenderResult["mutate"] = vi.fn(async () => ({ ...snapshot, revision: "rev-2" })),
  reload: TodayContextValue["reload"] = async () => snapshot,
): Promise<RenderResult> {
  const finalizeSetup = vi.fn(async () => ({
    snapshot: {
      ...snapshot,
      dayState: "planned" as const,
      stage: "execute" as const,
      route: "execute" as const,
      revision: "rev-final",
    },
    materialized: [],
    replayed: false,
  }));
  const onNavigate = vi.fn();
  const queue = queuedMutate(snapshot, mutate);
  const contextValue: TodayContextValue = {
    workPath: "/tmp/work",
    settings: { ...DEFAULT_MARU_SETTINGS.tasks.today, autoPlan: false },
    timezone: "Asia/Seoul",
    snapshot,
    loading: false,
    mutate: queue.mutate,
    reload,
    finalizeSetup,
  };
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  roots.push(root);
  let shownPath = contextValue.workPath;
  const show = (next: TodaySnapshot | null, workPath = contextValue.workPath) => act(async () => {
    queue.shown(next, workPath !== shownPath);
    shownPath = workPath;
    root.render(
      <LocaleContext.Provider
        value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
      >
        <TodayContext.Provider value={{ ...contextValue, workPath, snapshot: next }}>
          <TodayPrepare onNavigate={onNavigate} />
        </TodayContext.Provider>
      </LocaleContext.Provider>,
    );
  });
  await show(snapshot);
  return { container, root, mutate, finalizeSetup, onNavigate, show, stored: queue.shown };
}

function typeText(el: HTMLTextAreaElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
  setter.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

function sleep(ms: number) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function buttonByLabel(container: HTMLElement, label: string): HTMLButtonElement | undefined {
  return Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
    (button) => button.getAttribute("aria-label") === label,
  );
}

describe("TodayPrepare", () => {
  beforeEach(() => {
    Element.prototype.scrollIntoView = vi.fn();
    vi.mocked(buildCaptureCandidates).mockResolvedValue(CANDIDATES);
    vi.mocked(scanTaskNotes).mockResolvedValue([]);
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(YESTERDAY_ROWS));
  });

  afterEach(async () => {
    for (const root of roots.splice(0)) await unmountReactRoot(root);
    vi.clearAllMocks();
    document.body.innerHTML = "";
  });

  it("updates the brain dump text and counter while typing, then autosaves", async () => {
    const { container, mutate } = await renderPrepare();
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "할 일 메모");
    });
    expect(textarea.value).toBe("할 일 메모");
    expect(container.querySelector(".today-braindump-counter")?.textContent).toBe("6/2000");
    await act(async () => {
      await sleep(900);
    });
    expect(mutate).toHaveBeenCalledWith({ type: "setBrainDump", brainDump: "할 일 메모" });
  });

  it("saves a pending brain dump edit made just before Prepare unmounts", async () => {
    const { container, mutate, root } = await renderPrepare();
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "닫기 직전 메모");
    });
    await act(async () => {
      root.unmount();
      await sleep(0);
    });
    expect(mutate).toHaveBeenCalledWith({ type: "setBrainDump", brainDump: "닫기 직전 메모" });
  });

  it("keeps a scheduled autosave whose workspace changed before it drains as a recovery copy in the old workspace (review finding #5, #369)", async () => {
    vi.mocked(writeRecoveryCopy).mockClear();
    const mutate = vi.fn<(mutation: TodayMutation) => Promise<TodaySnapshot | null>>(
      async () => ({ ...SNAPSHOT, revision: "rev-2" }),
    );
    // TodayPane clears the snapshot on every workPath change, so B has none
    // until its own load resolves (and never, if Today is off there).
    const contextValueFor = (workPath: string): TodayContextValue => ({
      workPath,
      settings: { ...DEFAULT_MARU_SETTINGS.tasks.today, autoPlan: false },
      timezone: "Asia/Seoul",
      snapshot: workPath === "/tmp/workspace-a" ? SNAPSHOT : null,
      loading: false,
      mutate: queuedMutate(SNAPSHOT, mutate).mutate,
      reload: async () => SNAPSHOT,
      finalizeSetup: vi.fn(async () => ({ snapshot: SNAPSHOT, materialized: [], replayed: false })),
    });
    const onNavigate = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    roots.push(root);
    const renderWithWorkPath = (workPath: string) =>
      act(async () => {
        root.render(
          <LocaleContext.Provider
            value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
          >
            <TodayContext.Provider value={contextValueFor(workPath)}>
              <TodayPrepare onNavigate={onNavigate} />
            </TodayContext.Provider>
          </LocaleContext.Provider>,
        );
      });

    await renderWithWorkPath("/tmp/workspace-a");
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "workspace a 메모");
    });

    // The workspace switches before the 800ms debounce drains — same
    // TodayPrepare instance, matching TodayPane.tsx's real non-remount
    // behavior (only its context value's workPath changes, not a remount).
    await renderWithWorkPath("/tmp/workspace-b");

    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      await act(async () => {
        await sleep(900);
      });

      // The stale edit must never be applied against the new workspace.
      expect(mutate).not.toHaveBeenCalled();

      await act(async () => {
        root.unmount();
        await sleep(0);
      });

      // The edit is not dropped either: it lands as one recovery copy in the
      // workspace it was typed in, never in the new one.
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(1);
      expect(writeRecoveryCopy).toHaveBeenCalledWith(
        "/tmp/workspace-a",
        `today-brain-dump-${SNAPSHOT.logicalDay}.txt`,
        "workspace a 메모",
        translate("ko", "today.prepare.braindump.workspaceChanged"),
      );
    } finally {
      errorSpy.mockRestore();
    }
  });

  it("reports a genuine same-workspace save failure immediately, and not again at teardown (#381)", async () => {
    vi.mocked(writeRecoveryCopy).mockClear();
    const { container, mutate, root } = await renderPrepare();
    mutate.mockResolvedValue(null);
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "저장 실패 메모");
    });

    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      await act(async () => {
        await sleep(900);
      });
      expect(mutate).toHaveBeenCalledWith({ type: "setBrainDump", brainDump: "저장 실패 메모" });

      // The failure surfaces as soon as the debounced save drains: one
      // recovery copy in the same workspace, with the usual notice and log.
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(1);
      expect(writeRecoveryCopy).toHaveBeenCalledWith(
        "/tmp/work",
        `today-brain-dump-${SNAPSHOT.logicalDay}.txt`,
        "저장 실패 메모",
        translate("ko", "today.prepare.braindump.saveFailed"),
      );
      const teardownFailureLogs = errorSpy.mock.calls.filter(
        (call) => typeof call[0] === "string" && call[0].includes("teardown save failed"),
      );
      expect(teardownFailureLogs.length).toBeGreaterThan(0);

      await act(async () => {
        root.unmount();
        await sleep(0);
      });

      // The value was settled by the immediate report, so the teardown settle
      // finds nothing pending and must not report a second copy.
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(1);
    } finally {
      errorSpy.mockRestore();
    }
  });

  it("keeps the failed value pending when the recovery copy itself cannot be written, so teardown retries instead of reporting clean (#381 review)", async () => {
    vi.mocked(writeRecoveryCopy).mockReset();
    vi.mocked(writeRecoveryCopy).mockRejectedValue(new Error("disk full (copy)"));
    const { container, mutate, root } = await renderPrepare();
    mutate.mockResolvedValue(null);
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "복구 불가 메모");
    });

    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      await act(async () => {
        await sleep(900);
      });

      // The failure is still reported immediately (notice + log + copy
      // attempt), but with no recovery file on disk the saver's pending slot
      // is the last copy of the text, so the value must not be cleared.
      expect(mutate).toHaveBeenCalledTimes(1);
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(1);
      const noCopyLogs = errorSpy.mock.calls.filter(
        (call) => typeof call[0] === "string" && call[0].includes("recovery copy failed"),
      );
      expect(noCopyLogs.length).toBeGreaterThan(0);

      await act(async () => {
        root.unmount();
        await sleep(0);
      });

      // The teardown settle found the value still pending and retried the
      // save (mutate ×2, copy attempt ×2 inside save); when that settlement
      // also failed, settleTeardownSave made its own report (copy attempt
      // ×3). Nothing was silently discarded.
      expect(mutate).toHaveBeenCalledTimes(2);
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(3);
    } finally {
      errorSpy.mockRestore();
      vi.mocked(writeRecoveryCopy).mockReset();
      vi.mocked(writeRecoveryCopy).mockResolvedValue("/recovery/copy.txt");
      // The text still waits for the quit, which writes the copy now.
      await flushPendingSavesForQuit();
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(1);
    }
  });

  describe("a brain dump of another workspace or day", () => {
    const nextDay: TodaySnapshot = { ...SNAPSHOT, logicalDay: "2026-07-22", revision: "rev-20" };
    const editor = (container: HTMLElement) =>
      container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    const type = (container: HTMLElement, value: string) =>
      act(async () => typeText(editor(container), value));
    /** Ends every save that waits, as quitting the app does. */
    const quit = async () => {
      let outcome: QuitFlushOutcome | undefined;
      await act(async () => void (outcome = await flushPendingSavesForQuit()));
      return outcome?.kind;
    };
    const copies = () =>
      vi.mocked(writeRecoveryCopy).mock.calls.map(([path, file, text]) => [path, file, text]);
    beforeEach(() => {
      vi.mocked(writeRecoveryCopy).mockReset().mockResolvedValue("/recovery/copy.txt");
      vi.spyOn(console, "error").mockImplementation(() => {});
    });
    afterEach(() => vi.mocked(console.error).mockRestore());

    it("stays pending on quit until its recovery copy is written", async () => {
      let refuse: () => void = () => {};
      const { container, show } = await renderPrepare(
        SNAPSHOT,
        vi.fn(() => new Promise<null>((resolve) => (refuse = () => resolve(null)))),
      );
      vi.mocked(writeRecoveryCopy).mockRejectedValue(new Error("disk full"));
      await type(container, "메모 A");
      await act(async () => sleep(900));
      await show(SNAPSHOT, "/tmp/other");
      await act(async () => refuse());

      expect(await quit()).toBe("failed");
      expect(await quit()).toBe("failed");
      vi.mocked(writeRecoveryCopy).mockClear().mockResolvedValue("/recovery/copy.txt");
      expect(await quit()).toBe("clean");
      expect(copies()).toEqual([["/tmp/work", "today-brain-dump-2026-07-21.txt", "메모 A"]]);
    });

    it.each([
      ["workspace", SNAPSHOT, "/tmp/other"],
      ["day", nextDay, "/tmp/work"],
    ])("leaves the editor with its %s and is kept as a copy", async (_what, next, workPath) => {
      const { container, mutate, show } = await renderPrepare();
      await type(container, "메모 A");
      await show(next, workPath);
      expect(editor(container).value).toBe("");
      expect(await quit()).toBe("clean");
      expect(mutate).not.toHaveBeenCalled();
      expect(copies()).toEqual([["/tmp/work", "today-brain-dump-2026-07-21.txt", "메모 A"]]);
    });

    it.each([
      ["workspace", SNAPSHOT, "/tmp/other"],
      ["day", nextDay, "/tmp/work"],
    ])("is not replaced by typing in the next %s", async (_what, next, workPath) => {
      const { container, mutate, show } = await renderPrepare();
      vi.mocked(writeRecoveryCopy).mockRejectedValue(new Error("disk full"));
      await type(container, "메모 A");
      await show(next, workPath);
      await type(container, "메모 B");
      vi.mocked(writeRecoveryCopy).mockClear().mockResolvedValue("/recovery/copy.txt");
      expect(await quit()).toBe("clean");
      expect(copies()).toEqual([["/tmp/work", "today-brain-dump-2026-07-21.txt", "메모 A"]]);
      expect(vi.mocked(mutate).mock.calls).toEqual([[{ type: "setBrainDump", brainDump: "메모 B" }]]);
    });

    it("waits for the quit when Prepare is left without a copy", async () => {
      const { container, root } = await renderPrepare(SNAPSHOT, vi.fn(async () => null));
      vi.mocked(writeRecoveryCopy).mockRejectedValue(new Error("disk full"));
      await type(container, "메모 A");
      await act(async () => root.unmount());
      expect(await quit()).toBe("failed");
      vi.mocked(writeRecoveryCopy).mockClear().mockResolvedValue("/recovery/copy.txt");
      expect(await quit()).toBe("clean");
      expect(copies()).toEqual([["/tmp/work", "today-brain-dump-2026-07-21.txt", "메모 A"]]);
    });

    it("does not say saved in the next workspace when it is saved late", async () => {
      let accept: () => void = () => {};
      const { container, show } = await renderPrepare(
        SNAPSHOT,
        vi.fn(() => new Promise<TodaySnapshot>((resolve) => (accept = () => resolve(SNAPSHOT)))),
      );
      await type(container, "메모 A");
      await act(async () => sleep(900));
      await show(SNAPSHOT, "/tmp/other");
      await act(async () => accept());
      expect(container.textContent).not.toContain(translate("ko", "today.prepare.braindump.saved"));
      expect(container.textContent).not.toContain(translate("ko", "today.prepare.braindump.saving"));
      expect(copies()).toEqual([]);
    });

    it("leaves the saved status of the next workspace when it fails late", async () => {
      const answers: ((next: TodaySnapshot | null) => void)[] = [];
      const { container, show } = await renderPrepare(
        SNAPSHOT,
        vi.fn(() => new Promise<TodaySnapshot | null>((resolve) => answers.push(resolve))),
      );
      await type(container, "메모 A");
      await act(async () => sleep(900));
      await show(SNAPSHOT, "/tmp/other");
      await type(container, "메모 B");
      await act(async () => sleep(900));
      expect(answers).toHaveLength(2);
      await act(async () => answers[1](SNAPSHOT));
      const saved = translate("ko", "today.prepare.braindump.saved");
      expect(container.textContent).toContain(saved);
      await act(async () => answers[0](null));
      expect(container.textContent).toContain(saved);
      expect(copies()).toEqual([["/tmp/work", "today-brain-dump-2026-07-21.txt", "메모 A"]]);
    });

    it("does not say saving on the next day when its save starts late", async () => {
      const answers: ((next: TodaySnapshot | null) => void)[] = [];
      const { container, show } = await renderPrepare(
        SNAPSHOT,
        vi.fn(() => new Promise<TodaySnapshot | null>((resolve) => answers.push(resolve))),
      );
      await type(container, "메모 A");
      await act(async () => sleep(900));
      await type(container, "메모 A2");
      await act(async () => sleep(900));
      await show(nextDay);
      await act(async () => answers[0](SNAPSHOT));
      expect(container.textContent).not.toContain(translate("ko", "today.prepare.braindump.saving"));
      await act(async () => answers[1](SNAPSHOT));
    });

    it("is kept as a copy when its workspace has no day any more", async () => {
      const { container, show } = await renderPrepare();
      await type(container, "메모 A");
      await show(null);
      expect(await quit()).toBe("clean");
      expect(copies()).toEqual([["/tmp/work", "today-brain-dump-2026-07-21.txt", "메모 A"]]);
    });
  });

  it("keeps a failed save's text as a recovery copy in its own workspace when a switch and new typing follow (#381)", async () => {
    vi.mocked(writeRecoveryCopy).mockClear();
    const mutate = vi.fn<(mutation: TodayMutation) => Promise<TodaySnapshot | null>>(
      async () => null,
    );
    // TodayPane clears the snapshot on every workPath change, so B has none
    // until its own load resolves (and never, if Today is off there).
    const contextValueFor = (workPath: string): TodayContextValue => ({
      workPath,
      settings: { ...DEFAULT_MARU_SETTINGS.tasks.today, autoPlan: false },
      timezone: "Asia/Seoul",
      snapshot: workPath === "/tmp/workspace-a" ? SNAPSHOT : null,
      loading: false,
      mutate: queuedMutate(SNAPSHOT, mutate).mutate,
      reload: async () => SNAPSHOT,
      finalizeSetup: vi.fn(async () => ({ snapshot: SNAPSHOT, materialized: [], replayed: false })),
    });
    const onNavigate = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    roots.push(root);
    const renderWithWorkPath = (workPath: string) =>
      act(async () => {
        root.render(
          <LocaleContext.Provider
            value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
          >
            <TodayContext.Provider value={contextValueFor(workPath)}>
              <TodayPrepare onNavigate={onNavigate} />
            </TodayContext.Provider>
          </LocaleContext.Provider>,
        );
      });

    await renderWithWorkPath("/tmp/workspace-a");
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "workspace a 메모");
    });

    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      // The autosave in A drains and fails; the failure is reported at once.
      await act(async () => {
        await sleep(900);
      });
      expect(mutate).toHaveBeenCalledTimes(1);
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(1);
      expect(writeRecoveryCopy).toHaveBeenCalledWith(
        "/tmp/workspace-a",
        `today-brain-dump-${SNAPSHOT.logicalDay}.txt`,
        "workspace a 메모",
        translate("ko", "today.prepare.braindump.saveFailed"),
      );

      // The workspace switches — same TodayPrepare instance, matching
      // TodayPane.tsx's real non-remount behavior — and the user types in B.
      // Before the fix, this schedule() silently replaced the still-pending
      // failed value from A and its text was lost with no copy anywhere.
      await renderWithWorkPath("/tmp/workspace-b");
      await act(async () => {
        typeText(textarea, "workspace b 메모");
      });
      await act(async () => {
        await sleep(900);
      });

      await act(async () => {
        root.unmount();
        await sleep(0);
      });

      // A's text survives as exactly one recovery copy in A; B's typing never
      // reaches mutate (B has no snapshot) and triggers no further report.
      expect(writeRecoveryCopy).toHaveBeenCalledTimes(1);
      expect(mutate).toHaveBeenCalledTimes(1);
      expect(mutate).not.toHaveBeenCalledWith(
        expect.objectContaining({ brainDump: expect.stringContaining("workspace b") }),
      );
    } finally {
      errorSpy.mockRestore();
    }
  });

  it("hard-caps the brain dump at 2000 characters", async () => {
    const { container } = await renderPrepare();
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "가".repeat(2100));
    });
    expect(textarea.value.length).toBe(2000);
    expect(container.querySelector(".today-braindump-counter")?.textContent).toBe("2000/2000");
  });

  it("enables undo only after a save lands, then disables it when the backend reports nothing to undo", async () => {
    const { container, mutate } = await renderPrepare();
    const undo = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
      b.textContent?.includes(translate("ko", "today.prepare.braindump.undo")),
    )!;
    // Fresh session: nothing to undo yet.
    expect(undo.disabled).toBe(true);
    const textarea = container.querySelector<HTMLTextAreaElement>(".today-braindump-textarea")!;
    await act(async () => {
      typeText(textarea, "메모");
      await sleep(900);
    });
    expect(undo.disabled).toBe(false);
    mutate.mockResolvedValueOnce(null);
    await act(async () => {
      undo.click();
    });
    expect(mutate).toHaveBeenCalledWith({ type: "undo" });
    expect(undo.disabled).toBe(true);
  });

  it("renders capture rows with filter chips derived from the candidates", async () => {
    const { container } = await renderPrepare();
    const chips = Array.from(container.querySelectorAll(".today-chip")).map(
      (chip) => chip.textContent ?? "",
    );
    expect(chips.some((text) => text.includes("Gmail") && text.includes("2"))).toBe(true);
    expect(chips.some((text) => text.includes("Telegram") && text.includes("1"))).toBe(true);
    const rows = container.querySelectorAll(".today-capture-list > .today-capture-row");
    expect(rows).toHaveLength(3); // high-confidence only; medium stays under 제안
    expect(container.textContent).toContain("공유대학 예산안 검토 요청");
  });

  it("filters capture rows when a source chip is selected", async () => {
    const { container } = await renderPrepare();
    const telegramChip = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".today-chip"),
    ).find((chip) => chip.textContent?.includes("Telegram"))!;
    await act(async () => {
      telegramChip.click();
    });
    const rows = container.querySelectorAll(".today-capture-list > .today-capture-row");
    expect(rows).toHaveLength(1);
    expect(container.textContent).toContain("연구계약서 검토 회신");
    expect(container.textContent).not.toContain("공유대학 예산안 검토 요청");
  });

  it("issues a setPlan mutation with the capture ref on add-to-today", async () => {
    const { container, mutate } = await renderPrepare();
    const add = buttonByLabel(container, translate("ko", "today.capture.action.add"))!;
    await act(async () => {
      add.click();
    });
    const setPlan = mutate.mock.calls
      .map(([mutation]) => mutation)
      .find((mutation) => mutation.type === "setPlan");
    expect(setPlan).toBeDefined();
    const flexible = (setPlan as { plan: DailyPlanV1 }).plan.flexible;
    expect(
      flexible.some(
        (item) => item.itemRef.kind === "capture" && item.itemRef.captureId === "c1",
      ),
    ).toBe(true);
  });

  it("announces the new rank in the live region on keyboard-style reorder", async () => {
    const { container, mutate } = await renderPrepare();
    const moveDown = Array.from(
      container.querySelectorAll<HTMLButtonElement>("button"),
    ).filter((b) => b.getAttribute("aria-label") === translate("ko", "today.top3.moveDown"))[0];
    await act(async () => {
      moveDown.click();
    });
    const live = container.querySelector('[aria-live="polite"]');
    expect(live?.textContent).toContain("2번째로 이동");
    const setPlan = mutate.mock.calls
      .map(([mutation]) => mutation)
      .find((mutation) => mutation.type === "setPlan");
    const top = (setPlan as { plan: DailyPlanV1 }).plan.top;
    expect(top[0].itemRef).toEqual({ kind: "task", taskId: "t2" });
    expect(top[1].itemRef).toEqual({ kind: "task", taskId: "t1" });
  });

  it("rejects adding a 4th Top 3 item with a warning", async () => {
    const { container, mutate } = await renderPrepare();
    const addButton = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent?.includes(translate("ko", "today.top3.addOutcome")),
    )!;
    await act(async () => {
      addButton.click();
    });
    // The warning states the configured capacity, so it has to be interpolated
    // with the same value the component renders.
    expect(container.textContent).toContain(
      translate("ko", "today.top3.maxWarning", { count: 3 }),
    );
    expect(container.querySelector(".today-top3-addform")).toBeNull();
    expect(mutate).not.toHaveBeenCalledWith(
      expect.objectContaining({ type: "setPlan", plan: expect.objectContaining({}) }),
    );
  });

  it("fires applyYesterdayDecision from the carryover row actions", async () => {
    const { container, mutate } = await renderPrepare();
    const carryoverRow = Array.from(
      container.querySelectorAll<HTMLElement>(".today-yesterday-row"),
    ).find((row) => row.textContent?.includes("이월된 일"))!;
    const menuButton = carryoverRow.querySelector<HTMLButtonElement>(
      'button[aria-label="이월 작업 동작"]',
    )!;
    await act(async () => {
      menuButton.click();
    });
    const flexibleButton = Array.from(
      carryoverRow.querySelectorAll<HTMLButtonElement>("button"),
    ).find((button) =>
      button.textContent?.includes(
        translate("ko", "today.yesterday.decision.flexible"),
      ),
    )!;
    await act(async () => {
      flexibleButton.click();
    });
    expect(mutate).toHaveBeenCalledWith({
      type: "applyYesterdayDecision",
      taskId: "y3",
      resolution: "flexible",
    });
  });

  it.each(["defer", "cancel"] as const)("keeps yesterday unresolved on a %s conflict", async decision => {
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([noteRow("y9", { bucketTargets: { archive: "task-2.md" } })]),
    );
    vi.mocked(taskTransition).mockRejectedValueOnce(new IpcError({ code: "task_conflict", message: "changed" }));
    const { container, mutate } = await renderPrepare({
      ...SNAPSHOT, yesterday: [{ taskId: "y9", title: "", status: "todo", resolution: null }],
    });
    const row = container.querySelector<HTMLElement>(".today-yesterday-row")!;
    await act(async () => row.querySelector<HTMLButtonElement>('button[aria-expanded]')!.click());
    const choice = Array.from(row.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'))
      .find(button => button.textContent?.includes(translate("ko", `today.yesterday.decision.${decision}`)))!;
    await act(async () => choice.click());
    expect(taskTransition).toHaveBeenCalledExactlyOnceWith("/tmp/work",
      expect.objectContaining({
        expectedTaskHash: "displayed", kind: decision,
        ...(decision === "cancel" ? { bucketTargets: { archive: "task-2.md" } } : {}),
      }));
    expect(container.textContent).toContain(translate("ko", "today.execute.conflict"));
    expect(mutate).not.toHaveBeenCalledWith(expect.objectContaining({ type: "applyYesterdayDecision" }));
  });

  it("defers yesterday's task with the revision that a send left in the note", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([noteRow("y9")]));
    const { container } = await renderPrepare({
      ...SNAPSHOT, yesterday: [{ taskId: "y9", title: "", status: "todo", resolution: null }],
    });
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([noteRow("y9", { revision: "sent-revision" })]),
    );
    await act(async () => requestsChanged("/tmp/work"));
    const item = container.querySelector<HTMLElement>(".today-yesterday-row")!;
    await act(async () => item.querySelector<HTMLButtonElement>("button[aria-expanded]")!.click());
    const choice = Array.from(item.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'))
      .find((button) => button.textContent?.includes(translate("ko", "today.yesterday.decision.defer")))!;
    await act(async () => choice.click());
    expect(taskTransition).toHaveBeenCalledWith("/tmp/work",
      expect.objectContaining({ kind: "defer", expectedTaskHash: "sent-revision" }));
  });

  const yesterdayOf = (...ids: string[]): TodaySnapshot => ({
    ...SNAPSHOT,
    yesterday: ids.map((taskId) => ({ taskId, title: taskId, status: "done", resolution: null })),
  });
  const rowOf = (container: HTMLElement, text: string) =>
    Array.from(container.querySelectorAll<HTMLElement>(".today-yesterday-row"))
      .find((row) => row.textContent?.includes(text))!;
  const openMenu = async (row: HTMLElement) => {
    await act(async () => row.querySelector<HTMLButtonElement>("button[aria-expanded]")!.click());
    return (decision: "today" | "defer" | "cancel" | "flexible" | "keepLater") =>
      Array.from(row.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')).find((button) =>
        button.textContent === translate("ko", `today.yesterday.decision.${decision}`))!;
  };

  const bulkButton = (
    container: HTMLElement,
    decision: "today" | "flexible" | "keepLater",
  ) =>
    Array.from(container.querySelectorAll<HTMLButtonElement>(".today-yesterday-bulk button"))
      .find((button) => button.textContent === translate("ko", `today.yesterday.decision.${decision}`))!;

  it("shows and opens in Top 3 the note that Rust names, not the one at its old path", async () => {
    const OLD = "tasks/active/alpha.md";
    const moved = {
      ...noteRow("alpha", { frontmatter: { title: "알파 작업", status: "done" } }),
      relPath: "tasks/archive/alpha.md",
      earlierPaths: [OLD],
    };
    const other = { ...noteRow("alpha", { frontmatter: { title: "다른 작업" } }), relPath: OLD };
    vi.mocked(scanTaskNotes).mockResolvedValue([other]);
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([other, moved]));
    vi.mocked(readTaskMetadata).mockReturnValue(new Promise(() => {}));
    const { container } = await renderPrepare({
      ...SNAPSHOT,
      plan: { ...PLAN, top: [planItem({ kind: "task", taskId: OLD }, 0, 30)] },
    });
    const top = container.querySelector(".today-panel-top3")!;
    expect(top.textContent).toContain("알파 작업");
    expect(top.textContent).not.toContain("다른 작업");
    await act(async () => buttonByLabel(container, translate("ko", "today.top3.editOutcome"))!.click());
    expect(vi.mocked(readTaskMetadata).mock.calls.map(([, path]) => path)).toEqual([moved.relPath]);
  });

  it("takes no other decision while the selected items are cancelled", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(
      ["y8", "y9"].map((id) => noteRow(id, { frontmatter: { taskId: id, title: id } })),
    ));
    let finishFirst: () => void = () => {};
    vi.mocked(taskTransition).mockImplementationOnce(
      () => new Promise((resolve) => (finishFirst = () => resolve({} as never))),
    );
    const { container, mutate } = await renderPrepare(yesterdayOf("y8", "y9"));
    for (const id of ["y8", "y9"]) {
      await act(async () => rowOf(container, id).querySelector<HTMLInputElement>("input")!.click());
    }
    const bulk = () =>
      Array.from(container.querySelectorAll<HTMLButtonElement>(".today-yesterday-bulk button"));
    const label = translate("ko", "today.yesterday.decision.cancel");
    await act(async () => bulk().find((button) => button.textContent === label)!.click());
    expect(bulk().every((button) => button.disabled)).toBe(true);
    const choice = await openMenu(rowOf(container, "y9"));
    expect(choice("keepLater").disabled).toBe(true);
    await act(async () => choice("keepLater").click());
    expect(mutate).not.toHaveBeenCalled();
    await act(async () => finishFirst());
    const decisions = mutate.mock.calls.map(([mutation]) => mutation)
      .filter((mutation) => mutation.type === "applyYesterdayDecision");
    expect(decisions).toEqual(
      ["y8", "y9"].map((taskId) => ({
        type: "applyYesterdayDecision", taskId, resolution: "cancel",
      })),
    );
    const after = await openMenu(rowOf(container, "y9"));
    expect(after("keepLater").disabled).toBe(false);
  });

  it.each(["today", "flexible"] as const)(
    "makes the first plan of the day for the choice %s, and a new automatic plan keeps it",
    async (decision) => {
      const first: TodaySnapshot = { ...SNAPSHOT, plan: null };
      // Three tasks that the planner puts before the carryover.
      vi.mocked(scanTaskNotes).mockResolvedValue([
        ...["n1", "n2", "n3"].map((id) =>
          noteRow(id, { frontmatter: { taskId: id, title: id, status: "in-progress" } })),
        noteRow("y3", { frontmatter: { taskId: "y3", title: "이월된 일" } }),
      ]);
      // As the backend: a decision writes no plan, `setPlan` writes the given one.
      const mutate: RenderResult["mutate"] = vi.fn(async (mutation) => ({
        ...first, revision: "rev-2", plan: mutation.type === "setPlan" ? mutation.plan : null,
      }));
      const { container, show } = await renderPrepare(first, mutate);
      const row = rowOf(container, "이월된 일");
      await act(async () => row.querySelector<HTMLButtonElement>("button[aria-expanded]")!.click());
      const text = translate("ko", `today.yesterday.decision.${decision}`);
      await act(async () =>
        Array.from(row.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'))
          .find((button) => button.textContent === text)!.click());
      const plans = () => mutate.mock.calls.flatMap(([mutation]) =>
        mutation.type === "setPlan" ? [mutation.plan] : []);
      const ids = (items: DailyPlanV1["top"]) =>
        items.map((item) => (item.itemRef.kind === "task" ? item.itemRef.taskId : "")).sort();
      const lane = decision === "today" ? "top" : "flexible";
      expect(plans()).toHaveLength(1);
      expect(ids(plans()[0][lane])).toEqual(["y3"]);

      await show({
        ...first,
        revision: "rev-2",
        plan: plans()[0],
        yesterday: first.yesterday.map((item) =>
          item.taskId === "y3" ? { ...item, resolution: decision } : item),
      });
      const autoPlan = translate("ko", "today.prepare.braindump.autoPlan");
      await act(async () =>
        Array.from(container.querySelectorAll<HTMLButtonElement>("button"))
          .find((button) => button.textContent?.includes(autoPlan))!.click());
      expect(plans()).toHaveLength(2);
      expect(ids(plans()[1][lane])).toContain("y3");
      expect(plans()[1].top).toHaveLength(3);
    },
  );

  it("lists no carryover and does not finish setup before the first answer", async () => {
    let answer: (notes: TodayNotes) => void = () => {};
    vi.mocked(readTodayNotes).mockReturnValue(new Promise((resolve) => (answer = resolve)));
    const { container } = await renderPrepare();
    const finish = container.querySelector<HTMLButtonElement>(".today-finish-setup")!;
    expect(container.querySelector(".today-yesterday-row")).toBeNull();
    expect(container.textContent).toContain(translate("ko", "today.notes.unread"));
    expect(finish.disabled).toBe(true);
    await act(async () => answer(todayNotes(YESTERDAY_ROWS)));
    expect(rowOf(container, "완료된 일").querySelector('input[type="checkbox"]')).toBeNull();
    expect(finish.disabled).toBe(false);
  });

  it("lists no carryover when the first read fails, and still lets setup finish", async () => {
    vi.mocked(readTodayNotes).mockRejectedValue(new Error("folder is locked"));
    const { container } = await renderPrepare();
    expect(container.querySelector(".today-yesterday-row")).toBeNull();
    expect(container.querySelector(".today-notice")!.textContent).toContain("folder is locked");
    const finish = container.querySelector<HTMLButtonElement>(".today-finish-setup")!;
    expect(finish.disabled).toBe(false);
    // What is done is not known, so every item without a decision counts.
    const count = SNAPSHOT.yesterday!.filter((item) => item.resolution == null).length;
    await act(async () => finish.click());
    expect(document.body.textContent).toContain(
      translate("ko", "today.preflight.description", { count }),
    );
  });

  it("offers no more items to load before the first answer", async () => {
    vi.mocked(readTodayNotes).mockReturnValue(new Promise(() => {}));
    const ids = Array.from({ length: 60 }, (_, index) => `many${index}`);
    const { container } = await renderPrepare(yesterdayOf(...ids));
    expect(container.querySelector(".today-yesterday-load-more")).toBeNull();
  });

  it("reads the notes again after a task was cancelled", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([noteRow("y9")]));
    const { container } = await renderPrepare(yesterdayOf("y9"));
    vi.mocked(taskTransition).mockImplementationOnce(async (workPath) => {
      requestsChanged(workPath); // as the real command does at every end
      return {} as Awaited<ReturnType<typeof taskTransition>>;
    });
    vi.mocked(readTodayNotes).mockClear();
    const choice = await openMenu(rowOf(container, "검토"));
    await act(async () => choice("cancel").click());
    expect(taskTransition).toHaveBeenCalled();
    expect(readTodayNotes).toHaveBeenCalled();
  });

  it("says that a task is closed already and reads the notes again", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([noteRow("y9")]));
    const { container, mutate } = await renderPrepare(yesterdayOf("y9"));
    vi.mocked(taskTransition).mockImplementationOnce(async (workPath) => {
      requestsChanged(workPath); // as the real command does at every end
      throw new IpcError({ code: "task_state_conflict", message: "the note is done" });
    });
    vi.mocked(readTodayNotes).mockClear();
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([noteRow("y9", { frontmatter: { taskId: "y9", title: "검토", status: "done" } })]),
    );
    const choice = await openMenu(rowOf(container, "검토"));
    await act(async () => choice("defer").click());
    expect(mutate).not.toHaveBeenCalled();
    expect(readTodayNotes).toHaveBeenCalled();
    expect(container.textContent).toContain(translate("ko", "today.yesterday.closed"));
    expect(rowOf(container, "검토").querySelector('input[type="checkbox"]')).toBeNull();
  });

  const PATH = "tasks/active/legacy.md";
  /** A note with a `taskId` that the day names by its path. */
  const legacy = noteRow("legacy", { frontmatter: { taskId: "task-1", title: "경로로 적힌 일" } });
  const plansOf = (mutate: RenderResult["mutate"]) =>
    mutate.mock.calls.flatMap(([mutation]) => (mutation.type === "setPlan" ? [mutation.plan] : []));
  const idsOf = (plan: DailyPlanV1) =>
    [...plan.top, ...plan.flexible, ...plan.overflow]
      .map((item) => (item.itemRef.kind === "task" ? item.itemRef.taskId : ""));
  /** As the backend: a plan is stored, and so is a decision. */
  const backend = (start: TodaySnapshot) => {
    let stored = start;
    const mutate: RenderResult["mutate"] = vi.fn(async (mutation) => {
      if (mutation.type === "setPlan") stored = { ...stored, plan: mutation.plan };
      if (mutation.type === "applyYesterdayDecision") {
        stored = {
          ...stored,
          yesterday: stored.yesterday.map((item) =>
            item.taskId === mutation.taskId ? { ...item, resolution: mutation.resolution } : item),
        };
      }
      return stored;
    });
    return { mutate, stored: () => stored };
  };
  const autoPlan = (container: HTMLElement) => act(async () =>
    Array.from(container.querySelectorAll<HTMLButtonElement>("button"))
      .find((button) =>
        button.textContent?.includes(translate("ko", "today.prepare.braindump.autoPlan")))!.click());

  it("plans a carryover once when its item has the path and its note a taskId", async () => {
    vi.mocked(scanTaskNotes).mockResolvedValue([legacy]);
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
    const start = { ...yesterdayOf(PATH), plan: null };
    const { mutate, stored } = backend(start);
    const { container, show } = await renderPrepare(start, mutate);
    const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
    await act(async () => choice("flexible").click());
    await show(stored());
    await autoPlan(container);
    expect(idsOf(stored().plan!)).toEqual([PATH]);
    await show(stored());
    await act(async () => container.querySelector<HTMLButtonElement>(".today-top3-add")!.click());
    expect(container.querySelector(".today-top3-addform")).not.toBeNull();
    expect(Array.from(container.querySelectorAll("option"), (option) => option.textContent))
      .not.toContain("경로로 적힌 일");
  });

  it("moves the item that the plan has under the taskId when the carryover names the path", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
    const start = {
      ...yesterdayOf(PATH),
      plan: { ...PLAN, top: [planItem({ kind: "task", taskId: "task-1" }, 0, 30)] },
    };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
    await act(async () => choice("flexible").click());
    expect(stored().plan!.top).toEqual([]);
    expect(idsOf(stored().plan!)).toEqual(["task-1"]);
  });

  it("makes no plan before the notes can be read", async () => {
    const other = noteRow("n1", { frontmatter: { taskId: "n1", title: "n1", status: "in-progress" } });
    // A new note at the path that an item of yesterday means as another note.
    const reused = noteRow("reused", { frontmatter: { title: "새 메모", status: "in-progress" } });
    vi.mocked(scanTaskNotes).mockResolvedValue([legacy, other, reused]);
    vi.mocked(readTodayNotes).mockRejectedValue(new Error("folder is locked"));
    const { container, mutate } = await renderPrepare({
      ...yesterdayOf(PATH, reused.relPath),
      plan: null,
    });
    await autoPlan(container);
    expect(plansOf(mutate)).toEqual([]);
    const add = container.querySelector<HTMLButtonElement>(".today-top3-add")!;
    expect(add.disabled).toBe(true);
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([legacy, other], { items: { [reused.relPath]: { state: "missing" } } }),
    );
    await autoPlan(container);
    // The first item still asks for a decision, and the path of the second names another note.
    expect(plansOf(mutate).map(idsOf)).toEqual([["n1"]]);
    await act(async () => requestsChanged("/tmp/work"));
    expect(add.disabled).toBe(false);
    await act(async () => add.click());
    const offered = Array.from(container.querySelectorAll("option"), (option) => option.textContent);
    expect(offered).toContain("n1");
    expect(offered).not.toContain("새 메모");
  });

  it.each(["cancel", "defer"] as const)(
    "says that a choice is not saved after the note was moved (%s)",
    async (resolution) => {
      const after = resolution === "cancel"
        ? noteRow("legacy", { bucket: "archive", frontmatter: { ...legacy.frontmatter, status: "cancelled" } })
        : legacy;
      const start = {
        ...yesterdayOf(PATH),
        plan: { ...PLAN, top: [planItem({ kind: "task", taskId: PATH }, 0, 30)] },
      };
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
      const real = backend(start);
      let failing = true;
      const mutate: RenderResult["mutate"] = vi.fn(async (mutation) =>
        (failing ? null : real.mutate(mutation)));
      vi.mocked(taskTransition).mockImplementation(async () => {
        vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([after]));
        return {} as never;
      });
      const { container } = await renderPrepare(start, mutate);
      const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
      await act(async () => choice(resolution).click());
      expect(container.textContent).toContain(translate("ko", "today.yesterday.saveFailed"));
      if (resolution === "cancel") {
        // The note is cancelled, so nothing is left to decide.
        expect(container.querySelectorAll(".today-yesterday-row")).toHaveLength(0);
        return;
      }
      failing = false;
      const again = await openMenu(rowOf(container, "경로로 적힌 일"));
      await act(async () => again(resolution).click());
      expect(real.stored().plan!.top).toEqual([]);
      expect(real.stored().yesterday[0].resolution).toBe("defer");
    },
  );

  it("does the rest of a choice whose plan was stored but not the decision", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
    const start = { ...yesterdayOf(PATH), plan: null };
    const real = backend(start);
    let failing = true;
    const mutate: RenderResult["mutate"] = vi.fn(async (mutation) =>
      (failing && mutation.type === "applyYesterdayDecision" ? null : real.mutate(mutation)));
    const { container, show } = await renderPrepare(start, mutate);
    for (const expected of [null, "flexible"]) {
      const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
      await act(async () => choice("flexible").click());
      expect(idsOf(real.stored().plan!)).toEqual([PATH]);
      expect(real.stored().yesterday[0].resolution).toBe(expected);
      await show(real.stored());
      failing = false;
    }
  });

  it("keeps the lane of a choice in a new automatic plan after Prepare was opened again", async () => {
    vi.mocked(scanTaskNotes).mockResolvedValue([
      ...["n1", "n2", "n3"].map((id) =>
        noteRow(id, { frontmatter: { taskId: id, title: id, status: "in-progress" } })),
      legacy,
    ]);
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
    const start = { ...yesterdayOf(PATH), plan: null };
    const { mutate, stored } = backend(start);
    const first = await renderPrepare(start, mutate);
    const row = rowOf(first.container, "경로로 적힌 일");
    await openMenu(row);
    await act(async () =>
      Array.from(row.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'))
        .find((button) => button.textContent === translate("ko", "today.yesterday.decision.today"))!
        .click());
    await unmountReactRoot(roots.pop()!);
    const again = await renderPrepare(stored(), mutate);
    await autoPlan(again.container);
    expect(stored().plan!.top.map((item) => item.itemRef)).toContainEqual({ kind: "task", taskId: PATH });
    expect(stored().plan!.top).toHaveLength(3);
  });

  it("leaves a carryover undecided and says so when the plan is not saved", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
    const start = yesterdayOf(PATH);
    const mutate: RenderResult["mutate"] = vi.fn(async (mutation) =>
      (mutation.type === "setPlan" ? null : start));
    const { container } = await renderPrepare(start, mutate);
    const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
    await act(async () => choice("flexible").click());
    expect(mutate.mock.calls.map(([mutation]) => mutation.type)).toEqual(["setPlan"]);
    expect(container.textContent).toContain(translate("ko", "today.yesterday.saveFailed"));
    expect(rowOf(container, "경로로 적힌 일").querySelector('input[type="checkbox"]')).not.toBeNull();
  });

  it("keeps a plan change that was made while the note of a decision was moved", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
    let finish: () => void = () => {};
    vi.mocked(taskTransition).mockImplementationOnce(
      () => new Promise((resolve) => (finish = () => resolve({} as never))),
    );
    const start = {
      ...yesterdayOf(PATH),
      plan: { ...PLAN, top: [planItem({ kind: "task", taskId: PATH }, 0, 30)] },
    };
    const { container, mutate, show } = await renderPrepare(start);
    const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
    await act(async () => choice("cancel").click());
    const added = planItem({ kind: "task", taskId: "added-later" }, 1, 30);
    await show({ ...start, plan: { ...start.plan, top: [...start.plan.top, added] } });
    await act(async () => finish());
    expect(plansOf(mutate).map(idsOf)).toEqual([["added-later"]]);
  });

  it.each(["stored", "refused"])(
    "has nothing to say in another workspace about a decision of the one before (%s)",
    async (outcome) => {
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
      let finish: () => void = () => {};
      vi.mocked(taskTransition).mockImplementationOnce(
        () => new Promise((resolve, reject) =>
          (finish = () => (outcome === "stored" ? resolve({} as never) : reject(new Error("locked"))))),
      );
      const start = yesterdayOf(PATH);
      const { container, mutate, show } = await renderPrepare(start);
      const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
      await act(async () => choice("cancel").click());
      await show({ ...yesterdayOf(), plan: null }, "/tmp/other");
      await act(async () => finish());
      expect(mutate).not.toHaveBeenCalled();
      expect(container.querySelector(".today-notice")).toBeNull();
    },
  );

  it("keeps two notes with one taskId as two items", async () => {
    const twin = noteRow("twin", { frontmatter: { taskId: "task-1", title: "같은 ID의 다른 일" } });
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy, twin]));
    const start = {
      ...yesterdayOf(twin.relPath),
      plan: { ...PLAN, top: [planItem({ kind: "task", taskId: PATH }, 0, 30)] },
    };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    const choice = await openMenu(rowOf(container, "같은 ID의 다른 일"));
    await act(async () => choice("flexible").click());
    expect(stored().plan!.top.map((item) => item.itemRef)).toEqual([{ kind: "task", taskId: PATH }]);
    expect(stored().plan!.flexible.map((item) => item.itemRef))
      .toEqual([{ kind: "task", taskId: twin.relPath }]);
  });

  it("gives each of two notes with one taskId its own estimate", async () => {
    const twins = [90, 10].map((estimateMinutes, index) =>
      noteRow(`twin-${index}`, { frontmatter: { taskId: "task-1", status: "active", estimateMinutes } }));
    vi.mocked(scanTaskNotes).mockResolvedValue(twins);
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(twins));
    const [first, second] = twins.map((row, order) => ({
      ...planItem({ kind: "task", taskId: row.relPath }, order, 30), estimateProvisional: true,
    }));
    const start = { ...SNAPSHOT, yesterday: [], plan: { ...PLAN, top: [first, second] } };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    await autoPlan(container);
    expect(Object.fromEntries([...stored().plan!.top, ...stored().plan!.flexible].map((item) => [
      (item.itemRef as { taskId: string }).taskId, item.estimateMinutes,
    ]))).toEqual({ [twins[0].relPath]: 90, [twins[1].relPath]: 10 });
  });

  it.each(["taskId", "path", "a pinned path"])("plans no taskId that two notes share, and a note once after the repair (planned by %s)", async (planned) => {
    const noteOf = (name: string, taskId: string, estimateMinutes: number) =>
      noteRow(name, { frontmatter: { taskId, title: name, status: "in-progress", estimateMinutes } });
    const [a, b] = [noteOf("a", "same", 90), noteOf("b", "same", 10)];
    const read = (rows: FixtureRow[], overrides?: Parameters<typeof todayNotes>[1]) => {
      vi.mocked(scanTaskNotes).mockResolvedValue(rows);
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(rows, overrides));
    };
    read([a, b], { items: { same: { state: "uncertain", reason: "duplicateTaskId" } } });
    const start = yesterdayOf(a.relPath);
    start.yesterday[0].resolution = "today";
    // An older plan can have the shared ID already.
    const ids = planned === "path" ? [a.relPath] : [a.relPath, "same"];
    start.plan = {
      ...PLAN,
      top: ids.map((taskId, order) => ({
        ...planItem({ kind: "task", taskId }, order, 90),
        pinned: planned === "a pinned path" && order === 0,
      })),
    };
    const { mutate, stored } = backend(start);
    const first = await renderPrepare(start, mutate);
    await autoPlan(first.container);
    expect(idsOf(stored().plan!)).toEqual(ids);
    await unmountReactRoot(roots.pop()!);
    read([a, noteOf("b", "other", 10)]);
    const again = await renderPrepare(stored(), mutate);
    await autoPlan(again.container);
    const minutes = stored().plan!.top.map((item) => item.estimateMinutes);
    expect([...minutes].sort()).toEqual([10, 90]);
    expect(idsOf(stored().plan!)).toContain("other");
    expect(stored().plan!.top.some((item) => item.pinned)).toBe(planned === "a pinned path");
  });

  it.each([
    ["the lane that the person chose", "overflow", false],
    ["the new estimate of a pinned item", "top", true],
  ] as const)("keeps %s when a shared taskId was changed", async (_what, lane, pinned) => {
    const noteOf = (name: string, taskId: string, estimateMinutes?: number) =>
      noteRow(name, { frontmatter: { taskId, title: name, status: "in-progress", estimateMinutes } });
    const rows = [noteOf("a", "same", 90), noteOf("b", "other", 10)];
    vi.mocked(scanTaskNotes).mockResolvedValue(rows);
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(rows));
    const start = yesterdayOf(rows[0].relPath);
    start.yesterday[0].resolution = "today";
    const alias = { ...planItem({ kind: "task", taskId: "same" }, pinned ? 1 : 0, 30), lane };
    start.plan = {
      ...PLAN,
      top: [{ ...planItem({ kind: "task", taskId: rows[0].relPath }, 0, 30), pinned, estimateProvisional: true }],
      flexible: [],
      overflow: [],
    };
    start.plan[lane].push(alias);
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    await autoPlan(container);
    const top = stored().plan!.top.map((item) => [
      (item.itemRef as { taskId: string }).taskId, item.estimateMinutes, item.pinned,
    ]);
    expect(top).toEqual([[rows[0].relPath, 90, pinned], ["other", 10, false]]);
    expect(stored().plan!.overflow).toEqual([]);
  });

  it("leaves an item of Top 3 in its place for the choice today, also above the limit", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([legacy]));
    const start = {
      ...yesterdayOf(PATH),
      plan: { ...PLAN, top: [...PLAN.top, planItem({ kind: "task", taskId: PATH }, 3, 30)] },
    };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
    await act(async () => choice("today").click());
    expect(idsOf(stored().plan!)).toEqual(["t1", "t2", "t3", PATH]);
    expect(stored().yesterday[0].resolution).toBe("today");
  });

  it.each([[90, 90, false], [undefined, null, true]] as const)(
    "gives a carryover the estimate of its note (%s)",
    async (estimateMinutes, expected, estimateProvisional) => {
      const note = noteRow("legacy", {
        frontmatter: { ...legacy.frontmatter, ...(estimateMinutes ? { estimateMinutes } : {}) },
      });
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([note]));
      const start = { ...yesterdayOf(PATH), plan: null };
      const { mutate, stored } = backend(start);
      const { container } = await renderPrepare(start, mutate);
      const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
      await act(async () => choice("flexible").click());
      expect(stored().plan!.flexible[0]).toMatchObject({ estimateMinutes: expected, estimateProvisional });
    },
  );

  it("keeps an item that is not certain in a new automatic plan, and adds its task no second time", async () => {
    const task = noteRow("legacy", {
      frontmatter: { taskId: "task-1", title: "경로로 적힌 일", status: "in-progress" },
    });
    vi.mocked(scanTaskNotes).mockResolvedValue([task]);
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([], { items: { [PATH]: { state: "uncertain", reason: "logUnreadable" } } }),
    );
    const start = {
      ...yesterdayOf(),
      plan: {
        ...PLAN,
        top: [],
        flexible: [{ ...planItem({ kind: "task", taskId: PATH }, 0, 30), lane: "flexible" as const }],
      },
    };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    await autoPlan(container);
    expect(stored().plan!.flexible.map((item) => item.itemRef)).toEqual([{ kind: "task", taskId: PATH }]);
    expect(idsOf(stored().plan!)).toEqual([PATH]);
    await act(async () => container.querySelector<HTMLButtonElement>(".today-top3-add")!.click());
    expect(Array.from(container.querySelectorAll("option"), (option) => option.textContent))
      .not.toContain("경로로 적힌 일");
  });

  it("keeps the item of a note whose own path is not certain", async () => {
    const back = noteRow("back-2", {
      frontmatter: { title: "돌아온 일", status: "active", estimateMinutes: 45 },
    });
    vi.mocked(scanTaskNotes).mockResolvedValue([back]);
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([{ ...back, earlierPaths: [PATH] }], {
        items: { [back.relPath]: { state: "uncertain", reason: "moveNotLogged" } },
      }),
    );
    const item = { ...planItem({ kind: "task", taskId: PATH }, 0, 30), estimateProvisional: true };
    const start = { ...yesterdayOf(), plan: { ...PLAN, top: [item], flexible: [] } };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    await autoPlan(container);
    expect(stored().plan!.top).toMatchObject([{ itemRef: item.itemRef, estimateMinutes: 45 }]);
  });

  it("makes no plan when the tasks cannot be scanned", async () => {
    const start = yesterdayOf();
    const { mutate } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    vi.mocked(scanTaskNotes).mockRejectedValue(new Error("folder is locked"));
    await autoPlan(container);
    expect(plansOf(mutate)).toEqual([]);
  });

  it("adds both captures that were chosen before the first one was stored", async () => {
    const start = { ...yesterdayOf(), plan: null };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    const label = translate("ko", "today.capture.action.add");
    await act(async () =>
      Array.from(container.querySelectorAll<HTMLButtonElement>("button"))
        .filter((button) => button.getAttribute("aria-label") === label)
        .slice(0, 2)
        .forEach((button) => button.click()));
    expect(stored().plan!.flexible.map((item) => item.itemRef)).toEqual([
      { kind: "capture", captureId: "c1" },
      { kind: "capture", captureId: "c2" },
    ]);
  });

  it("writes an edited outcome to its item when the order changed meanwhile", async () => {
    const items = ["c1", "c2"].map((captureId, order) => ({
      ...planItem({ kind: "capture", captureId }, order, 30), outcome: captureId,
    }));
    const start = { ...yesterdayOf(), plan: { ...PLAN, top: items } };
    const { mutate, stored } = backend(start);
    const { container, show } = await renderPrepare(start, mutate);
    await act(async () =>
      buttonByLabel(container, translate("ko", "today.top3.editOutcome"))!.click());
    await show({ ...start, plan: { ...start.plan, top: [items[1], items[0]] } });
    const input = container.querySelector<HTMLInputElement>(".today-top3-edit-input")!;
    expect(input.value).toBe("c1");
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "새 결과");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => buttonByLabel(container, translate("ko", "today.top3.saveEdit"))!.click());
    expect(stored().plan!.top.map((item) => [item.itemRef, item.outcome])).toEqual([
      [items[1].itemRef, "c2"],
      [items[0].itemRef, "새 결과"],
    ]);
  });

  it("starts no further decision of a bulk action after Prepare was left", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(
      ["y8", "y9"].map((id) => noteRow(id, { frontmatter: { taskId: id, title: id } })),
    ));
    let finishFirst: () => void = () => {};
    vi.mocked(taskTransition).mockImplementationOnce(
      () => new Promise((resolve) => (finishFirst = () => resolve({} as never))),
    );
    const { container, mutate } = await renderPrepare(yesterdayOf("y8", "y9"));
    for (const id of ["y8", "y9"]) {
      await act(async () => rowOf(container, id).querySelector<HTMLInputElement>("input")!.click());
    }
    const label = translate("ko", "today.yesterday.decision.cancel");
    await act(async () =>
      Array.from(container.querySelectorAll<HTMLButtonElement>(".today-yesterday-bulk button"))
        .find((button) => button.textContent === label)!.click());
    await unmountReactRoot(roots.pop()!);
    await act(async () => finishFirst());
    expect(taskTransition).toHaveBeenCalledTimes(1);
    // The item that had begun is finished.
    expect(mutate.mock.calls.flatMap(([mutation]) =>
      mutation.type === "applyYesterdayDecision" ? [mutation.taskId] : [])).toEqual(["y8"]);
  });

  it.each(["has landed", "is still running"])(
    "keeps the yesterday list of this workspace when a cancellation of another one ends and the read %s",
    async (moment) => {
      const notesOf = (id: string) =>
        todayNotes([noteRow(id, { frontmatter: { taskId: id, title: id } })]);
      let answerB: () => void = () => {};
      vi.mocked(readTodayNotes).mockImplementation(async (workPath) => {
        if (workPath === "/tmp/work") return notesOf("y8");
        if (moment === "is still running") await new Promise<void>((resolve) => (answerB = resolve));
        return notesOf("y9");
      });
      let finish: () => void = () => {};
      vi.mocked(taskTransition).mockImplementationOnce(
        () => new Promise((resolve) => (finish = () => resolve({} as never))),
      );
      const { container, show } = await renderPrepare(yesterdayOf("y8"));
      const choice = await openMenu(rowOf(container, "y8"));
      await act(async () => choice("cancel").click());
      await show(yesterdayOf("y9"), "/tmp/other");
      await act(async () => finish());
      await act(async () => answerB());
      expect(rowOf(container, "y9")).toBeDefined();
    },
  );

  describe("a manual plan that is still running", () => {
    const task = noteRow("n1", { frontmatter: { taskId: "n1", title: "n1", status: "in-progress" } });
    const start: TodaySnapshot = { ...SNAPSHOT, plan: null, yesterday: [] };
    /** Starts a run whose scan of the tasks ends with `finish`. */
    const startRun = async () => {
      const mutate: RenderResult["mutate"] = vi.fn(async (mutation) => ({
        ...start, revision: "rev-2", plan: mutation.type === "setPlan" ? mutation.plan : null,
      }));
      const view = await renderPrepare(start, mutate);
      let answer: (rows: (typeof task)[]) => void = () => {};
      vi.mocked(scanTaskNotes).mockResolvedValue([task]);
      vi.mocked(scanTaskNotes).mockImplementationOnce(
        () => new Promise((resolve) => (answer = resolve)),
      );
      await autoPlan(view.container);
      const finishWith = (rows: (typeof task)[]) => act(async () => answer(rows));
      return { ...view, finishWith, finish: () => finishWith([task]) };
    };

    it("makes no plan for the next day", async () => {
      const { mutate, show, finish } = await startRun();
      await show({ ...start, logicalDay: "2026-07-22", revision: "rev-20" });
      await finish();
      expect(plansOf(mutate)).toEqual([]);
    });

    it("runs again when the same day changed during a run that found nothing", async () => {
      const { mutate, show, finishWith } = await startRun();
      await show({ ...start, revision: "rev-3" });
      await finishWith([]);
      expect(plansOf(mutate).map(idsOf)).toEqual([["n1"]]);
    });

    it("runs again when a change that is not rendered yet was stored during a run that found nothing", async () => {
      const { mutate, stored, finishWith } = await startRun();
      stored({ ...start, revision: "rev-3" });
      await finishWith([]);
      expect(plansOf(mutate).map(idsOf)).toEqual([["n1"]]);
    });

    it.each([
      ["day", { logicalDay: "2026-07-22" }, "/tmp/work"],
      ["workspace", {}, "/tmp/other"],
    ])("offers no undo in the next %s when its plan is stored late", async (_what, next, workPath) => {
      let store: () => void = () => {};
      const { container, mutate, show } = await renderPrepare(
        start,
        vi.fn((mutation) => new Promise<TodaySnapshot>((resolve) => {
          store = () => resolve({
            ...start, revision: "rev-2", plan: mutation.type === "setPlan" ? mutation.plan : null,
          });
        })),
      );
      vi.mocked(scanTaskNotes).mockResolvedValue([task]);
      await autoPlan(container);
      await show({ ...start, ...next, revision: "rev-20" }, workPath);
      await act(async () => store());
      expect(plansOf(mutate)).toHaveLength(1);
      const undo = Array.from(container.querySelectorAll("button")).find(
        (button) => button.textContent === translate("ko", "today.prepare.braindump.undo"),
      )!;
      expect(undo.disabled).toBe(true);
    });

    it("runs again when the same day changed meanwhile", async () => {
      const { mutate, show, finish } = await startRun();
      await show({ ...start, revision: "rev-3" });
      await finish();
      expect(plansOf(mutate).map(idsOf)).toEqual([["n1"]]);
    });
  });

  it("asks for a decision on a reopened carryover, whatever its stored status says", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([
      noteRow("y8", { frontmatter: { taskId: "y8", title: "되돌린 일", status: "active" } }),
      noteRow("y9", { frontmatter: { taskId: "y9", title: "끝난 일", status: "done" } }),
    ]));
    const { container, finalizeSetup } = await renderPrepare(yesterdayOf("y8", "y9"));
    expect(rowOf(container, "되돌린 일").querySelector('input[type="checkbox"]')).not.toBeNull();
    expect(rowOf(container, "끝난 일").querySelector('input[type="checkbox"]')).toBeNull();
    await act(async () => container.querySelector<HTMLButtonElement>(".today-finish-setup")!.click());
    expect(finalizeSetup).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain(
      translate("ko", "today.preflight.description", { count: 1 }),
    );
  });

  it("does not defer, cancel or plan an item whose note is not certain, and says why", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([], { items: { y9: { state: "uncertain", reason: "duplicateTaskId" } } }),
    );
    const { container } = await renderPrepare(yesterdayOf("y9"));
    const row = rowOf(container, "y9");
    expect(row.textContent).toContain(translate("ko", "today.notes.reason.duplicateTaskId"));
    const choice = await openMenu(row);
    expect(choice("defer").disabled).toBe(true);
    expect(choice("cancel").disabled).toBe(true);
    expect(choice("today").disabled).toBe(true);
    expect(choice("flexible").disabled).toBe(true);
    expect(choice("keepLater").disabled).toBe(false);
    await act(async () => row.querySelector<HTMLInputElement>('input[type="checkbox"]')!.click());
    const bulk = (decision: "today" | "flexible" | "keepLater") => bulkButton(container, decision);
    expect(bulk("today").disabled).toBe(true);
    expect(bulk("flexible").disabled).toBe(true);
    expect(bulk("keepLater").disabled).toBe(false);
  });

  it("plans a carryover of Top 3 no second time when the event log cannot be read", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([], { items: { [PATH]: { state: "uncertain", reason: "logUnreadable" } } }),
    );
    // The Top 3 picker stored the note of the item under its taskId.
    const start = {
      ...yesterdayOf(PATH),
      plan: { ...PLAN, top: [planItem({ kind: "task", taskId: "task-1" }, 0, 30)] },
    };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    const choice = await openMenu(container.querySelector<HTMLElement>(".today-yesterday-row")!);
    await act(async () => choice("flexible").click());
    expect(idsOf(stored().plan!)).toEqual(["task-1"]);
  });

  it("puts rows that are in a full Top 3 already on today together", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes(["t1", "t2", "n9"].map((id) => noteRow(id, { frontmatter: { taskId: id, title: id } }))),
    );
    const start = { ...yesterdayOf("t1", "t2", "n9"), plan: PLAN };
    const { mutate, stored } = backend(start);
    const { container } = await renderPrepare(start, mutate);
    const select = (id: string) => act(async () =>
      rowOf(container, id).querySelector<HTMLInputElement>('input[type="checkbox"]')!.click());
    await act(async () => container.querySelector<HTMLButtonElement>(".today-yesterday-more")!.click());
    await select("t1");
    await select("t2");
    await select("n9");
    // Only this one needs a new place.
    expect(bulkButton(container, "today").disabled).toBe(true);
    await select("n9");
    await act(async () => bulkButton(container, "today").click());
    expect(idsOf(stored().plan!)).toEqual(["t1", "t2", "t3"]);
    expect(stored().yesterday.map((item) => item.resolution)).toEqual(["today", "today", null]);
  });

  it.each([
    ["flexible", true, null, 90],
    ["flexible", false, 20, 20],
    ["today", true, null, 90],
  ] as const)(
    "takes the estimate of the note for a planned item only when the plan has none (%s, %s)",
    async (resolution, estimateProvisional, planned, expected) => {
      const note = noteRow("legacy", { frontmatter: { ...legacy.frontmatter, estimateMinutes: 90 } });
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([note]));
      const start = {
        ...yesterdayOf(PATH),
        plan: {
          ...PLAN,
          top: [{
            ...planItem({ kind: "task", taskId: "task-1" }, 0, 30),
            estimateMinutes: planned,
            estimateProvisional,
          }],
        },
      };
      const { mutate, stored } = backend(start);
      const { container } = await renderPrepare(start, mutate);
      const choice = await openMenu(rowOf(container, "경로로 적힌 일"));
      await act(async () => choice(resolution).click());
      expect(stored().plan![resolution === "today" ? "top" : "flexible"]).toMatchObject([
        { estimateMinutes: expected, estimateProvisional: false },
      ]);
    },
  );

  it.each([[90, 90, false], [undefined, null, true]] as const)(
    "adds a task to Top 3 with the estimate of its note (%s)",
    async (estimateMinutes, expected, estimateProvisional) => {
      const note = noteRow("n1", {
        frontmatter: { taskId: "n1", title: "n1", ...(estimateMinutes ? { estimateMinutes } : {}) },
      });
      vi.mocked(scanTaskNotes).mockResolvedValue([note]);
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([note]));
      const start = { ...yesterdayOf(), plan: { ...PLAN, top: [] } };
      const { mutate, stored } = backend(start);
      const { container } = await renderPrepare(start, mutate);
      await act(async () => container.querySelector<HTMLButtonElement>(".today-top3-add")!.click());
      await act(async () =>
        buttonByLabel(container, translate("ko", "today.top3.confirmAdd"))!.click());
      expect(stored().plan!.top).toMatchObject([{ estimateMinutes: expected, estimateProvisional }]);
    },
  );

  it.each(["active", "archive"])("offers for Top 3 no task whose taskId a note in %s has too", async (bucket) => {
    const copyOf = (name: string, folder: string, estimateMinutes: number) =>
      noteRow(name, {
        path: `/tmp/work/tasks/${folder}/${name}.md`,
        relPath: `tasks/${folder}/${name}.md`,
        bucket: folder as FixtureRow["bucket"],
        frontmatter: { taskId: "same", title: name, estimateMinutes },
      });
    const notes = [copyOf("긴 일", "active", 90), copyOf("짧은 일", bucket, 15), noteRow("n1")];
    vi.mocked(scanTaskNotes).mockResolvedValue(notes);
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(notes));
    const start = { ...yesterdayOf(), plan: { ...PLAN, top: [] } };
    const { container } = await renderPrepare(start, backend(start).mutate);
    await act(async () => container.querySelector<HTMLButtonElement>(".today-top3-add")!.click());
    const offered = [...container.querySelectorAll<HTMLOptionElement>(".today-top3-select option")];
    expect(offered.map((option) => option.value)).toEqual(["n1"]);
  });

  describe("what a manual plan says at its end", () => {
    const task = noteRow("n1", { frontmatter: { taskId: "n1", title: "n1", status: "in-progress" } });
    const start: TodaySnapshot = { ...SNAPSHOT, plan: null, yesterday: [] };
    const says = (container: HTMLElement) =>
      container.querySelector(".today-braindump-status")!.textContent;
    const text = (key: "planned" | "planUnchanged" | "planUnread" | "planNotSaved") =>
      translate("ko", `today.prepare.braindump.${key}`);

    it("says that the plan changed, and then that nothing is left to change", async () => {
      vi.mocked(scanTaskNotes).mockResolvedValue([task]);
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([task]));
      const { mutate, stored } = backend(start);
      const { container, show } = await renderPrepare(start, mutate);
      await autoPlan(container);
      expect(says(container)).toBe(text("planned"));
      await show(stored());
      await autoPlan(container);
      expect(says(container)).toBe(text("planUnchanged"));
    });

    it.each(["tasks", "notes"])("says that the %s could not be read", async (what) => {
      vi.mocked(scanTaskNotes).mockResolvedValue([task]);
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([task]));
      const broken = what === "tasks" ? scanTaskNotes : readTodayNotes;
      vi.mocked(broken).mockRejectedValue(new Error("folder is locked"));
      const { container } = await renderPrepare(start, backend(start).mutate);
      await autoPlan(container);
      expect(says(container)).toBe(text("planUnread"));
    });

    it("says that the plan was not stored", async () => {
      vi.mocked(scanTaskNotes).mockResolvedValue([task]);
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([task]));
      const { container } = await renderPrepare(start, vi.fn(async () => null));
      await autoPlan(container);
      expect(says(container)).toBe(text("planNotSaved"));
    });

    it("says nothing in the workspace to which the person went meanwhile", async () => {
      vi.mocked(readTodayNotes).mockResolvedValue(todayNotes([task]));
      const { container, show } = await renderPrepare(start, backend(start).mutate);
      let finish: () => void = () => {};
      vi.mocked(scanTaskNotes).mockResolvedValue([task]);
      vi.mocked(scanTaskNotes).mockImplementationOnce(
        () => new Promise((resolve) => (finish = () => resolve([task]))),
      );
      await autoPlan(container);
      await show(start, "/tmp/other");
      await act(async () => finish());
      expect(says(container)).toBe("");
    });
  });

  it("takes an item off the list when its note is gone", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([], { items: { y9: { state: "missing" } } }),
    );
    const { container, mutate } = await renderPrepare(yesterdayOf("y9"));
    const choice = await openMenu(rowOf(container, "y9"));
    expect(choice("defer").disabled).toBe(true);
    await act(async () => choice("cancel").click());
    expect(taskTransition).not.toHaveBeenCalled();
    expect(mutate).toHaveBeenCalledWith({
      type: "applyYesterdayDecision", taskId: "y9", resolution: "cancel",
    });
  });

  it("resolves empty yesterday titles from the live task scan", async () => {
    vi.mocked(readTodayNotes).mockResolvedValue(
      todayNotes([noteRow("y9", { displayTitle: "주간 보고서 작성", frontmatter: { taskId: "y9" } })]),
    );
    const snapshot: TodaySnapshot = {
      ...SNAPSHOT,
      yesterday: [{ taskId: "y9", title: "", status: "todo", resolution: null }],
    };
    const { container, mutate } = await renderPrepare(snapshot);
    await act(async () => {});
    const row = Array.from(
      container.querySelectorAll<HTMLElement>(".today-yesterday-row"),
    ).find((element) => element.textContent?.includes("주간 보고서 작성"))!;
    expect(row).toBeTruthy();
    const checkbox = row.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
    expect(checkbox.getAttribute("aria-label")).toContain("주간 보고서 작성");

    const menuButton = row.querySelector<HTMLButtonElement>(
      `button[aria-label="${translate("ko", "today.yesterday.actions")}"]`,
    )!;
    await act(async () => {
      menuButton.click();
    });
    const flexibleButton = Array.from(
      row.querySelectorAll<HTMLButtonElement>("button"),
    ).find((button) =>
      button.textContent?.includes(translate("ko", "today.yesterday.decision.flexible")),
    )!;
    await act(async () => {
      flexibleButton.click();
    });
    const setPlan = mutate.mock.calls
      .map(([mutation]) => mutation)
      .find((mutation) => mutation.type === "setPlan");
    const flexible = (setPlan as { plan: DailyPlanV1 }).plan.flexible;
    const routed = flexible.find(
      (item) => item.itemRef.kind === "task" && item.itemRef.taskId === "y9",
    );
    expect(routed?.outcome).toBe("주간 보고서 작성");
  });

  it("persists a null outcome when an empty yesterday title only resolves to the untitled fallback", async () => {
    const snapshot: TodaySnapshot = {
      ...SNAPSHOT,
      yesterday: [{ taskId: "tasks/---.md", title: "", status: "todo", resolution: null }],
    };
    const { container, mutate } = await renderPrepare(snapshot);
    await act(async () => {});
    const row = container.querySelector<HTMLElement>(".today-yesterday-row")!;
    expect(row.textContent).toContain(translate("ko", "today.task.untitled"));

    const menuButton = row.querySelector<HTMLButtonElement>(
      `button[aria-label="${translate("ko", "today.yesterday.actions")}"]`,
    )!;
    await act(async () => {
      menuButton.click();
    });
    const flexibleButton = Array.from(
      row.querySelectorAll<HTMLButtonElement>("button"),
    ).find((button) =>
      button.textContent?.includes(translate("ko", "today.yesterday.decision.flexible")),
    )!;
    await act(async () => {
      flexibleButton.click();
    });
    const setPlan = mutate.mock.calls
      .map(([mutation]) => mutation)
      .find((mutation) => mutation.type === "setPlan");
    const flexible = (setPlan as { plan: DailyPlanV1 }).plan.flexible;
    const routed = flexible.find(
      (item) => item.itemRef.kind === "task" && item.itemRef.taskId === "tasks/---.md",
    );
    expect(routed?.outcome).toBeNull();
  });

  it("preflights unresolved carryovers and finalizes setup with one atomic request", async () => {
    const { container, finalizeSetup, mutate, onNavigate } = await renderPrepare();
    const finish = container.querySelector<HTMLButtonElement>(".today-finish-setup")!;
    await act(async () => {
      finish.click();
    });
    const dialog = document.body.querySelector<HTMLElement>(".today-preflight-dialog")!;
    expect(dialog).toBeTruthy();
    expect(dialog.textContent).toContain(
      translate("ko", "today.preflight.title"),
    );
    const continueButton = Array.from(
      dialog.querySelectorAll<HTMLButtonElement>("button"),
    ).find((button) => button.textContent?.includes("나중에 결정하고 계속"))!;
    await act(async () => {
      continueButton.click();
    });

    expect(finalizeSetup).toHaveBeenCalledTimes(1);
    expect(finalizeSetup).toHaveBeenCalledWith(
      expect.objectContaining({
        action: "confirm",
        logicalDay: SNAPSHOT.logicalDay,
        expectedRevision: SNAPSHOT.revision,
        unresolvedPolicy: "keepLater",
      }),
    );
    expect(mutate).not.toHaveBeenCalledWith({ type: "confirmSetup" });
    expect(onNavigate).toHaveBeenCalledWith("execute");
  });

  it("does not finish the setup of the next day when the day changes during the preflight", async () => {
    const { container, finalizeSetup, onNavigate } = await renderPrepare(
      { ...SNAPSHOT, yesterday: [] },
      undefined,
      async () => ({ ...SNAPSHOT, logicalDay: "2026-07-22", revision: "rev-20", yesterday: [] }),
    );
    await act(async () => container.querySelector<HTMLButtonElement>(".today-finish-setup")!.click());
    expect(finalizeSetup).not.toHaveBeenCalled();
    expect(onNavigate).not.toHaveBeenCalled();
  });

  it("does not ask about the carryovers of the day before after the rollover", async () => {
    const { container, show } = await renderPrepare();
    await act(async () => container.querySelector<HTMLButtonElement>(".today-finish-setup")!.click());
    expect(document.body.querySelector(".today-preflight-dialog")).toBeTruthy();
    await show({ ...SNAPSHOT, logicalDay: "2026-07-22", revision: "rev-20" });
    expect(document.body.querySelector(".today-preflight-dialog")).toBeNull();
  });

  it("shows the over-capacity warning when the plan exceeds the focus cap", async () => {
    const heavy: TodaySnapshot = {
      ...SNAPSHOT,
      plan: {
        ...PLAN,
        top: [
          planItem({ kind: "task", taskId: "t1" }, 0, 300),
          planItem({ kind: "task", taskId: "t2" }, 1, 180),
          planItem({ kind: "task", taskId: "t3" }, 2, 120),
        ],
      },
    };
    const { container } = await renderPrepare(heavy);
    // focus cap: 480분 → "8시간"; proposed 600분 > 480 → warning
    expect(container.textContent).toContain("8시간");
    expect(container.textContent).toContain(translate("ko", "today.capacity.overWarning"));
  });
});
