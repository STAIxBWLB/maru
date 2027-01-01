// @vitest-environment jsdom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { loadLocale, LocaleContext, t as translate } from "../../lib/i18n";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import type {
  DailyPlanItem,
  DailyPlanV1,
  PlanItemRef,
  TaskEvent,
  TodayNotes,
  TodaySnapshot,
} from "../../lib/today";
import type { DocumentPayload, TaskNoteRow } from "../../lib/types";
import type { TodayContextValue } from "./todayContext";
import { TodayContext } from "./todayContext";
import { TodayReview } from "./TodayReview";

vi.mock("../../lib/api", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/api")>();
  return {
    ...original,
    scanTaskNotes: vi.fn(),
    readDocument: vi.fn(),
    saveDocument: vi.fn(),
  };
});

vi.mock("../../lib/today", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/today")>();
  return {
    ...original,
    readTaskEvents: vi.fn(),
    readTodayNotes: vi.fn(),
  };
});

import { readDocument, saveDocument, scanTaskNotes } from "../../lib/api";
import { todayNotes, type FixtureRow } from "../../lib/testing/todayNotes";
import { readTaskEvents, readTodayNotes } from "../../lib/today";
import { requestsChanged } from "../../lib/todaySyncStore";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const DAY = "2026-07-21";
const JOURNAL_PATH = `tasks/daily/${DAY}.md`;

function planItem(ref: PlanItemRef, order: number): DailyPlanItem {
  return {
    itemRef: ref,
    lane: "top",
    order,
    outcome: null,
    estimateMinutes: 60,
    estimateProvisional: false,
    pinned: false,
    proposedBlock: null,
    calendarSync: { status: "none" },
  };
}

const PLAN: DailyPlanV1 = {
  logicalDay: DAY,
  inputRevision: "rev-1",
  top: [
    planItem({ kind: "task", taskId: "t1" }, 0),
    planItem({ kind: "task", taskId: "t2" }, 1),
  ],
  flexible: [{ ...planItem({ kind: "task", taskId: "t3" }, 0), lane: "flexible" }],
  overflow: [],
  reasons: [],
  warnings: [],
};

const SNAPSHOT: TodaySnapshot = {
  logicalDay: DAY,
  generatedAt: "2026-07-21T03:30:00+09:00",
  revision: "rev-1",
  dayState: "executing",
  route: "review",
  stage: "review",
  timezone: "Asia/Seoul",
  dayStart: "03:30",
  sleepStart: "21:30",
  brainDump: "",
  plan: PLAN,
  yesterday: [],
  capacity: null,
  carryovers: [],
  sources: [],
  unconfirmedContent: false,
};

function taskRow(relPath: string, frontmatter: Record<string, unknown>): TaskNoteRow {
  return {
    revision: "displayed-revision",
    path: `/tmp/work/${relPath}`,
    relPath,
    fileName: relPath.split("/").pop() ?? relPath,
    bucket: relPath.includes("archive") ? "archive" : "active",
    sizeBytes: 12,
    updatedAt: null,
    frontmatter,
  };
}

const ROWS: TaskNoteRow[] = [
  taskRow("tasks/archive/alpha.md", {
    taskId: "t1",
    title: "알파 작업",
    status: "done",
    done: DAY,
    completedAt: "2026-07-21T10:00:00+09:00",
  }),
  taskRow("tasks/active/beta.md", { taskId: "t2", title: "베타 작업", status: "active" }),
  taskRow("tasks/active/gamma.md", { taskId: "t3", title: "감마 작업", status: "active" }),
  taskRow("tasks/archive/extra.md", {
    taskId: "t9",
    title: "추가 작업",
    status: "done",
    done: DAY,
  }),
];

const EVENTS: TaskEvent[] = [
  {
    ts: "2026-07-21T10:00:00+09:00",
    kind: "task_completed",
    taskId: "t1",
    payload: { taskPath: "tasks/archive/alpha.md", bucket: "archive" },
  },
  {
    ts: "2026-07-21T11:00:00+09:00",
    kind: "task_completed",
    taskId: "t9",
    payload: { taskPath: "tasks/archive/extra.md", bucket: "archive" },
  },
  {
    ts: "2026-07-21T12:00:00+09:00",
    kind: "task_deferred",
    taskId: "t3",
    payload: { taskPath: "tasks/active/gamma.md", deferDate: "2026-07-22" },
  },
];

