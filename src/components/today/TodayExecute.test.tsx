// @vitest-environment jsdom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearError } from "../../lib/errorStore";
import { loadLocale, LocaleContext, t as translate } from "../../lib/i18n";
import { IpcError } from "../../lib/ipcError";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import { todayNotes, type FixtureRow } from "../../lib/testing/todayNotes";
import { requestsChanged } from "../../lib/todaySyncStore";
import type {
  DailyPlanItem,
  DailyPlanV1,
  OutboxRecord,
  PlanItemRef,
  TodayMutation,
  TodayNotes,
  TodaySnapshot,
} from "../../lib/today";
import type { DocumentPayload, TaskNoteRow } from "../../lib/types";
import type { TodayContextValue } from "./todayContext";
import { TodayContext } from "./todayContext";
import { queuedMutate } from "./queuedMutate.testing";
import { TodayExecute } from "./TodayExecute";

vi.mock("../../lib/api", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/api")>();
  return {
    ...original,
    readDocument: vi.fn(),
    readTaskMetadata: vi.fn(),
    updateTaskDetails: vi.fn(),
  };
});

vi.mock("../../lib/today", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/today")>();
  return {
    ...original,
    readTaskIntegrations: vi.fn(),
    readTodayNotes: vi.fn(),
    taskTransition: vi.fn(),
    todayCalendarPublish: vi.fn(),
    sha256Hex: vi.fn(),
  };
});

vi.mock("../studio/MarkdownSourceEditor", () => ({
  MarkdownSourceEditor: ({ value }: { value: string }) => (
    <textarea data-testid="body-editor" value={value} readOnly />
  ),
}));

import { readDocument, readTaskMetadata, updateTaskDetails } from "../../lib/api";
import {
  readTaskIntegrations,
  readTodayNotes,
  sha256Hex,
  taskTransition,
  todayCalendarPublish,
} from "../../lib/today";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const DAY = "2026-07-21";

function planItem(ref: PlanItemRef, order: number, estimateMinutes: number | null): DailyPlanItem {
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
  logicalDay: DAY,
  inputRevision: "rev-1",
  top: [
    planItem({ kind: "task", taskId: "t1" }, 0, 60),
    planItem({ kind: "task", taskId: "t2" }, 1, 30),
    planItem({ kind: "task", taskId: "t3" }, 2, null),
  ],
  flexible: [],
  overflow: [],
  reasons: [],
  warnings: [],
};