const JOURNAL_CONTENT = [
  "<!-- maru:today:start -->",
  "# 2026-07-21",
  "",
  "- planned block",
  "<!-- maru:today:end -->",
  "",
  "## Reflection",
  "old note",
  "",
].join("\n");

function doc(relPath: string, content: string, revision = "rev-j1"): DocumentPayload {
  return {
    path: `/tmp/work/${relPath}`,
    relPath,
    title: relPath,
    content,
    body: content,
    meta: {},
    fileKind: "markdown",
    revision,
  };
}

const roots: ReturnType<typeof createRoot>[] = [];

interface RenderResult {
  container: HTMLElement;
  root: ReturnType<typeof createRoot>;
}

async function renderReview(options?: {
  journalMissing?: boolean;
  notes?: TodayNotes | Promise<TodayNotes>;
  eventsError?: string;
  snapshot?: TodaySnapshot;
}): Promise<RenderResult> {
  vi.mocked(scanTaskNotes).mockResolvedValue(ROWS);
  vi.mocked(readTodayNotes).mockReturnValue(Promise.resolve(options?.notes ?? todayNotes(ROWS)));
  if (options?.eventsError) vi.mocked(readTaskEvents).mockRejectedValue(new Error(options.eventsError));
  else vi.mocked(readTaskEvents).mockResolvedValue(EVENTS);
  if (options?.journalMissing) {
    vi.mocked(readDocument).mockRejectedValue(new Error("not found"));
  } else {
    vi.mocked(readDocument).mockResolvedValue(doc(JOURNAL_PATH, JOURNAL_CONTENT));
  }
  vi.mocked(saveDocument).mockImplementation(async (_work, path, content) =>
    doc(path, content, "rev-j2"),
  );
  const contextValue: TodayContextValue = {
    workPath: "/tmp/work",
    settings: { ...DEFAULT_MARU_SETTINGS.tasks.today, autoPlan: false },
    timezone: "Asia/Seoul",
    snapshot: options?.snapshot ?? SNAPSHOT,
    loading: false,
    mutate: async () => null,
    reload: async () => {},
  };
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  roots.push(root);
  await act(async () => {
    root.render(
      <LocaleContext.Provider
        value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
      >
        <TodayContext.Provider value={contextValue}>
          <TodayReview onNavigate={() => {}} />
        </TodayContext.Provider>
      </LocaleContext.Provider>,
    );
  });
  return { container, root };
}