const SNAPSHOT: TodaySnapshot = {
  logicalDay: DAY,
  generatedAt: "2026-07-21T03:30:00+09:00",
  revision: "rev-1",
  dayState: "executing",
  route: "execute",
  stage: "execute",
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

const ACTIVE_ROWS: TaskNoteRow[] = [
  taskRow("tasks/active/alpha.md", { taskId: "t1", title: "알파 작업", status: "active" }),
  taskRow("tasks/active/beta.md", { taskId: "t2", title: "베타 작업", status: "active" }),
  taskRow("tasks/active/gamma.md", { taskId: "t3", title: "감마 작업", status: "active" }),
];

const ALPHA = "tasks/active/alpha.md";
const ARCHIVED = "tasks/archive/alpha.md";
const doneNote = (frontmatter: Record<string, unknown> = {}): FixtureRow => ({
  ...taskRow(ARCHIVED, { title: "알파 작업", status: "done", done: DAY, ...frontmatter }),
  earlierPaths: [ALPHA],
});

function metadataFor(row: TaskNoteRow, body = "") {
  return {
    relPath: row.relPath,
    revision: row.revision,
    frontmatter: row.frontmatter,
    body,
    preview: body,
    lineCount: body ? 1 : 0,
    charCount: body.length,
    tags: [],
  };
}

function doc(relPath: string, content: string, revision = "rev-d1"): DocumentPayload {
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

let mountedRoot: ReturnType<typeof createRoot> | undefined;

interface RenderResult {
  container: HTMLElement;
  rescan: () => void;
  mutate: ReturnType<typeof vi.fn<(mutation: TodayMutation) => Promise<TodaySnapshot | null>>>;
  reload: ReturnType<typeof vi.fn<() => Promise<void>>>;
}

/** What Rust says about the notes from now on. */
function answerWith(rows: FixtureRow[] | TodayNotes | Promise<TodayNotes>) {
  vi.mocked(readTodayNotes).mockReturnValue(
    Promise.resolve(Array.isArray(rows) ? todayNotes(rows) : rows),
  );
}

async function renderExecute(
  snapshot: TodaySnapshot = SNAPSHOT,
  rows: FixtureRow[] | TodayNotes | Promise<TodayNotes> = ACTIVE_ROWS,
  outbox: OutboxRecord[] = [],
): Promise<RenderResult> {
  answerWith(rows);
  vi.mocked(readTaskIntegrations).mockResolvedValue({ records: outbox, unreadable: [] });
  vi.mocked(sha256Hex).mockResolvedValue("hash-abc");
  vi.mocked(readDocument).mockResolvedValue(doc("tasks/active/alpha.md", "note content"));
  vi.mocked(readTaskMetadata).mockResolvedValue(metadataFor(ACTIVE_ROWS[0]));
  const mutate = vi.fn<(mutation: TodayMutation) => Promise<TodaySnapshot | null>>(
    async () => ({ ...snapshot, revision: "rev-2" }),
  );
  const reload = vi.fn<() => Promise<void>>(async () => {});
  const contextValue: TodayContextValue = {
    workPath: "/tmp/work",
    settings: { ...DEFAULT_MARU_SETTINGS.tasks.today, autoPlan: false },
    timezone: "Asia/Seoul",
    snapshot,
    loading: false,
    mutate: queuedMutate(snapshot, mutate).mutate,
    reload,
  };
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  mountedRoot = root;
  const render = (refreshEpoch: number) => {
    root.render(
      <LocaleContext.Provider
        value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
      >
        <TodayContext.Provider value={{ ...contextValue, refreshEpoch }}>
          <TodayExecute onNavigate={() => {}} />
        </TodayContext.Provider>
      </LocaleContext.Provider>,
    );
  };
  await act(async () => render(0));
  return { container, rescan: () => render(1), mutate, reload };
}

async function openSheet(container: HTMLElement) {
  const row = container.querySelector<HTMLElement>(".today-panel-top3 .today-exec-row")!;
  await act(async () => row.click());
  return document.querySelector<HTMLElement>(".task-sheet")!;
}

async function editSheetTitle(sheet: HTMLElement, value: string) {
  const input = sheet.querySelector<HTMLInputElement>(".task-schedule-editor input")!;
  expect(input.readOnly).toBe(false);
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  const submit = sheet.querySelector<HTMLButtonElement>(".task-detail-save-actions button:last-child")!;
  expect(submit.disabled).toBe(false);
  await act(async () => submit.click());
}

function completeButtons(container: HTMLElement): HTMLButtonElement[] {
  return Array.from(
    container.querySelectorAll<HTMLButtonElement>("button.today-exec-complete"),
  );
}

describe("TodayExecute", () => {
  beforeEach(async () => {
    await loadLocale("ko");
    Element.prototype.scrollIntoView = vi.fn();
  });

  afterEach(async () => {
    if (mountedRoot) await unmountReactRoot(mountedRoot);
    mountedRoot = undefined;
    clearError();
    vi.clearAllMocks();
    document.body.innerHTML = "";
  });

  it("completes against the displayed revision and scanned archive destination", async () => {
    const bucketTargets = { archive: "alpha-2.md" };
    const rows = [{ ...ACTIVE_ROWS[0], bucketTargets }, ...ACTIVE_ROWS.slice(1)];
    const { container } = await renderExecute(SNAPSHOT, rows);
    vi.mocked(taskTransition).mockResolvedValue({
      taskId: "t1",
      newTaskHash: "hash-new",
      bucket: "archive",
      syncStatus: "local",
    });
    await act(async () => {
      completeButtons(container)[0].click();
    });
    expect(readDocument).not.toHaveBeenCalled();
    expect(sha256Hex).not.toHaveBeenCalled();
    expect(taskTransition).toHaveBeenCalledWith("/tmp/work", {
      taskId: "t1",
      taskPath: "tasks/active/alpha.md",
      kind: "complete",
      expectedTaskHash: ACTIVE_ROWS[0].revision,
      bucketTargets,
      date: DAY,
      nowIso: expect.any(String),
      payload: { displayTitle: "알파 작업" },
    });
  });

  it("shows the completed row in Done Today immediately with its queued request", async () => {
    const { container } = await renderExecute();
    const request: OutboxRecord = {
      id: "ob-1",
      op: "complete",
      taskPath: "tasks/active/alpha.md",
      googleTaskId: "gt-1",
      googleTaskListId: null,
      status: "ready",
      attempts: 0,
      nextRetryAt: null,
      lastError: null,
      createdAt: "2026-07-21T00:00:00Z",
      updatedAt: "2026-07-21T00:00:00Z",
    };
    vi.mocked(taskTransition).mockImplementation(async () => {
      // The completion moves the note; its request still names the old path.
      answerWith([
        doneNote({ taskId: "t1", googleTaskId: "gt-1" }),
      ]);
      vi.mocked(readTaskIntegrations).mockResolvedValue({ records: [request], unreadable: [] });
      requestsChanged("/tmp/work"); // as the real command does
      return { taskId: "t1", newTaskHash: "hash-new", bucket: "archive", syncStatus: "syncing" };
    });
    expect(container.querySelector(".today-sync-status")).toBeNull();
    await act(async () => {
      completeButtons(container)[0].click();
    });
    const donePanel = container.querySelector(".today-panel-done")!;
    expect(donePanel.textContent).toContain("알파 작업");
    expect(donePanel.querySelector(".today-sync-badge")?.textContent).toBe(
      translate("ko", "today.sync.status.waiting"),
    );
    // With an empty queue before, this is the only control that sends it.
    expect(container.querySelector(".today-sync-status")).not.toBeNull();
  });

  it.each([
    ["today.sync.status.requestFailed", false, "error[api]: Missing task ID"],
    ["today.execute.sync.authBlocked", true, "error[api]: Invalid Credentials"],
    ["today.sync.status.verifyExternal", false, "provider_outcome_unknown: timed out"],
  ] as const)("shows a held request as %s", async (label, signInRequired, lastError) => {
    const { container } = await renderExecute(SNAPSHOT, ACTIVE_ROWS, [
      {
        id: "ob-1",
        op: "complete",
        taskPath: "tasks/active/alpha.md",
        googleTaskId: "gt-1",
        googleTaskListId: null,
        status: "authBlocked",
        attempts: 1,
        nextRetryAt: null,
        lastError,
        signInRequired,
        createdAt: "2026-07-21T00:00:00Z",
        updatedAt: "2026-07-21T00:01:00Z",
      },
    ]);
    vi.mocked(taskTransition).mockImplementation(async () => {
      answerWith([doneNote({ taskId: "t1", googleTaskId: "gt-1" })]);
      return { taskId: "t1", newTaskHash: "hash-new", bucket: "archive", syncStatus: "syncing" };
    });
    await act(async () => {
      completeButtons(container)[0].click();
    });
    expect(container.querySelector(".today-panel-done .today-sync-badge")?.textContent).toBe(
      translate("ko", label),
    );
  });

  const requestOf = (over: Partial<OutboxRecord>): OutboxRecord => ({
    id: "ob-1",
    op: "complete",
    taskPath: "tasks/active/alpha.md",
    googleTaskId: "gt-1",
    googleTaskListId: null,
    status: "ready",
    attempts: 0,
    nextRetryAt: null,
    lastError: null,
    createdAt: "2026-07-21T00:00:00Z",
    updatedAt: "2026-07-21T00:00:00Z",
    ...over,
  });
  const LATER = "2026-07-21T01:00:00Z";

  it.each([
    ["a calendar request sent later", { op: "calendarUpsert", status: "synced" }],
    ["a calendar request that waits for a retry", { op: "calendarDelete", status: "retryNeeded" }],
    ["another task request sent later", { op: "upsert", status: "synced" }],
  ] as const)("keeps the badge of the waiting completion beside %s", async (_, other) => {
    const done = doneNote({ taskId: "t1", googleTaskId: "gt-1" });
    const { container } = await renderExecute(SNAPSHOT, [done], [
      requestOf({}),
      requestOf({ id: "ob-2", updatedAt: LATER, ...other }),
    ]);
    expect(container.querySelector(".today-panel-done .today-sync-badge")?.textContent).toBe(
      translate("ko", "today.sync.status.waiting"),
    );
  });

  it("shows the request of a completion that failed after it was queued", async () => {
    const { container } = await renderExecute();
    vi.mocked(readTodayNotes).mockClear();
    vi.mocked(taskTransition).mockImplementation(async () => {
      vi.mocked(readTaskIntegrations).mockResolvedValue({ records: [requestOf({})], unreadable: [] });
      requestsChanged("/tmp/work"); // as the real command does
      throw new Error("the note could not be moved");
    });
    expect(container.querySelector(".today-sync-status")).toBeNull();
    await act(async () => completeButtons(container)[0].click());
    expect(container.querySelector(".today-notice")).not.toBeNull();
    expect(container.querySelector(".today-sync-status")).not.toBeNull();
    // The command can have changed the note before it stopped.
    expect(readTodayNotes).toHaveBeenCalled();
  });

  it("completes with the revision that a send left in the note", async () => {
    const { container } = await renderExecute();
    // A read that began before the send answers last.
    let late: (notes: TodayNotes) => void = () => {};
    vi.mocked(readTodayNotes).mockImplementationOnce(
      () => new Promise((resolve) => { late = resolve; }),
    );
    await act(async () => requestsChanged("/tmp/work"));
    answerWith(ACTIVE_ROWS.map((row) => ({ ...row, revision: "sent-revision" })));
    await act(async () => requestsChanged("/tmp/work"));
    await act(async () => late(todayNotes(ACTIVE_ROWS)));
    await act(async () => completeButtons(container)[0].click());
    expect(taskTransition).toHaveBeenCalledWith(
      "/tmp/work",
      expect.objectContaining({ kind: "complete", expectedTaskHash: "sent-revision" }),
    );
  });

  it("does not save an open draft over the revision that a send left in the note", async () => {
    const { container } = await renderExecute();
    const sheet = await openSheet(container);
    const input = sheet.querySelector<HTMLInputElement>(".task-schedule-editor input")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "Draft");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const sent = ACTIVE_ROWS.map((row) => ({ ...row, revision: "sent-revision" }));
    answerWith(sent);
    vi.mocked(readTaskMetadata).mockResolvedValue(metadataFor(sent[0]));
    await act(async () => requestsChanged("/tmp/work"));
    expect(input.value).toBe("Draft");
    const submit = sheet.querySelector<HTMLButtonElement>(
      ".task-detail-save-actions button:last-child",
    )!;
    expect(submit.disabled).toBe(true);
    await act(async () => submit.click());
    expect(updateTaskDetails).not.toHaveBeenCalled();
  });

  it.each(["upsert", "reopen"] as const)(
    "does not show a sent %s as the request of a completion made elsewhere",
    async (op) => {
      const done = taskRow("tasks/archive/alpha.md", {
        title: "알파 작업", status: "done", done: DAY, google_task_id: "gt-1",
      });
      const badges = async (...records: Parameters<typeof requestOf>[0][]) => {
        const { container } = await renderExecute(SNAPSHOT, [done], records.map(requestOf));
        return Array.from(
          container.querySelectorAll(".today-panel-done .today-sync-badge"),
          (badge) => badge.textContent,
        );
      };
      const sent = { op, status: "synced" } as const;
      expect(await badges(sent)).toEqual([]);
      // One that is not sent is still shown.
      expect(await badges({ op, status: "ready" })).toEqual([
        translate("ko", "today.sync.status.waiting"),
      ]);
    },
  );

  it("keeps the badge and the undo of a completed note without a taskId", async () => {
    // The request names the note where it was, the answer where it is.
    const moved = taskRow("tasks/archive/alpha.md", {
      title: "알파 작업", status: "done", done: DAY, googleTaskId: "gt-1",
    });
    const { container } = await renderExecute(SNAPSHOT, [moved], [requestOf({})]);
    const badges = container.querySelectorAll(".today-panel-done .today-sync-badge");
    expect(Array.from(badges, (badge) => badge.textContent)).toEqual([
      translate("ko", "today.sync.status.waiting"),
    ]);
    const undo = container.querySelectorAll<HTMLButtonElement>(
      `.today-panel-done button[aria-label="${translate("ko", "today.execute.done.undo")}"]`,
    );
    expect(undo).toHaveLength(1);
    await act(async () => undo[0].click());
    expect(taskTransition).toHaveBeenCalledWith(
      "/tmp/work",
      expect.objectContaining({ kind: "reopen", taskPath: "tasks/archive/alpha.md" }),
    );
  });

  const planOf = (taskId: string): TodaySnapshot => ({
    ...SNAPSHOT,
    plan: { ...PLAN, top: [planItem({ kind: "task", taskId }, 0, 60)] },
  });
  const undoButtons = (container: HTMLElement) =>
    container.querySelectorAll<HTMLButtonElement>(
      `.today-panel-done button[aria-label="${translate("ko", "today.execute.done.undo")}"]`,
    );

  it("undoes the completed note, not a new one at its old path", async () => {
    const reused = taskRow(ALPHA, { title: "알파 작업", status: "active" });
    const { container } = await renderExecute(planOf(ALPHA), [reused, doneNote()]);
    expect(undoButtons(container)).toHaveLength(1);
    await act(async () => undoButtons(container)[0].click());
    expect(taskTransition).toHaveBeenCalledTimes(1);
    expect(taskTransition).toHaveBeenCalledWith(
      "/tmp/work", expect.objectContaining({ kind: "reopen", taskPath: ARCHIVED, taskId: ARCHIVED }),
    );
  });

  it("does not undo when only a new note has the old path", async () => {
    const reused = taskRow(ALPHA, { title: "알파 작업", status: "active" });
    const { container } = await renderExecute(
      planOf(ALPHA),
      todayNotes([reused], {
        completed: [{ title: "알파 작업" }],
        items: { [ALPHA]: { state: "missing" } },
      }),
    );
    expect(undoButtons(container)[0].disabled).toBe(true);
    expect(container.querySelector(".today-panel-done")!.textContent).toContain(
      translate("ko", "today.execute.done.noteGone"),
    );
    await act(async () => undoButtons(container)[0].click());
    expect(taskTransition).not.toHaveBeenCalled();
  });

  // The web names a completed note by its path, also when it has a taskId.
  it.each([
    ["without a taskId", ALPHA, {}],
    ["with a taskId", "t1", { taskId: "t1" }],
    ["with a taskId that the plan names by its path", ALPHA, { taskId: "t1" }],
  ])("shows and undoes a web completion of a note %s", async (_, ref, frontmatter) => {
    const before = taskRow(ALPHA, { title: "알파 작업", status: "active", ...frontmatter });
    const { container } = await renderExecute(planOf(ref), [before]);
    const planRow = () => container.querySelector(".today-panel-top3 .today-exec-row")!;
    expect(planRow().classList.contains("done")).toBe(false);

    answerWith([doneNote(frontmatter)]);
    await act(async () => requestsChanged("/tmp/work")); // as "Apply web changes" does
    expect(planRow().classList.contains("done")).toBe(true);
    expect(undoButtons(container)).toHaveLength(1);

    vi.mocked(taskTransition).mockImplementation(async (_work, request) => {
      answerWith([before]);
      return { taskId: request.taskId, newTaskHash: "h", bucket: "active", syncStatus: "local" };
    });
    await act(async () => undoButtons(container)[0].click());
    expect(taskTransition).toHaveBeenCalledWith(
      "/tmp/work",
      expect.objectContaining({
        kind: "reopen",
        taskPath: ARCHIVED,
        taskId: "taskId" in frontmatter ? "t1" : ARCHIVED,
      }),
    );
    expect(undoButtons(container)).toHaveLength(0);
    expect(planRow().classList.contains("done")).toBe(false);
  });

  const pathPlan = (lane: "top" | "flexible", outcome: string | null = null): TodaySnapshot => ({
    ...SNAPSHOT,
    plan: {
      ...PLAN,
      top: [],
      [lane]: [{ ...planItem({ kind: "task", taskId: ALPHA }, 0, 30), lane, outcome }],
    },
  });

  it("completes the note of an item that names its path, also when the note has a taskId", async () => {
    const { container } = await renderExecute(pathPlan("top"), ACTIVE_ROWS);
    await act(async () => completeButtons(container)[0].click());
    expect(taskTransition).toHaveBeenCalledWith(
      "/tmp/work", expect.objectContaining({ kind: "complete", taskPath: ALPHA, taskId: "t1" }),
    );
  });

  it("shows a waiting completion only on the note that it is for", async () => {
    // Two notes had the same path one after the other; both are archived now.
    const { container } = await renderExecute(SNAPSHOT, [
      doneNote({ googleTaskId: "gt-1" }),
      {
        ...taskRow("tasks/archive/alpha-2.md", { title: "둘째 작업", status: "done", done: DAY }),
        earlierPaths: [ALPHA],
      },
    ], [requestOf({})]);
    const waiting = Array.from(container.querySelectorAll(".today-panel-done li"))
      .filter((row) => row.querySelector(".today-sync-badge"))
      .map((row) => row.textContent);
    expect(waiting).toHaveLength(1);
    expect(waiting[0]).toContain("알파 작업");
  });

  it.each(["top", "flexible"] as const)(
    "shows the title of the note that a completion changes, %s",
    async (lane) => {
      // Another note has the old path of the item now.
      const other = taskRow(ALPHA, { title: "다른 작업", status: "active" });
      const moved = {
        ...taskRow("tasks/backlog/alpha.md", { title: "알파 작업", status: "active" }),
        earlierPaths: [ALPHA],
      };
      const { container } = await renderExecute(pathPlan(lane, "보고서 끝내기"), [other, moved]);
      const row = container.querySelector(".today-exec-row")!;
      expect(row.textContent).toContain("보고서 끝내기");
      expect(row.textContent).toContain("알파 작업");
      expect(row.textContent).not.toContain("다른 작업");
      await act(async () => completeButtons(container)[0].click());
      expect(taskTransition).toHaveBeenCalledWith(
        "/tmp/work", expect.objectContaining({ taskPath: moved.relPath }),
      );
    },
  );

  it.each(["top", "flexible"] as const)(
    "shows a completed item with its badge and no complete button, %s",
    async (lane) => {
      // A create request has no Google ID yet and names the path before the move.
      const { container } = await renderExecute(pathPlan(lane), [doneNote()], [
        requestOf({ op: "upsert", googleTaskId: undefined }),
      ]);
      const row = container.querySelector(".today-exec-row")!;
      expect(row.classList.contains("done")).toBe(true);
      expect(completeButtons(container)).toHaveLength(0);
      const badges = container.querySelectorAll(".today-exec-row .today-sync-badge");
      expect(Array.from(badges, (badge) => badge.textContent)).toEqual(
        Array(2).fill(translate("ko", "today.sync.status.waiting")),
      );
    },
  );

  it("does not show a cancelled item as done or open", async () => {
    const cancelled = { ...taskRow(ARCHIVED, { title: "알파 작업", status: "cancelled" }), earlierPaths: [ALPHA] };
    const { container } = await renderExecute(pathPlan("top"), [cancelled]);
    const row = container.querySelector(".today-exec-row")!;
    expect(row.classList.contains("done")).toBe(false);
    expect(row.textContent).toContain(translate("ko", "today.review.deferred.cancelled"));
    expect(completeButtons(container)).toHaveLength(0);
  });

  it.each([
    ["missing", { state: "missing" }],
    ["duplicateTaskId", { state: "uncertain", reason: "duplicateTaskId" }],
    ["logUnreadable", { state: "uncertain", reason: "logUnreadable" }],
    ["moveNotLogged", { state: "uncertain", reason: "moveNotLogged" }],
  ] as const)("says why an item has no note and does not complete it: %s", async (reason, item) => {
    const { container } = await renderExecute(
      pathPlan("top"), todayNotes(ACTIVE_ROWS, { items: { [ALPHA]: item } }),
    );
    expect(container.querySelector(".today-exec-row")!.textContent).toContain(
      translate("ko", `today.notes.reason.${reason}`),
    );
    expect(completeButtons(container)[0].disabled).toBe(true);
  });

  it("completes nothing and says no reason before the first answer", async () => {
    const { container } = await renderExecute(SNAPSHOT, new Promise(() => {}));
    const buttons = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".today-exec-complete"),
    );
    expect(buttons.length).toBeGreaterThan(0);
    expect(buttons.every((button) => button.disabled)).toBe(true);
    for (const reason of ["missing", "duplicateTaskId", "logUnreadable", "moveNotLogged"]) {
      expect(container.textContent).not.toContain(translate("ko", `today.notes.reason.${reason}`));
    }
    const done = container.querySelector(".today-panel-done")!;
    expect(done.textContent).toContain(translate("ko", "today.notes.unread"));
    expect(done.textContent).not.toContain(translate("ko", "today.execute.done.empty"));
  });

  it("completes nothing when the first read fails, and says why", async () => {
    const { container } = await renderExecute(
      SNAPSHOT,
      Promise.reject(new Error("folder is locked")),
    );
    expect(container.querySelector(".today-notice")!.textContent).toContain("folder is locked");
    const buttons = Array.from(
      container.querySelectorAll<HTMLButtonElement>(".today-exec-complete"),
    );
    expect(buttons.length).toBeGreaterThan(0);
    expect(buttons.every((button) => button.disabled)).toBe(true);
  });

  it("keeps the last answer and says so when a read fails, and can read again", async () => {
    const { container } = await renderExecute(SNAPSHOT, [doneNote({ taskId: "t1" })]);
    vi.mocked(readTodayNotes).mockRejectedValue(new Error("no access"));
    await act(async () => requestsChanged("/tmp/work"));
    const notice = () => container.querySelector(".today-notice");
    expect(notice()?.textContent).toContain(
      translate("ko", "today.notes.unreadable", { reason: "no access" }),
    );
    expect(undoButtons(container)).toHaveLength(1);
    answerWith(ACTIVE_ROWS);
    await act(async () => notice()!.querySelector("button")!.click());
    expect(notice()).toBeNull();
    expect(undoButtons(container)).toHaveLength(0);
  });

  it("says that the event log could not be read", async () => {
    const { container } = await renderExecute(
      SNAPSHOT, todayNotes(ACTIVE_ROWS, { logError: "line 3" }),
    );
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.notes.logUnreadable", { reason: "line 3" }),
    );
  });

  it("sends one completion while the command and the read after it run", async () => {
    const { container } = await renderExecute();
    let finish: () => void = () => {};
    vi.mocked(taskTransition).mockImplementation(() => new Promise((resolve) => {
      finish = () => resolve({ taskId: "t1", newTaskHash: "h", bucket: "archive", syncStatus: "local" });
    }));
    await act(async () => completeButtons(container)[0].click());
    expect(completeButtons(container)[0].disabled).toBe(true);
    expect(completeButtons(container)[1].disabled).toBe(false);
    let land: (notes: TodayNotes) => void = () => {};
    vi.mocked(readTodayNotes).mockImplementation(() => new Promise((resolve) => { land = resolve; }));
    await act(async () => finish());
    expect(completeButtons(container)[0].disabled).toBe(true);
    await act(async () => completeButtons(container)[0].click());
    expect(taskTransition).toHaveBeenCalledTimes(1);
    await act(async () => land(todayNotes(ACTIVE_ROWS)));
    expect(completeButtons(container)[0].disabled).toBe(false);
  });

  it("reads the queue again after the day is opened, which settles open requests", async () => {
    const done = doneNote({ taskId: "t1", googleTaskId: "gt-1" });
    const { container, rescan } = await renderExecute(SNAPSHOT, [done], [
      requestOf({ status: "syncing" }),
    ]);
    vi.mocked(readTaskIntegrations).mockResolvedValue({
      records: [requestOf({ status: "authBlocked", lastError: "provider_outcome_unknown: lost" })],
      unreadable: [],
    });
    await act(async () => rescan());
    expect(container.querySelector(".today-panel-done .today-sync-badge")?.textContent).toBe(
      translate("ko", "today.sync.status.verifyExternal"),
    );
  });

  it("shows a conflict notice and reloads on task_conflict", async () => {
    const { container, reload } = await renderExecute();
    vi.mocked(taskTransition).mockRejectedValue(
      new IpcError({ code: "task_conflict", message: "expected hash a, found b" }),
    );
    await act(async () => {
      completeButtons(container)[0].click();
    });
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.execute.conflict"),
    );
    expect(reload).toHaveBeenCalled();
    expect(taskTransition).toHaveBeenCalledTimes(1);
  });

  it("says that a task is already completed and reads the tasks again", async () => {
    const { container } = await renderExecute();
    vi.mocked(readTodayNotes).mockClear();
    vi.mocked(taskTransition).mockRejectedValue(
      new IpcError({ code: "task_state_conflict", message: "the note is done" }),
    );
    await act(async () => {
      completeButtons(container)[0].click();
    });
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.execute.alreadyDone"),
    );
    expect(readTodayNotes).toHaveBeenCalled();
    // Nothing was completed here, so no row claims it.
    expect(container.querySelector(".today-panel-done")?.textContent).toContain(
      translate("ko", "today.execute.done.empty"),
    );
  });

  it("offers a completion again only while the done note is not in the archive", async () => {
    const stopped = taskRow(ALPHA, { taskId: "t1", title: "알파 작업", status: "done", done: DAY });
    const { container } = await renderExecute(SNAPSHOT, [stopped, ...ACTIVE_ROWS.slice(1)]);
    vi.mocked(taskTransition).mockRejectedValue(
      new IpcError({ code: "task_web_change_waiting", message: "a web change waits" }),
    );
    const row = [...container.querySelectorAll("li")].find((item) =>
      item.textContent?.includes("알파 작업"),
    )!;
    const again = row.querySelector<HTMLButtonElement>(".today-exec-complete")!;
    expect(again.disabled).toBe(false);
    await act(async () => {
      again.click();
    });
    expect(taskTransition).toHaveBeenCalledWith(
      "/tmp/work",
      expect.objectContaining({ kind: "complete", taskPath: ALPHA }),
    );
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.execute.webWaiting"),
    );
    await act(async () => requestsChanged("/tmp/work")); // as "Apply web changes" does
    expect(container.querySelector(".today-notice")).toBeNull();

    vi.mocked(taskTransition).mockRejectedValue(
      new IpcError({ code: "task_web_change_unreadable", message: "a web change is damaged" }),
    );
    await act(async () => {
      again.click();
    });
    const notice = container.querySelector(".today-notice")?.textContent;
    expect(notice).toContain(translate("ko", "today.execute.webUnreadable"));
    expect(notice).toContain("a web change is damaged");
    await act(async () => requestsChanged("/tmp/work"));
    expect(container.querySelector(".today-notice")).toBeNull();
  });

  it("offers no completion of a done note in the archive", async () => {
    const { container } = await renderExecute(SNAPSHOT, [
      doneNote({ taskId: "t1" }),
      ...ACTIVE_ROWS.slice(1),
    ]);
    const row = [...container.querySelectorAll("li")].find((item) =>
      item.textContent?.includes("알파 작업"),
    )!;
    expect(row.querySelector(".today-exec-complete")).toBeNull();
  });

  it("says that there is nothing to undo when the note is not closed", async () => {
    const done = taskRow("tasks/archive/done8.md", { taskId: "t8", status: "done", done: DAY });
    const { container } = await renderExecute(SNAPSHOT, [...ACTIVE_ROWS, done]);
    vi.mocked(readTodayNotes).mockClear();
    vi.mocked(taskTransition).mockRejectedValue(
      new IpcError({ code: "task_state_conflict", message: "the note is active" }),
    );
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>(
          `.today-panel-done button[aria-label="${translate("ko", "today.execute.done.undo")}"]`,
        )!
        .click();
    });
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.execute.notDone"),
    );
    expect(readTodayNotes).toHaveBeenCalled();
  });

  it("always renders the Done Today section, with an empty state when idle", async () => {
    const { container } = await renderExecute();
    const donePanel = container.querySelector(".today-panel-done")!;
    expect(donePanel.textContent).toContain(translate("ko", "today.execute.done.title"));
    expect(donePanel.textContent).toContain(translate("ko", "today.execute.done.empty"));
  });

  it("issues a reopen transition from the Done Today undo action", async () => {
    const rows: FixtureRow[] = [
      ...ACTIVE_ROWS,
      taskRow("tasks/archive/done8.md", {
        taskId: "t8",
        title: "완료된 작업",
        status: "done",
        done: DAY,
        completedAt: "2026-07-21T10:00:00+09:00",
      }),
    ];
    const bucketTargets = { active: "done8-2.md" };
    rows[3].bucketTargets = bucketTargets;
    const { container } = await renderExecute(SNAPSHOT, rows);
    const donePanel = container.querySelector(".today-panel-done")!;
    expect(donePanel.textContent).toContain("완료된 작업");
    const undo = Array.from(donePanel.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.getAttribute("aria-label") === translate("ko", "today.execute.done.undo"),
    )!;
    vi.mocked(taskTransition).mockResolvedValue({
      taskId: "t8",
      newTaskHash: "hash-new",
      bucket: "active",
      syncStatus: "local",
    });
    await act(async () => {
      undo.click();
    });
    expect(taskTransition).toHaveBeenCalledWith(
      "/tmp/work",
      expect.objectContaining({
        kind: "reopen", taskPath: "tasks/archive/done8.md", expectedTaskHash: rows[3].revision, bucketTargets,
      }),
    );
  });

  it("uses the saved revision and bucket targets for a second sheet edit when the rescan fails", async () => {
    const { container } = await renderExecute();
    const sheet = await openSheet(container);
    const saved = {
      ...ACTIVE_ROWS[0],
      revision: "saved-revision",
      bucketTargets: { backlog: "alpha-2.md" },
      frontmatter: { ...ACTIVE_ROWS[0].frontmatter, title: "First edit" },
    };
    vi.mocked(readTodayNotes).mockRejectedValue(new Error("scan unavailable"));
    vi.mocked(updateTaskDetails).mockResolvedValue(saved);
    vi.mocked(readTaskMetadata).mockResolvedValue(metadataFor(saved, "saved body"));
    await editSheetTitle(sheet, "First edit");
    await editSheetTitle(sheet, "Second edit");
    expect(updateTaskDetails).toHaveBeenCalledTimes(2);
    expect(updateTaskDetails).toHaveBeenLastCalledWith(
      "/tmp/work", saved.relPath, expect.objectContaining({ title: "Second edit", body: "saved body" }),
      saved.revision, null, saved.bucketTargets,
    );
  });

  it.each(["unreadable", "removed", "archived"])(
    "keeps the rejected sheet draft visible when a rescan finds the task %s",
    async (outcome) => {
      const { container, reload, rescan } = await renderExecute();
      vi.mocked(readTaskMetadata).mockResolvedValue(metadataFor(ACTIVE_ROWS[0], "draft body"));
      const sheet = await openSheet(container);
      vi.mocked(updateTaskDetails).mockRejectedValueOnce(
        new IpcError({ code: "task_conflict", message: "note moved" }),
      );
      vi.mocked(readTaskMetadata).mockRejectedValue(new Error("note missing"));
      if (outcome === "removed") answerWith([]);
      if (outcome === "archived") {
        const archived = taskRow("tasks/archive/alpha.md", { taskId: "t1", title: "Archived", status: "done" });
        answerWith([archived]);
        vi.mocked(readTaskMetadata).mockImplementation(async (_, relPath) => {
          if (relPath !== archived.relPath) throw new Error("note moved");
          return metadataFor(archived, "archived body");
        });
      }
      await editSheetTitle(sheet, "Keep this draft");
      expect(reload).toHaveBeenCalledTimes(1);
      await act(async () => rescan());
      expect(document.querySelector(".task-sheet")).toBe(sheet);
      const title = sheet.querySelector<HTMLInputElement>(".task-schedule-editor input");
      expect(title?.value).toBe("Keep this draft");
      expect(title?.readOnly).toBe(true);
      expect(sheet.querySelector("textarea")?.value).toBe("draft body");
      expect(sheet.querySelector('[role="alert"]')?.textContent).toContain(translate("ko", "tasks.detail.conflict"));
      const [reset, submit] = sheet.querySelectorAll<HTMLButtonElement>(".task-detail-save-actions button");
      expect(submit.disabled).toBe(true);
      if (outcome === "archived") {
        await act(async () => reset.click());
        expect(title?.value).toBe("Archived");
        expect(sheet.querySelector("textarea")?.value).toBe("archived body");
        expect(submit.disabled).toBe(true);
      }
      expect(updateTaskDetails).toHaveBeenCalledTimes(1);
    },
  );

  it("keeps the rejected draft of a note without a taskId when the note moves", async () => {
    const before = taskRow(ALPHA, { title: "알파 작업", status: "active" });
    const { container, rescan } = await renderExecute(planOf(ALPHA), [before]);
    vi.mocked(readTaskMetadata).mockResolvedValue(metadataFor(before, "draft body"));
    const sheet = await openSheet(container);
    vi.mocked(updateTaskDetails).mockRejectedValueOnce(
      new IpcError({ code: "task_conflict", message: "note moved" }),
    );
    const archived = doneNote();
    answerWith([archived]);
    vi.mocked(readTaskMetadata).mockResolvedValue(metadataFor(archived, "archived body"));
    await editSheetTitle(sheet, "Keep this draft");
    await act(async () => rescan());
    const title = sheet.querySelector<HTMLInputElement>(".task-schedule-editor input")!;
    expect(title.value).toBe("Keep this draft");
    expect(sheet.querySelector("textarea")?.value).toBe("draft body");
    expect(sheet.querySelector('[role="alert"]')?.textContent).toContain(translate("ko", "tasks.detail.conflict"));
    const [reset, submit] = sheet.querySelectorAll<HTMLButtonElement>(".task-detail-save-actions button");
    expect(submit.disabled).toBe(true);
    await act(async () => reset.click());
    expect(title.value).toBe(archived.frontmatter.title);
    expect(sheet.querySelector("textarea")?.value).toBe("archived body");
  });

  it("opens the task sheet from a plan row and closes it on Escape", async () => {
    const { container } = await renderExecute();
    const row = container.querySelector<HTMLElement>(".today-panel-top3 .today-exec-row")!;
    await act(async () => {
      row.click();
    });
    const dialog = document.body.querySelector('[role="dialog"]');
    expect(dialog).not.toBeNull();
    const titleInput = dialog!.querySelector<HTMLInputElement>(".task-schedule-editor input")!;
    expect(titleInput.value).toBe("알파 작업");
    await act(async () => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(document.body.querySelector('[role="dialog"]')).toBeNull();
  });

  it("opens the task sheet from a plan row via keyboard (Enter)", async () => {
    const { container } = await renderExecute();
    const row = container.querySelector<HTMLElement>(".today-panel-top3 .today-exec-row")!;
    await act(async () => {
      row.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    });
    expect(document.body.querySelector('[role="dialog"]')).not.toBeNull();
  });

  it("does not open the sheet when an inner row button handles the key", async () => {
    const { container } = await renderExecute();
    const pin = container.querySelector<HTMLElement>(
      ".today-panel-top3 .today-exec-row .today-icon-button",
    )!;
    await act(async () => {
      pin.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    });
    expect(document.body.querySelector('[role="dialog"]')).toBeNull();
  });

  it("keeps every pin and move that was chosen before the first one was stored", async () => {
    const queued = { ...PLAN.top[2], lane: "flexible" as const, order: 0 };
    const plan = { ...PLAN, top: PLAN.top.slice(0, 2), flexible: [queued] };
    const { container, mutate } = await renderExecute({ ...SNAPSHOT, plan });
    // As the backend: the answer holds the plan that was sent.
    mutate.mockImplementation(async (mutation) => ({
      ...SNAPSHOT,
      plan: mutation.type === "setPlan" ? mutation.plan : plan,
    }));
    const pins = container.querySelectorAll<HTMLButtonElement>(
      ".today-panel-top3 button[aria-pressed]",
    );
    const promote = container.querySelector<HTMLButtonElement>(
      `button[aria-label="${translate("ko", "today.execute.flexible.promote")}"]`,
    )!;
    await act(async () => {
      pins[0].click();
      pins[1].click();
      promote.click();
    });
    const last = mutate.mock.calls.at(-1)![0];
    if (last.type !== "setPlan") throw new Error("no plan was written");
    expect(last.plan.top.slice(0, 2).map((item) => item.pinned))
      .toEqual(plan.top.map((item) => !item.pinned));
    expect(last.plan.top[2].itemRef).toEqual(plan.flexible[0].itemRef);
  });

  // --- Selective calendar sync ------------------------------------------------

  function blockSnapshot(calendarSync: DailyPlanItem["calendarSync"]): TodaySnapshot {
    return {
      ...SNAPSHOT,
      plan: {
        ...PLAN,
        top: [
          {
            ...planItem({ kind: "task", taskId: "t1" }, 0, 60),
            proposedBlock: {
              startIso: `${DAY}T10:00:00+09:00`,
              endIso: `${DAY}T11:00:00+09:00`,
            },
            calendarSync,
          },
        ],
      },
    };
  }

  function fixedPanel(container: HTMLElement): HTMLElement {
    return container.querySelector<HTMLElement>(".today-panel-fixed")!;
  }

  function linkButton(panel: HTMLElement, label: string): HTMLButtonElement {
    return Array.from(panel.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(label),
    )!;
  }

  it("opts a fixed block into calendar sync via setCalendarSync", async () => {
    const { container, mutate } = await renderExecute(blockSnapshot({ status: "none" }));
    const add = linkButton(fixedPanel(container), translate("ko", "today.calendar.add"));
    await act(async () => {
      add.click();
    });
    expect(mutate).toHaveBeenCalledWith({
      type: "setCalendarSync",
      itemRef: { kind: "task", taskId: "t1" },
      selected: true,
      destination: null,
    });
    expect(todayCalendarPublish).not.toHaveBeenCalled();
  });

  it("publishes selected blocks for the day on demand", async () => {
    const snapshot = blockSnapshot({ status: "selected", destination: null });
    const { container, reload } = await renderExecute(snapshot);
    vi.mocked(todayCalendarPublish).mockResolvedValue({
      published: 1,
      failed: 0,
      blocked: false,
      snapshot: blockSnapshot({ status: "synced", eventId: "evt-1" }),
    });
    const publish = linkButton(fixedPanel(container), translate("ko", "today.calendar.publishNow"));
    await act(async () => {
      publish.click();
    });
    expect(todayCalendarPublish).toHaveBeenCalledWith("/tmp/work", DAY, "rev-1", null, null);
    expect(reload).toHaveBeenCalled();
  });

  it("shows a non-color synced badge for published blocks", async () => {
    const { container } = await renderExecute(
      blockSnapshot({ status: "synced", eventId: "evt-1" }),
    );
    const badge = fixedPanel(container).querySelector(".today-sync-badge")!;
    expect(badge.textContent).toContain(translate("ko", "today.calendar.synced"));
    expect(badge.classList.contains("warn")).toBe(false);
  });

  it("shows the error message and retries via re-select + publish", async () => {
    const { container, mutate } = await renderExecute(
      blockSnapshot({ status: "error", message: "network unreachable" }),
    );
    const panel = fixedPanel(container);
    const warn = panel.querySelector(".today-sync-badge.warn")!;
    expect(warn.getAttribute("title")).toBe("network unreachable");
    vi.mocked(todayCalendarPublish).mockResolvedValue({
      published: 1,
      failed: 0,
      blocked: false,
      snapshot: blockSnapshot({ status: "synced", eventId: "evt-2" }),
    });
    await act(async () => {
      linkButton(panel, translate("ko", "today.calendar.retry")).click();
    });
    // Retry re-selects first (clears the error), then publishes with the
    // fresh revision that mutation returned.
    expect(mutate).toHaveBeenCalledWith({
      type: "setCalendarSync",
      itemRef: { kind: "task", taskId: "t1" },
      selected: true,
      destination: null,
    });
    expect(todayCalendarPublish).toHaveBeenCalledWith("/tmp/work", DAY, "rev-2", null, null);
  });

  it("lets go of an event that Google refused, so that it can go to another calendar", async () => {
    const { container, mutate } = await renderExecute(
      blockSnapshot({ status: "error", destination: "deleted-calendar", message: "404 notFound" }),
    );
    const remove = linkButton(fixedPanel(container), translate("ko", "today.calendar.remove"));
    await act(async () => remove.click());
    expect(mutate).toHaveBeenCalledWith({
      type: "setCalendarSync",
      itemRef: { kind: "task", taskId: "t1" },
      selected: false,
      destination: null,
    });
    expect(todayCalendarPublish).not.toHaveBeenCalled();
  });

  it("asks for a check instead of a retry when the event may already exist", async () => {
    const { container, mutate } = await renderExecute(
      blockSnapshot({
        status: "error",
        destination: "cal-1",
        message: "provider_outcome_unknown: gws gave no answer",
      }),
    );
    const panel = fixedPanel(container);
    expect(panel.textContent).toContain(translate("ko", "today.calendar.status.unconfirmed"));
    expect(linkButton(panel, translate("ko", "today.calendar.retry"))).toBeUndefined();
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.calendar.unconfirmed"),
    );
    await act(async () => {
      linkButton(panel, translate("ko", "today.calendar.clearUnconfirmed")).click();
    });
    expect(mutate).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "setCalendarSync",
        itemRef: { kind: "task", taskId: "t1" },
        selected: false,
        confirmed: true,
      }),
    );
    expect(todayCalendarPublish).not.toHaveBeenCalled();
  });

  it("does not say that publishing stopped when only the result is unknown", async () => {
    // What Rust returns for a keyring banner with exit 1.
    const unknown = blockSnapshot({
      status: "error",
      destination: "cal-1",
      message: "provider_outcome_unknown: gws gave no answer",
    });
    vi.mocked(todayCalendarPublish).mockResolvedValue({
      published: 0,
      failed: 0,
      blocked: false,
      signInRequired: false,
      blockedError: null,
      snapshot: unknown,
    });
    const { container, reload } = await renderExecute(
      blockSnapshot({ status: "selected", destination: null }),
    );
    await act(async () => {
      linkButton(fixedPanel(container), translate("ko", "today.calendar.publishNow")).click();
    });
    expect(reload).toHaveBeenCalled();
    expect(container.querySelector(".today-notice")).toBeNull();
    const after = await renderExecute(unknown);
    expect(after.container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.calendar.unconfirmed"),
    );
  });

  it("names the unreadable list of sent events and what to do", async () => {
    // The shape `From<String>` in ipc_error.rs gives an error without a code.
    vi.mocked(todayCalendarPublish).mockRejectedValue({
      toString: () =>
        ": today_inserts_unreadable: Maru cannot read .maru/today/x.inserts.json",
    });
    const { container } = await renderExecute(
      blockSnapshot({ status: "selected", destination: null }),
    );
    await act(async () => {
      linkButton(fixedPanel(container), translate("ko", "today.calendar.publishNow")).click();
    });
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      "Maru cannot read .maru/today/x.inserts.json",
    );
  });

  it("lists an unconfirmed event whose item left the plan and clears it", async () => {
    const itemRef = { kind: "task", taskId: "gone" } as const;
    const { container, mutate } = await renderExecute({
      ...SNAPSHOT,
      unconfirmedEvents: [
        {
          itemRef,
          title: "사라진 작업",
          block: {
            startIso: `${DAY}T10:00:00+09:00`,
            endIso: `${DAY}T11:00:00+09:00`,
          },
          destination: "cal-1",
        },
      ],
    });
    const notice = container.querySelector<HTMLElement>(".today-unconfirmed-events")!;
    expect(notice.textContent).toContain("사라진 작업");
    await act(async () => {
      linkButton(notice, translate("ko", "today.calendar.clearUnconfirmed")).click();
    });
    expect(mutate).toHaveBeenCalledWith({
      type: "setCalendarSync",
      itemRef,
      selected: false,
      destination: null,
      confirmed: true,
    });
  });

  it("reads the day again after a publish that failed, which may have sent events", async () => {
    vi.mocked(todayCalendarPublish).mockRejectedValue(
      new Error("calendar_publish_local_commit_failed: remote published=1, failed=0"),
    );
    const { container, reload } = await renderExecute(
      blockSnapshot({ status: "selected", destination: null }),
    );
    await act(async () => {
      linkButton(fixedPanel(container), translate("ko", "today.calendar.publishNow")).click();
    });
    expect(reload).toHaveBeenCalledTimes(1);
    expect(container.querySelector(".today-notice")).not.toBeNull();
  });

  it("surfaces an auth-blocked publish without marking items failed", async () => {
    const { container } = await renderExecute(
      blockSnapshot({ status: "selected", destination: null }),
    );
    vi.mocked(todayCalendarPublish).mockResolvedValue({
      published: 0,
      failed: 0,
      blocked: true,
      snapshot: blockSnapshot({ status: "selected", destination: null }),
    });
    await act(async () => {
      linkButton(fixedPanel(container), translate("ko", "today.calendar.publishNow")).click();
    });
    expect(container.querySelector(".today-notice")?.textContent).toContain(
      translate("ko", "today.calendar.blocked"),
    );
  });

  it("shows a refused completion beside the notice of a blocked publish", async () => {
    const { container } = await renderExecute(
      blockSnapshot({ status: "selected", destination: null }),
    );
    vi.mocked(todayCalendarPublish).mockResolvedValue({
      published: 0,
      failed: 0,
      blocked: true,
      snapshot: blockSnapshot({ status: "selected", destination: null }),
    });
    await act(async () => {
      linkButton(fixedPanel(container), translate("ko", "today.calendar.publishNow")).click();
    });
    vi.mocked(taskTransition).mockRejectedValue(
      new IpcError({ code: "task_state_conflict", message: "the note is done" }),
    );
    await act(async () => {
      completeButtons(container)[0].click();
    });
    const notices = [...container.querySelectorAll(".today-notice")].map((el) => el.textContent);
    expect(notices).toEqual([
      translate("ko", "today.execute.alreadyDone"),
      translate("ko", "today.calendar.blocked"),
    ]);
  });

  it("names the failure that stopped a publish instead of asking for a sign-in", async () => {
    const { container } = await renderExecute(
      blockSnapshot({ status: "selected", destination: null }),
    );
    vi.mocked(todayCalendarPublish).mockResolvedValue({
      published: 0,
      failed: 0,
      blocked: true,
      signInRequired: false,
      blockedError: "error[api]: Missing calendar ID",
      snapshot: blockSnapshot({ status: "selected", destination: null }),
    });
    await act(async () => {
      linkButton(fixedPanel(container), translate("ko", "today.calendar.publishNow")).click();
    });
    const notice = container.querySelector(".today-notice")?.textContent;
    expect(notice).toContain("error[api]: Missing calendar ID");
    expect(notice).not.toContain(translate("ko", "today.calendar.blocked"));
  });
});