function typeText(el: HTMLTextAreaElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
  setter.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

describe("TodayReview", () => {
  beforeEach(() => {
    Element.prototype.scrollIntoView = vi.fn();
  });

  afterEach(async () => {
    await act(async () => roots.splice(0).forEach((root) => root.unmount()));
    vi.clearAllMocks();
    document.body.innerHTML = "";
  });

  it("groups planned vs completed with a summary count", async () => {
    const { container } = await renderReview();
    expect(container.textContent).toContain(
      translate("ko", "today.review.summary.counts", { total: 3, completed: 1 }),
    );
    const groups = container.querySelectorAll(".today-panel-summary .today-review-group");
    expect(groups).toHaveLength(3);
    expect(groups[0].textContent).toContain("알파 작업");
    expect(groups[0].textContent).not.toContain("베타 작업");
    expect(groups[1].textContent).toContain("추가 작업");
    expect(groups[2].textContent).toContain("베타 작업");
    expect(groups[2].textContent).toContain("감마 작업");
  });

  const planOf = (taskId: string): TodaySnapshot => ({
    ...SNAPSHOT,
    plan: { ...PLAN, top: [planItem({ kind: "task", taskId }, 0)], flexible: [] },
  });
  const groupTexts = (container: HTMLElement) =>
    Array.from(
      container.querySelectorAll(".today-panel-summary .today-review-group"),
      (group) => group.textContent ?? "",
    );

  it("counts a completion of an item that names its old path once, as planned", async () => {
    const moved: FixtureRow = {
      ...taskRow("tasks/archive/report.md", { title: "보고서", status: "done", done: DAY }),
      earlierPaths: ["tasks/active/report.md"],
    };
    const { container } = await renderReview({
      snapshot: planOf("tasks/active/report.md"),
      notes: todayNotes([moved]),
    });
    const [planned, unplanned] = groupTexts(container);
    expect(planned).toContain("보고서");
    expect(unplanned).not.toContain("보고서");
  });

  it.each([
    ["before the first answer", () => new Promise<TodayNotes>(() => {})],
    ["when the first read fails", () => Promise.reject(new Error("folder is locked"))],
  ])("says nothing about what is completed, deferred or unresolved %s", async (_when, notes) => {
    const { container } = await renderReview({ notes: notes() });
    for (const panel of [".today-panel-summary", ".today-panel-deferred", ".today-panel-unresolved"]) {
      const body = container.querySelector(`${panel} .today-panel-body`)!;
      expect(body.textContent).toBe(translate("ko", "today.notes.unread"));
    }
  });

  it("reads the deferrals again with the notes", async () => {
    const { container } = await renderReview({
      notes: todayNotes(ROWS, { logError: "log is locked" }),
      eventsError: "log is locked",
    });
    const panel = (name: string) => container.querySelector(`.today-panel-${name} .today-panel-body`)!;
    // Without the log nobody knows what was deferred.
    expect(panel("deferred").textContent).toBe(translate("ko", "today.notes.unread"));
    expect(panel("unresolved").textContent).toBe(translate("ko", "today.notes.unread"));
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(ROWS));
    vi.mocked(readTaskEvents).mockResolvedValue(EVENTS);
    await act(async () => container.querySelector<HTMLButtonElement>(".today-notice button")!.click());
    expect(container.querySelector(".today-notice")).toBeNull();
    expect(panel("deferred").textContent).toContain("감마 작업");
    expect(panel("unresolved").textContent).not.toContain("감마 작업");
  });

  it("says why the deferrals are not shown when only their read fails", async () => {
    await loadLocale("ko");
    const { container } = await renderReview({ eventsError: "log is locked" });
    expect(container.querySelector(".today-notice")!.textContent).toContain("log is locked");
  });

  it.each([
    ["is still read", () => new Promise<TaskEvent[]>(() => {})],
    ["cannot be read", () => Promise.reject(new Error("log is locked"))],
  ])("does not use the log of an earlier answer while the new one %s", async (_when, read) => {
    const { container } = await renderReview();
    const panel = (name: string) => container.querySelector(`.today-panel-${name} .today-panel-body`)!;
    expect(panel("deferred").textContent).toContain("감마 작업");
    vi.mocked(readTodayNotes).mockResolvedValue(todayNotes(ROWS));
    vi.mocked(readTaskEvents).mockImplementation(read);
    await act(async () => requestsChanged("/tmp/work"));
    expect(panel("deferred").textContent).toBe(translate("ko", "today.notes.unread"));
    expect(panel("unresolved").textContent).toBe(translate("ko", "today.notes.unread"));
  });

  it("does not choose between two notes with the taskId of a deferral", async () => {
    const twins = ["하나", "둘"].map((title, index) =>
      taskRow(`tasks/active/twin-${index}.md`, { taskId: "twin", title, status: "active" }));
    vi.mocked(scanTaskNotes).mockResolvedValueOnce([...ROWS, ...twins]);
    vi.mocked(readTaskEvents).mockResolvedValueOnce([{ ...EVENTS[2], taskId: "twin" }]);
    const { container } = await renderReview();
    const row = container.querySelector(".today-panel-deferred li")!;
    expect(row.textContent).toContain("twin");
    expect(row.textContent).not.toMatch(/하나|둘/);
  });

  it("keeps a note unresolved when only its twin with the same taskId was deferred", async () => {
    const twins = ["하나", "둘"].map((title, index) =>
      taskRow(`tasks/active/twin-${index}.md`, { taskId: "twin", title, status: "active" }));
    const [deferred, other] = twins.map((row) => planItem({ kind: "task", taskId: row.relPath }, 0));
    vi.mocked(readTaskEvents).mockResolvedValueOnce([
      { ...EVENTS[2], taskId: "twin", payload: { taskPath: twins[0].relPath } },
    ]);
    const { container } = await renderReview({
      snapshot: { ...SNAPSHOT, plan: { ...PLAN, top: [deferred, other], flexible: [] } },
      notes: todayNotes(twins),
    });
    const unresolved = container.querySelector(".today-panel-unresolved .today-panel-body")!;
    expect(unresolved.textContent).toContain("둘");
    expect(unresolved.textContent).not.toContain("하나");
  });

  it.each(["other", "twin"])("keeps an item for a taskId that a deferred note had too (now %s)", async (taskId) => {
    const first = taskRow("tasks/active/twin-0.md", { taskId, title: "하나", status: "active" });
    const second = taskRow("tasks/active/twin-1.md", { taskId: "twin", title: "둘", status: "active" });
    vi.mocked(scanTaskNotes).mockResolvedValueOnce([first, second]);
    vi.mocked(readTaskEvents).mockResolvedValueOnce([
      { ...EVENTS[2], taskId: "twin", payload: { taskPath: first.relPath } },
    ]);
    const { container } = await renderReview({
      snapshot: planOf("twin"),
      notes: todayNotes([first, second], taskId === "twin"
        ? { items: { twin: { state: "uncertain", reason: "duplicateTaskId" } } }
        : {}),
    });
    expect(container.querySelectorAll(".today-panel-unresolved .today-panel-body li")).toHaveLength(1);
  });

  it("names the deferred note by its path when another note has its taskId now", async () => {
    const first = taskRow("tasks/active/first.md", { taskId: "other", title: "하나", status: "active" });
    const second = taskRow("tasks/active/second.md", { taskId: "same", title: "둘", status: "active" });
    vi.mocked(scanTaskNotes).mockResolvedValueOnce([first, second]);
    vi.mocked(readTaskEvents).mockResolvedValueOnce([
      { ...EVENTS[2], taskId: "same", payload: { taskPath: first.relPath } },
    ]);
    const { container } = await renderReview({ snapshot: planOf("same"), notes: todayNotes([first, second]) });
    const row = container.querySelector(".today-panel-deferred li")!;
    expect(row.textContent).toContain("first");
    expect(row.textContent).not.toContain("둘");
    expect(container.querySelector(".today-panel-unresolved .today-panel-body")!.textContent).toContain("둘");
  });

  it("does not take a deferral for the one of an item while the tasks are not read", async () => {
    const second = taskRow("tasks/active/second.md", { taskId: "same", title: "둘", status: "active" });
    vi.mocked(scanTaskNotes).mockRejectedValueOnce(new Error("no scan"));
    vi.mocked(readTaskEvents).mockResolvedValueOnce([
      { ...EVENTS[2], taskId: "same", payload: { taskPath: "tasks/active/first.md" } },
    ]);
    const { container } = await renderReview({ snapshot: planOf("same"), notes: todayNotes([second]) });
    expect(container.querySelector(".today-panel-unresolved .today-panel-body")!.textContent).toContain("둘");
  });

  it("does not ask again about a deferred note that moved without an event", async () => {
    const moved = taskRow("tasks/active/new.md", { taskId: "moved", title: "옮긴 일", status: "active" });
    vi.mocked(scanTaskNotes).mockResolvedValueOnce([moved]);
    vi.mocked(readTaskEvents).mockResolvedValueOnce([
      { ...EVENTS[2], taskId: "moved", payload: { taskPath: "tasks/active/old.md" } },
    ]);
    const { container } = await renderReview({ snapshot: planOf("moved"), notes: todayNotes([moved]) });
    const unresolved = container.querySelector(".today-panel-unresolved .today-panel-body")!;
    expect(unresolved.textContent).not.toContain("옮긴 일");
  });

  it("keeps a note unresolved when the deferred one had its path before", async () => {
    const path = "tasks/active/shared.md";
    const other = taskRow(path, { taskId: "other", title: "다른 일", status: "active" });
    vi.mocked(readTaskEvents).mockResolvedValueOnce([
      { ...EVENTS[2], taskId: "deferred", payload: { taskPath: path } },
    ]);
    const { container } = await renderReview({
      snapshot: planOf("other"),
      notes: todayNotes([other]),
    });
    const unresolved = container.querySelector(".today-panel-unresolved .today-panel-body")!;
    expect(unresolved.textContent).toContain("다른 일");
  });

  it.each<[string, Record<string, string>]>([
    ["an earlier path of the note", { taskPath: "tasks/active/old.md" }],
    ["no path", {}],
  ])("does not ask again about a deferred item when the event has %s", async (_what, payload) => {
    const moved: FixtureRow = {
      ...taskRow("tasks/active/old-2.md", { taskId: "moved", title: "옮긴 일", status: "active" }),
      earlierPaths: ["tasks/active/old.md"],
    };
    vi.mocked(readTaskEvents).mockResolvedValueOnce([{ ...EVENTS[2], taskId: "moved", payload }]);
    const { container } = await renderReview({
      snapshot: planOf("tasks/active/old-2.md"),
      notes: todayNotes([moved]),
    });
    const unresolved = container.querySelector(".today-panel-unresolved .today-panel-body")!;
    expect(unresolved.textContent).not.toContain("옮긴 일");
  });

  it("keeps a completion whose note is in the trash", async () => {
    const { container } = await renderReview({
      snapshot: planOf("t2"),
      notes: todayNotes(ROWS.slice(1, 2), { completed: [{ title: "버린 작업" }] }),
    });
    expect(groupTexts(container)[1]).toContain("버린 작업");
  });

  it("does not show a cancelled item as completed or unresolved", async () => {
    const { container } = await renderReview({
      snapshot: planOf("t2"),
      notes: todayNotes([taskRow("tasks/archive/beta.md", { taskId: "t2", title: "베타 작업", status: "cancelled" })]),
    });
    expect(groupTexts(container)[0]).not.toContain("베타 작업");
    expect(container.querySelector(".today-panel-unresolved")!.textContent).not.toContain("베타 작업");
  });

  it("lists deferred items with their defer date", async () => {
    const { container } = await renderReview();
    const deferred = container.querySelector(".today-panel-deferred")!;
    expect(deferred.textContent).toContain("감마 작업");
    expect(deferred.textContent).toContain(
      translate("ko", "today.review.deferred.deferred", { date: "2026-07-22" }),
    );
    // A deferred plan item is planned-not-completed but not unresolved.
    const unresolved = container.querySelector(".today-panel-unresolved")!;
    expect(unresolved.textContent).toContain("베타 작업");
    expect(unresolved.textContent).not.toContain("감마 작업");
  });

  it("saves the reflection via saveDocument with the expected revision and keeps markers", async () => {
    const { container } = await renderReview();
    const textarea = container.querySelector<HTMLTextAreaElement>(
      ".today-review-reflection-input",
    )!;
    expect(textarea.value).toBe("old note");
    await act(async () => {
      typeText(textarea, "새 회고");
    });
    const save = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.review.reflection.save")),
    )!;
    await act(async () => {
      save.click();
    });
    expect(saveDocument).toHaveBeenCalledWith(
      "/tmp/work",
      JOURNAL_PATH,
      expect.any(String),
      "rev-j1",
    );
    const savedContent = vi.mocked(saveDocument).mock.calls[0][2];
    expect(savedContent).toContain("<!-- maru:today:start -->");
    expect(savedContent).toContain("<!-- maru:today:end -->");
    expect(savedContent).toContain("- planned block");
    expect(savedContent).toContain("## Reflection");
    expect(savedContent).toContain("새 회고");
    expect(savedContent).not.toContain("old note");
  });

  it("disables the reflection editor with a hint when the journal is missing", async () => {
    const { container } = await renderReview({ journalMissing: true });
    const textarea = container.querySelector<HTMLTextAreaElement>(
      ".today-review-reflection-input",
    )!;
    expect(textarea.disabled).toBe(true);
    expect(container.textContent).toContain(
      translate("ko", "today.review.reflection.disabled"),
    );
  });
});
