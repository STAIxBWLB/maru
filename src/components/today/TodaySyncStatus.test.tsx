// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleContext, t as translate } from "../../lib/i18n";
import "../../lib/i18n/testing";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import type {
  DrainOutcome,
  OutboxListing,
  OutboxRecord,
  TodaySnapshot,
  UnfinishedRequest,
  WebActionSummary,
} from "../../lib/today";
import { requestsChanged, resetSyncStateForTests } from "../../lib/todaySyncStore";
import type { TodayContextValue } from "./todayContext";
import { TodayContext } from "./todayContext";
import { TodaySyncStatus } from "./TodaySyncStatus";

vi.mock("../../lib/today", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/today")>();
  return {
    ...original,
    readTaskIntegrations: vi.fn(),
    taskIntegrationsRetry: vi.fn(),
    webActionRepairTaskListLinkage: vi.fn(),
    taskIntegrationsDrain: vi.fn(),
    webActionsScan: vi.fn(),
    webActionsApply: vi.fn(),
    webActionsImportTop: vi.fn(),
  };
});

import {
  readTaskIntegrations,
  taskIntegrationsDrain,
  taskIntegrationsRetry,
  webActionRepairTaskListLinkage,
  webActionsApply,
  webActionsImportTop,
  webActionsScan,
} from "../../lib/today";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function record(overrides: Partial<OutboxRecord>): OutboxRecord {
  return {
    id: "ob-1",
    op: "complete",
    taskPath: "tasks/active/alpha.md",
    googleTaskId: "gt-1",
    googleTaskListId: null,
    status: "synced",
    attempts: 1,
    nextRetryAt: null,
    lastError: null,
    createdAt: "2026-07-21T00:00:00Z",
    updatedAt: "2026-07-21T00:01:00Z",
    recordRevision: "record-revision-1",
    ...overrides,
  };
}

function unfinished(overrides: Partial<UnfinishedRequest>): UnfinishedRequest {
  return {
    id: "ob-1",
    relPath: "tasks/active/alpha.md",
    state: "failed",
    reason: "",
    signInRequired: false,
    updatedAt: "2026-07-21T00:01:00Z",
    attempts: 1,
    ...overrides,
  };
}

function webAction(overrides: Partial<WebActionSummary> = {}): WebActionSummary {
  return {
    receiptPath: "shared/web/task-actions/pending/2026-08/wa-1.yaml",
    id: "wa-1",
    operation: "complete",
    taskPath: "tasks/active/alpha.md",
    requestedAt: "2026-08-16T00:00:00Z",
    requestedBy: "web:owner@example.com",
    state: "pending",
    reason: null,
    ...overrides,
  };
}

const contextReload = vi.fn(async () => null);
const roots: Root[] = [];

const listing = (
  records: OutboxRecord[],
  unreadable: OutboxListing["unreadable"] = [],
): OutboxListing => ({ records, unreadable });

async function renderSection(
  records: OutboxRecord[],
  pending: WebActionSummary[] = [],
  topPending = false,
  topTruncated = 0,
  taskListFromWorkspace = false,
  defaultTaskList: string | null = "list-default",
): Promise<HTMLElement> {
  vi.mocked(readTaskIntegrations).mockResolvedValue(listing(records));
  vi.mocked(webActionsScan).mockResolvedValue(pending);
  vi.mocked(webActionsImportTop).mockResolvedValue(
    topPending
      ? { imported: 3, changed: true, truncated: topTruncated, reason: "pending" }
      : { imported: 0, changed: false, truncated: topTruncated, reason: "already_current" },
  );
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  roots.push(root);
  await renderWorkspace(root, "/tmp/work", taskListFromWorkspace, defaultTaskList);
  return container;
}

async function renderWorkspace(
  root: Root,
  workPath: string,
  taskListFromWorkspace = false,
  defaultTaskList: string | null = "list-default",
): Promise<void> {
  const contextValue: TodayContextValue = {
    workPath,
    settings: { ...DEFAULT_MARU_SETTINGS.tasks.today, autoPlan: false },
    timezone: "Asia/Seoul",
    gwsBinary: "/opt/gws",
    defaultTaskList,
    taskListFromWorkspace,
    snapshot: { logicalDay: "2026-08-16" } as TodaySnapshot,
    loading: false,
    mutate: vi.fn(async () => null),
    reload: contextReload,
  };
  await act(async () => {
    root.render(
      <LocaleContext.Provider
        value={{ locale: "ko", setLocale: () => {}, t: (key, vars) => translate("ko", key, vars) }}
      >
        <TodayContext.Provider value={contextValue}>
          <TodaySyncStatus />
        </TodayContext.Provider>
      </LocaleContext.Provider>,
    );
  });
}

/** Close the panel, as a change of the stage does, and open it again. */
async function closePanel(): Promise<void> {
  await unmountReactRoot(roots.pop()!);
  document.body.innerHTML = "";
}

async function reopenPanel(): Promise<HTMLElement> {
  const container = document.createElement("div");
  document.body.appendChild(container);
  roots.push(createRoot(container));
  await renderWorkspace(roots[roots.length - 1], "/tmp/work");
  await act(async () => {
    headerButton(container).click();
  });
  return container;
}

function headerButton(container: HTMLElement): HTMLButtonElement {
  return container.querySelector<HTMLButtonElement>(".today-sync-status-header")!;
}

/** Click the control with this text, also in a dialog. */
async function press(key: Parameters<typeof translate>[1]): Promise<void> {
  const button = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
    (item) => item.textContent?.trim() === translate("ko", key),
  );
  expect(button, key).toBeDefined();
  await act(async () => {
    button!.click();
  });
}

function results(container: HTMLElement): (string | null)[] {
  return Array.from(container.querySelectorAll(".today-sync-web-result"), (p) => p.textContent);
}

const dialogRows = () =>
  Array.from(document.querySelectorAll(".today-sync-refresh-list li"), (li) => li.textContent);

const UNKNOWN = "provider_outcome_unknown: gws gave no answer";

describe("TodaySyncStatus", () => {
  afterEach(async () => {
    for (const root of roots.splice(0)) await unmountReactRoot(root);
    vi.clearAllMocks();
    resetSyncStateForTests();
    document.body.innerHTML = "";
  });

  it("renders nothing when the outbox and the web receipts are both empty", async () => {
    const container = await renderSection([]);
    expect(container.querySelector(".today-sync-status")).toBeNull();
  });

  it("surfaces pending web receipts even with an empty outbox", async () => {
    const container = await renderSection([], [webAction()]);
    expect(container.querySelector(".today-sync-status")).not.toBeNull();
    expect(container.querySelector(".today-sync-status-count.neutral")?.textContent).toContain("1");
  });

  it("keeps the result visible after the last receipt is applied", async () => {
    const container = await renderSection([], [webAction()]);
    vi.mocked(webActionsApply).mockResolvedValue({
      applied: 1,
      skipped: 0,
      stale: 0,
      invalid: 0,
      items: [],
      outboxIds: [],
    });
    await act(async () => {
      headerButton(container).click();
    });
    const apply = container.querySelector<HTMLButtonElement>(".today-sync-web .today-panel-link")!;
    // The receipt clears and queued no outbox row, so both lists go empty.
    vi.mocked(webActionsScan).mockResolvedValue([]);
    await act(async () => {
      apply.click();
    });
    expect(container.querySelector(".today-sync-status")).not.toBeNull();
    expect(container.querySelector(".today-sync-web-result")?.textContent).toContain("Git Sync");
    // No request was queued, so no other waiting request goes out either.
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
  });

  it("offers the import when only the Top 3 changed, with no receipts at all", async () => {
    // A web Top-3 reorder carries no action receipt, so the dry-run preview is
    // the only signal that there is anything to apply.
    const container = await renderSection([], [], true);
    expect(webActionsImportTop).toHaveBeenCalledWith("/tmp/work", "2026-08-16", true, 3);
    expect(container.querySelector(".today-sync-status")).not.toBeNull();
    // Keyed off the dictionary rather than the literal: the lane size is
    // configurable now, so this label no longer names a fixed quantity.
    expect(container.querySelector(".today-sync-status-count.neutral")?.textContent).toContain(
      translate("ko", "today.sync.web.topPendingCount"),
    );
    await act(async () => {
      headerButton(container).click();
    });
    const apply = container.querySelector<HTMLButtonElement>(".today-sync-web .today-panel-link");
    expect(apply).not.toBeNull();
    vi.mocked(webActionsApply).mockResolvedValue({
      applied: 0,
      skipped: 0,
      stale: 0,
      invalid: 0,
      items: [],
      outboxIds: [],
    });
    await act(async () => {
      apply!.click();
    });
    // The real import runs without dryRun, and a change reloads the snapshot.
    expect(webActionsImportTop).toHaveBeenCalledWith("/tmp/work", "2026-08-16", false, 3);
    expect(contextReload).toHaveBeenCalled();
  });

  it("applying web actions asks, sends and reloads, and never commits", async () => {
    const container = await renderSection([], [webAction(), webAction({ id: "wa-2" })]);
    vi.mocked(webActionsApply).mockResolvedValue({
      applied: 1,
      skipped: 0,
      stale: 1,
      invalid: 0,
      items: [],
      outboxIds: ["ob-web"],
    });
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 1, failed: 0, blocked: 0 });
    vi.mocked(webActionsImportTop).mockResolvedValue({
      imported: 2,
      changed: true,
      truncated: 0,
    });
    await act(async () => {
      headerButton(container).click();
    });
    expect(container.querySelector(".today-sync-web-summary")?.textContent).toContain("2");
    const apply = container.querySelector<HTMLButtonElement>(".today-sync-web .today-panel-link")!;
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ id: "ob-other", status: "ready" }), record({ id: "ob-web", status: "ready" })]),
    );
    await act(async () => {
      apply.click();
    });
    expect(webActionsApply).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "list-default",
    );
    // The question names only the request of the applied action, and nothing
    // goes out before the answer.
    expect(dialogRows()).toHaveLength(1);
    expect(document.body.textContent).toContain(translate("ko", "today.sync.web.sendDescription"));
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    await press("today.sync.refreshConfirm");
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    expect(taskIntegrationsDrain).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "/opt/gws",
      ["ob-web"],
    );
    // Result line reports every bucket, and points at Git Sync for the push.
    const result = container.querySelector(".today-sync-web-result")?.textContent ?? "";
    expect(result).toContain("Git Sync");
    expect(result).toContain("재시도 필요 1건");
    // The web-selected Top 3 is reconciled in the same click, and a change
    // reloads the snapshot so the plan on screen matches.
    expect(webActionsImportTop).toHaveBeenCalledWith("/tmp/work", "2026-08-16", false, 3);
    expect(contextReload).toHaveBeenCalled();
  });

  const APPLIED = { applied: 1, skipped: 0, stale: 0, invalid: 0, items: [], outboxIds: ["ob-web"] };

  it("sends nothing when the question after an apply is cancelled", async () => {
    const container = await renderSection([], [webAction()]);
    vi.mocked(webActionsApply).mockResolvedValue(APPLIED);
    await act(async () => {
      headerButton(container).click();
    });
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ id: "ob-web", status: "ready" })]),
    );
    await press("today.sync.web.apply");
    await press("dialog.cancel");
    expect(dialogRows()).toHaveLength(0);
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    // What was applied stays on the screen, and the request can go out later.
    expect(results(container)).toHaveLength(1);
    expect(results(container)[0]).toContain("Git Sync");
    expect(container.querySelector(".today-sync-status-row")?.textContent).toContain(
      translate("ko", "today.sync.status.waiting"),
    );
    await press("today.sync.refresh");
    expect(dialogRows()).toHaveLength(1);
    expect(document.body.textContent).toContain(translate("ko", "today.sync.refreshDescription"));
  });

  it("asks and sends nothing when the requests of an apply cannot be read", async () => {
    const container = await renderSection([], [webAction()]);
    vi.mocked(webActionsApply).mockResolvedValue(APPLIED);
    await act(async () => {
      headerButton(container).click();
    });
    vi.mocked(readTaskIntegrations).mockRejectedValue(new Error("unreadable"));
    await press("today.sync.web.apply");
    expect(dialogRows()).toHaveLength(0);
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    const notListed = translate("ko", "today.sync.web.notListed", { reason: "unreadable" });
    expect(results(container)).toContain(notListed);
    // A later read that works does not hide that nobody was asked.
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ id: "ob-web", status: "ready" })]),
    );
    await act(async () => requestsChanged("/tmp/work"));
    expect(container.querySelectorAll(".today-sync-status-row")).toHaveLength(1);
    expect(results(container)).toContain(notListed);
  });

  it("asks nothing when the section was folded before the question", async () => {
    const container = await renderSection([], [webAction()]);
    let answer: () => void = () => {};
    vi.mocked(webActionsApply).mockImplementationOnce(
      () => new Promise((resolve) => { answer = () => resolve(APPLIED); }),
    );
    await act(async () => headerButton(container).click());
    await press("today.sync.web.apply");
    await act(async () => headerButton(container).click());
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ id: "ob-web", status: "ready" })]),
    );
    await act(async () => answer());
    expect(dialogRows()).toHaveLength(0);
    await act(async () => headerButton(container).click());
    expect(dialogRows()).toHaveLength(0);
    expect(container.querySelectorAll(".today-sync-status-row")).toHaveLength(1);
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
  });

  it.each(["today.sync.web.apply", "today.sync.refresh"] as const)(
    "asks nothing when the section was folded and opened again before the list of %s",
    async (key) => {
      const waiting = [record({ id: "ob-web", status: "ready" })];
      const container = await renderSection(waiting, [webAction()]);
      vi.mocked(webActionsApply).mockResolvedValue(APPLIED);
      await act(async () => headerButton(container).click());
      let answer: () => void = () => {};
      vi.mocked(readTaskIntegrations).mockImplementationOnce(
        () => new Promise((resolve) => { answer = () => resolve(listing(waiting)); }),
      );
      await press(key);
      await act(async () => headerButton(container).click());
      await act(async () => headerButton(container).click());
      await act(async () => answer());
      expect(dialogRows()).toHaveLength(0);
      expect(taskIntegrationsDrain).not.toHaveBeenCalled();
      // The next press asks again.
      await press("today.sync.refresh");
      expect(dialogRows()).toHaveLength(1);
    },
  );

  it.each(["/w/.maru/tasks/outbox/ob-bad.json", "C:\\w\\outbox\\ob-bad.json"])(
    "says that a request of the apply could not be read: %s",
    async (file) => {
      const container = await renderSection([], [webAction()]);
      vi.mocked(webActionsApply).mockResolvedValue({ ...APPLIED, outboxIds: ["ob-web", "ob-bad"] });
      await act(async () => headerButton(container).click());
      vi.mocked(readTaskIntegrations).mockResolvedValue(
        listing(
          [record({ id: "ob-web", status: "ready" })],
          [
            { file: file.replace("ob-bad", "ob-old"), reason: "old damage" },
            { file, reason: "bad JSON" },
          ],
        ),
      );
      await press("today.sync.web.apply");
      expect(results(container)).toContain(
        translate("ko", "today.sync.web.notListed", { reason: "bad JSON" }),
      );
      // The one that could be read is still asked for.
      expect(dialogRows()).toHaveLength(1);
    },
  );

  it.each(["dialog.cancel", "today.sync.refreshConfirm"] as const)(
    "keeps saying that requests of the apply are missing after %s",
    async (answer) => {
      const container = await renderSection([], [webAction()]);
      vi.mocked(webActionsApply).mockResolvedValue({ ...APPLIED, listProblem: "ob-bad.json: bad JSON" });
      await act(async () => headerButton(container).click());
      vi.mocked(readTaskIntegrations).mockResolvedValue(
        listing([record({ id: "ob-web", status: "ready" })]),
      );
      await press("today.sync.web.apply");
      const notListed = translate("ko", "today.sync.web.notListed", {
        reason: "ob-bad.json: bad JSON",
      });
      // The question does not list them either, so it says so.
      const question = document.querySelector('[role="dialog"]')!;
      expect(question.querySelector('[role="alert"]')?.textContent).toBe(notListed);
      await press(answer);
      expect(dialogRows()).toHaveLength(0);
      expect(taskIntegrationsDrain).toHaveBeenCalledTimes(answer === "dialog.cancel" ? 0 : 1);
      expect(results(container)).toContain(notListed);
      // "Refresh all" reads the whole list, so nothing is missing any more.
      await press("today.sync.refresh");
      expect(results(container)).not.toContain(notListed);
    },
  );

  it("does not ask when no applied change has a request", async () => {
    const waiting = record({ id: "ob-other", status: "ready" });
    const container = await renderSection([waiting], [webAction()]);
    vi.mocked(webActionsApply).mockResolvedValue({ ...APPLIED, outboxIds: [] });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.web.apply");
    expect(dialogRows()).toHaveLength(0);
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
  });

  it("sends nothing when the panel was closed before the question", async () => {
    const container = await renderSection([], [webAction()]);
    let answer: () => void = () => {};
    vi.mocked(webActionsApply).mockImplementationOnce(
      () => new Promise((resolve) => { answer = () => resolve(APPLIED); }),
    );
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.web.apply");
    await closePanel();
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ id: "ob-web", status: "ready" })]),
    );
    await act(async () => {
      answer();
    });
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    const reopened = await reopenPanel();
    expect(dialogRows()).toHaveLength(0);
    expect(results(reopened)[0]).toContain("Git Sync");
    expect(reopened.querySelectorAll(".today-sync-status-row")).toHaveLength(1);
  });

  it("renders rows with op and status badges once expanded", async () => {
    const container = await renderSection([
      record({ id: "ob-1", status: "synced", taskPath: "tasks/active/alpha.md" }),
      record({ id: "ob-2", status: "ready", op: "reopen", taskPath: "tasks/active/beta.md" }),
    ]);
    // Collapsed by default: header only, no rows.
    expect(headerButton(container).getAttribute("aria-expanded")).toBe("false");
    expect(container.querySelectorAll(".today-sync-status-row")).toHaveLength(0);
    await act(async () => {
      headerButton(container).click();
    });
    const rows = container.querySelectorAll(".today-sync-status-row");
    expect(rows).toHaveLength(2);
    expect(rows[0].textContent).toContain("alpha");
    expect(rows[0].textContent).toContain("동기화됨");
    // A request that nobody sends yet does not read as being sent (#782 D11).
    expect(rows[1].textContent).toContain("다시 열기");
    expect(rows[1].textContent).toContain("대기 중");
  });

  it("shows the guarded repair only for one blocked web upsert, then leaves provider work to Retry", async () => {
    const blocked = record({
      op: "upsert",
      status: "authBlocked",
      googleTaskId: "",
      googleTaskListId: "invalid-list",
      webActionId: "wa-1",
      taskListRefused: true,
      listRepaired: false,
    });
    const container = await renderSection([blocked]);
    await act(async () => {
      headerButton(container).click();
    });
    const repair = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.repairTaskList")),
    );
    expect(repair).toBeDefined();
    expect(container.textContent).toContain(translate("ko", "today.sync.repairTaskListHint"));
    vi.mocked(webActionRepairTaskListLinkage).mockResolvedValue({ changed: true });
    await act(async () => {
      repair!.click();
    });
    expect(webActionRepairTaskListLinkage).toHaveBeenCalledWith("/tmp/work", blocked, "list-default");
    expect(taskIntegrationsRetry).not.toHaveBeenCalled();
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    expect(container.textContent).toContain(translate("ko", "today.sync.repairTaskListSuccess"));

    const retry = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.retry")),
    );
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 0, failed: 0, blocked: 1 });
    await act(async () => {
      retry!.click();
    });
    expect(taskIntegrationsDrain).toHaveBeenCalledWith("/tmp/work", expect.any(String), "/opt/gws", [
      "ob-1",
    ]);
    expect(taskIntegrationsRetry).not.toHaveBeenCalled();
  });

  it("shows an insert that is being sent as being sent, not as one to create by hand", async () => {
    const sending = record({
      op: "upsert",
      status: "syncing",
      googleTaskId: "",
      lastError: "provider_outcome_unknown: create it there if it is missing",
    });
    const container = await renderSection([sending]);
    await act(async () => {
      headerButton(container).click();
    });
    const row = container.querySelector(".today-sync-status-row")!;
    expect(row.textContent).toContain(translate("ko", "today.sync.status.syncing"));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.status.verifyExternal"));
    expect(row.querySelector(".today-sync-status-hint")).toBeNull();
    expect(row.getAttribute("title")).toBeNull();
  });

  it("names the note and the answer when Google refuses a new item for good", async () => {
    const container = await renderSection([record({ status: "retryNeeded" })]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({
      drained: 0,
      failed: 1,
      blocked: 0,
      refused: [{ relPath: "tasks/active/alpha.md", reason: "Not Found" }],
    });
    await act(async () => {
      headerButton(container).click();
    });
    // The request is gone, so the list is empty after the reload.
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([]));
    const retry = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.retry")),
    )!;
    await act(async () => {
      retry.click();
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      translate("ko", "today.sync.refused", {
        note: "tasks/active/alpha.md",
        reason: "Not Found",
      }),
    );
  });

  it("retries a repaired auth-blocked row once, drains once, and reloads the one authoritative record", async () => {
    const repaired = record({
      id: "ob-repaired",
      op: "upsert",
      status: "authBlocked",
      googleTaskId: "",
      googleTaskListId: "list-default",
      webActionId: "wa-repaired",
      attempts: 0,
    });
    const container = await renderSection([repaired]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 1, failed: 0, blocked: 0 });
    await act(async () => {
      headerButton(container).click();
    });
    const retry = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.retry")),
    )!;
    const loadsBefore = vi.mocked(readTaskIntegrations).mock.calls.length;
    await act(async () => {
      retry.click();
    });
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    expect(taskIntegrationsDrain).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "/opt/gws",
      ["ob-repaired"],
    );
    expect(taskIntegrationsRetry).not.toHaveBeenCalled();
    expect(vi.mocked(readTaskIntegrations).mock.calls.length).toBe(loadsBefore + 1);
    expect(container.querySelectorAll(".today-sync-status-row")).toHaveLength(1);
    expect(container.textContent).toContain(translate("ko", "today.sync.retrySuccess"));
  });

  it("locks a retry against rapid double activation", async () => {
    const failing = record({ id: "ob-double", status: "authBlocked", attempts: 0 });
    const container = await renderSection([failing]);
    let finishDrain: ((value: DrainOutcome) => void) | undefined;
    vi.mocked(taskIntegrationsDrain).mockImplementation(
      () => new Promise((resolve) => { finishDrain = resolve; }),
    );
    await act(async () => {
      headerButton(container).click();
    });
    const retry = container.querySelector<HTMLButtonElement>(".today-sync-status-row .today-panel-link")!;
    await act(async () => {
      retry.click();
      retry.click();
      await Promise.resolve();
    });
    expect(retry.disabled).toBe(true);
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    await act(async () => {
      finishDrain?.({ drained: 1, failed: 0, blocked: 0 });
      await Promise.resolve();
    });
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    expect(retry.disabled).toBe(false);
  });

  it("shows the error of a refused retry and reloads the row", async () => {
    const failing = record({ id: "ob-error", status: "authBlocked", attempts: 0 });
    const container = await renderSection([failing]);
    vi.mocked(taskIntegrationsDrain).mockRejectedValue(new Error("workspace is read-only"));
    await act(async () => {
      headerButton(container).click();
    });
    const retry = container.querySelector<HTMLButtonElement>(".today-sync-status-row .today-panel-link")!;
    const loadsBefore = vi.mocked(readTaskIntegrations).mock.calls.length;
    await act(async () => {
      retry.click();
    });
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    expect(vi.mocked(readTaskIntegrations).mock.calls.length).toBe(loadsBefore + 1);
    expect(results(container)).toEqual([
      translate("ko", "today.sync.failed", { reason: "workspace is read-only" }),
    ]);
  });

  it("disables the guarded repair and Retry while the local repair is busy", async () => {
    const container = await renderSection([
      record({
        op: "upsert",
        status: "authBlocked",
        googleTaskId: "",
        googleTaskListId: null,
        webActionId: "wa-1",
        taskListRefused: true,
        listRepaired: false,
      }),
    ]);
    await act(async () => {
      headerButton(container).click();
    });
    let finish: ((value: { changed: boolean }) => void) | undefined;
    vi.mocked(webActionRepairTaskListLinkage).mockImplementation(
      () => new Promise((resolve) => { finish = resolve; }),
    );
    const repair = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.repairTaskList")),
    )!;
    const retry = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.retry")),
    )!;
    await act(async () => {
      repair.click();
      await Promise.resolve();
    });
    expect(repair.disabled).toBe(true);
    expect(retry.disabled).toBe(true);
    await act(async () => {
      finish?.({ changed: true });
      await Promise.resolve();
    });
    expect(repair.disabled).toBe(false);
  });

  it("hides repair for non-matching states and reports a typed repair failure without retrying", async () => {
    const notRepairable = record({
      op: "upsert",
      status: "authBlocked",
      googleTaskId: "provider-task",
      webActionId: "wa-1",
      taskListRefused: true,
      listRepaired: false,
    });
    const container = await renderSection([notRepairable]);
    await act(async () => {
      headerButton(container).click();
    });
    expect(container.textContent).not.toContain(translate("ko", "today.sync.repairTaskList"));

    const errorContainer = await renderSection([
      record({
        op: "upsert",
        status: "authBlocked",
        googleTaskId: "",
        googleTaskListId: null,
        webActionId: "wa-1",
        taskListRefused: true,
        listRepaired: false,
      }),
    ]);
    await act(async () => {
      headerButton(errorContainer).click();
    });
    const repair = Array.from(errorContainer.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.repairTaskList")),
    );
    vi.mocked(webActionRepairTaskListLinkage).mockRejectedValue({
      code: "web_action_repair_conflict",
      message: "changed",
    });
    await act(async () => {
      repair?.click();
    });
    expect(errorContainer.querySelector('[role="alert"]')?.textContent).toBe(
      translate("ko", "today.sync.repairTaskListError", {
        reason: "web_action_repair_conflict: changed",
      }),
    );
    expect(taskIntegrationsRetry).not.toHaveBeenCalled();
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
  });

  it.each([
    ["a refused list", true, true],
    ["another answer", undefined, false],
  ])("offers the repair to a web request that waits after %s", async (_name, refused, offered) => {
    const container = await renderSection([
      record({
        op: "upsert",
        status: "retryNeeded",
        googleTaskId: "",
        googleTaskListId: "gone-list",
        webActionId: "wa-1",
        // The words of the message decide nothing: Rust reads the answer.
        lastError: "Invalid task list ID",
        taskListRefused: refused,
        listRepaired: false,
      }),
    ]);
    await act(async () => headerButton(container).click());
    expect(container.textContent!.includes(translate("ko", "today.sync.repairTaskList"))).toBe(
      offered,
    );
  });

  it("lets a request of an older version be sent before it offers the repair", async () => {
    const container = await renderSection([
      record({
        op: "upsert",
        status: "retryNeeded",
        googleTaskId: "",
        googleTaskListId: "gone-list",
        webActionId: "wa-1",
        taskListRefused: true,
      }),
    ]);
    await act(async () => headerButton(container).click());
    expect(container.textContent).not.toContain(translate("ko", "today.sync.repairTaskList"));
    expect(container.textContent).toContain(translate("ko", "today.sync.retryTaskListHint"));
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 0, failed: 1, blocked: 0 });
    await press("today.sync.retry");
    expect(taskIntegrationsDrain).toHaveBeenCalledWith("/tmp/work", expect.any(String), "/opt/gws", [
      "ob-1",
    ]);
  });

  it("says to retry a request of an older version also without a default list", async () => {
    const older = record({
      op: "upsert",
      status: "retryNeeded",
      googleTaskId: "",
      webActionId: "wa-1",
      taskListRefused: true,
    });
    const container = await renderSection([older], [], false, 0, false, null);
    await act(async () => headerButton(container).click());
    expect(container.textContent).toContain(translate("ko", "today.sync.retryTaskListHint"));
    expect(container.textContent).not.toContain(translate("ko", "today.sync.repairTaskListHint"));
  });

  it.each([
    ["retryNeeded", false, "today.sync.sameTaskListHint"],
    ["authBlocked", false, "today.sync.sameTaskListHint"],
    ["retryNeeded", true, "today.sync.sameTaskListWorkspaceHint"],
  ] as const)(
    "names where to change the list when a %s request already has the default (workspace: %s)",
    async (status, taskListFromWorkspace, hint) => {
      const refused = record({
        op: "upsert",
        status,
        googleTaskId: "",
        googleTaskListId: "list-default",
        webActionId: "wa-1",
        taskListRefused: true,
      });
      const container = await renderSection([refused], [], false, 0, taskListFromWorkspace);
      await act(async () => headerButton(container).click());
      expect(container.textContent).not.toContain(translate("ko", "today.sync.repairTaskList"));
      expect(container.textContent).toContain(translate("ko", hint));
      // Without a new answer of Google another default does not offer the repair.
      const retryFirst = translate("ko", "today.sync.retryTaskListHint");
      expect(container.textContent).toContain(retryFirst);
      vi.mocked(readTaskIntegrations).mockResolvedValue(
        listing([{ ...refused, listRepaired: false }]),
      );
      await press("today.sync.refresh");
      expect(container.textContent).toContain(translate("ko", hint));
      expect(container.textContent).not.toContain(retryFirst);
    },
  );

  it.each([
    ["a repaired request", { googleTaskListId: "list-b", listRepaired: true }],
    ["a sign-in failure", { signInRequired: true, lastError: "401", taskListRefused: undefined }],
  ])("offers no repair for %s", async (_name, fields) => {
    const container = await renderSection([
      record({
        op: "upsert",
        status: "authBlocked",
        googleTaskId: "",
        webActionId: "wa-1",
        taskListRefused: true,
        listRepaired: false,
        ...fields,
      }),
    ]);
    await act(async () => headerButton(container).click());
    expect(container.textContent).not.toContain(translate("ko", "today.sync.repairTaskList"));
    expect(container.textContent).not.toContain(translate("ko", "today.sync.sameTaskListHint"));
  });

  it("offers no second repair once the request has the default list", async () => {
    const refused = record({
      op: "upsert",
      status: "retryNeeded",
      googleTaskId: "",
      googleTaskListId: "gone-list",
      webActionId: "wa-1",
      taskListRefused: true,
      listRepaired: false,
    });
    const container = await renderSection([refused]);
    await act(async () => headerButton(container).click());
    vi.mocked(webActionRepairTaskListLinkage).mockResolvedValue({ changed: true });
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([{ ...refused, googleTaskListId: "list-default", listRepaired: true }]),
    );
    const repair = Array.from(container.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.includes(translate("ko", "today.sync.repairTaskList")),
    );
    await act(async () => repair!.click());
    expect(container.textContent).toContain(translate("ko", "today.sync.repairTaskListSuccess"));
    expect(container.textContent).not.toContain(translate("ko", "today.sync.repairTaskList"));
  });

  it("shows a problem count badge on the collapsed header", async () => {
    const container = await renderSection([
      record({ id: "ob-1", status: "synced" }),
      record({ id: "ob-2", status: "retryNeeded", lastError: "network down" }),
      record({ id: "ob-3", status: "authBlocked" }),
    ]);
    const badge = container.querySelector(".today-sync-status-count");
    expect(badge?.textContent).toContain("2");
  });

  it("retry sends its own row and no other, then reloads", async () => {
    const failing = record({ id: "ob-9", status: "retryNeeded", attempts: 3 });
    const other = record({ id: "ob-10", status: "retryNeeded" });
    const container = await renderSection([failing, other]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 1, failed: 0, blocked: 0 });
    await act(async () => {
      headerButton(container).click();
    });
    const retry = container.querySelector<HTMLButtonElement>(
      ".today-sync-status-row .today-panel-link",
    )!;
    expect(retry.textContent).toContain("다시 시도");
    const loadsBefore = vi.mocked(readTaskIntegrations).mock.calls.length;
    await act(async () => {
      retry.click();
    });
    // The configured gws binary reaches the drain; PATH lookup is a fallback.
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    expect(taskIntegrationsDrain).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "/opt/gws",
      ["ob-9"],
    );
    expect(vi.mocked(readTaskIntegrations).mock.calls.length).toBe(loadsBefore + 1);
  });

  it("shows the re-auth guidance for authBlocked rows", async () => {
    const container = await renderSection([
      record({ id: "ob-1", status: "authBlocked", lastError: "insufficient authentication scopes" }),
    ]);
    await act(async () => {
      headerButton(container).click();
    });
    expect(container.querySelector(".today-sync-status-hint")?.textContent).toContain("gws CLI");
    expect(container.querySelector(".today-sync-status-row")?.getAttribute("title")).toBe(
      "insufficient authentication scopes",
    );
  });

  it("shows a held request that needs no sign-in as failed, with its error", async () => {
    const container = await renderSection([
      record({
        id: "ob-1",
        status: "authBlocked",
        signInRequired: false,
        lastError: "error[api]: Missing task ID",
      }),
    ]);
    await act(async () => {
      headerButton(container).click();
    });
    const row = container.querySelector(".today-sync-status-row")!;
    expect(row.querySelector(".today-sync-badge.warn")?.textContent).toBe(
      translate("ko", "today.sync.status.requestFailed"),
    );
    expect(row.querySelector(".today-sync-status-hint")?.textContent).toBe(
      translate("ko", "today.sync.requestFailedHint"),
    );
    expect(row.getAttribute("title")).toBe("error[api]: Missing task ID");
  });

  it("does not ask for an ID when the unknown result is not an insert", async () => {
    const container = await renderSection([
      record({
        id: "ob-1",
        op: "complete",
        status: "authBlocked",
        googleTaskId: "",
        lastError: "provider_outcome_unknown: gws gave no answer",
      }),
    ]);
    await act(async () => {
      headerButton(container).click();
    });
    const row = container.querySelector(".today-sync-status-row")!;
    expect(row.textContent).toContain(translate("ko", "today.sync.verifyExternalHint"));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.unconfirmedInsertHint", { line: "googleTaskInsert: ob-1", field: "googleTaskId" }));
  });

  it("offers neither retry nor repair while Google may already have the item", async () => {
    const container = await renderSection([
      record({
        id: "ob-1",
        op: "upsert",
        status: "authBlocked",
        googleTaskId: "",
        googleTaskListId: null,
        webActionId: "wa-1",
        recordRevision: "rev-1",
        signInRequired: false,
        lastError: "provider_outcome_unknown: gws gave no answer",
      }),
    ]);
    await act(async () => {
      headerButton(container).click();
    });
    const row = container.querySelector(".today-sync-status-row")!;
    expect(row.querySelector("button")).toBeNull();
    expect(row.textContent).toContain(translate("ko", "today.sync.unconfirmedInsertHint", { line: "googleTaskInsert: ob-1", field: "googleTaskId" }));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.authHint"));
  });

  it("refresh-all lists what waits and sends exactly that after the answer", async () => {
    const UNSAVED = "provider_succeeded_local_commit_failed: the note changed";
    const waiting = [
      record({ id: "ob-done", status: "synced", taskPath: "tasks/active/done.md" }),
      record({ id: "ob-ready", status: "ready", taskPath: "tasks/active/ready.md" }),
      record({ id: "ob-failed", status: "retryNeeded", taskPath: "tasks/active/failed.md" }),
      record({ id: "ob-held", op: "upsert", status: "authBlocked", googleTaskId: "", lastError: UNKNOWN }),
      record({
        id: "ob-unsaved",
        op: "upsert",
        status: "retryNeeded",
        googleTaskId: "",
        lastError: UNSAVED,
      }),
      record({ id: "ob-verify", status: "authBlocked", googleTaskId: "", lastError: UNKNOWN }),
      record({ id: "ob-sending", status: "syncing" }),
      record({ id: "ob-web", status: "prepared", webActionId: "wa-1" }),
    ];
    const container = await renderSection(waiting);
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({
      drained: 2,
      failed: 0,
      blocked: 2,
      unfinished: [
        unfinished({ id: "ob-held", state: "held", reason: UNKNOWN }),
        unfinished({ id: "ob-unsaved", state: "held", reason: UNSAVED }),
      ],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    const effect = (key: string) =>
      translate("ko", `today.sync.refreshEffect.${key}` as Parameters<typeof translate>[1]);
    const rows = dialogRows();
    expect(rows).toHaveLength(7);
    ["send", "send", "held", "held", "verify", "check", "apply"].forEach((key, index) =>
      expect(rows[index]).toContain(effect(key)),
    );
    expect(rows[0]).toContain("tasks/active/ready.md");

    // A request that arrives while the question is open is not sent.
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([
      ...waiting,
      record({ id: "ob-late", status: "ready" }),
    ]));
    await press("today.sync.refreshConfirm");
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    expect(taskIntegrationsDrain).toHaveBeenCalledWith("/tmp/work", expect.any(String), "/opt/gws", [
      "ob-ready",
      "ob-failed",
      "ob-held",
      "ob-unsaved",
    ]);
    expect(taskIntegrationsRetry).not.toHaveBeenCalled();
    expect(dialogRows()).toEqual([]);
    expect(results(container)).toEqual([
      translate("ko", "today.sync.notSent", { note: "tasks/active/alpha.md", reason: UNKNOWN }),
      translate("ko", "today.sync.notSent", { note: "tasks/active/alpha.md", reason: UNSAVED }),
    ]);
  });

  it("cancelling refresh-all sends and changes nothing", async () => {
    const container = await renderSection([record({ status: "retryNeeded" })]);
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    expect(dialogRows()).toHaveLength(1);
    await press("dialog.cancel");
    expect(dialogRows()).toEqual([]);
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    expect(taskIntegrationsRetry).not.toHaveBeenCalled();
    expect(webActionsApply).not.toHaveBeenCalled();
  });

  it("refresh-all asks nothing when nothing waits, and says so", async () => {
    const container = await renderSection([record({ status: "synced" })]);
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    expect(dialogRows()).toEqual([]);
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    expect(results(container)).toEqual([translate("ko", "today.sync.refreshNothing")]);
  });

  it("refresh-all asks and sends nothing when the list cannot be read", async () => {
    const container = await renderSection([record({ status: "retryNeeded" })]);
    await act(async () => {
      headerButton(container).click();
    });
    vi.mocked(readTaskIntegrations).mockRejectedValueOnce("Cannot read the outbox.");
    await press("today.sync.refresh");
    expect(dialogRows()).toEqual([]);
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    expect(results(container)).toEqual([
      translate("ko", "today.sync.listUnreadable", { reason: "Cannot read the outbox." }),
    ]);
  });

  it("shows why refresh-all sent nothing when gws is missing", async () => {
    const container = await renderSection([record({ status: "retryNeeded" })]);
    vi.mocked(taskIntegrationsDrain).mockRejectedValue("cli_missing: gws CLI not found.");
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.failed", { reason: "cli_missing: gws CLI not found." }),
    ]);
  });

  it("shows the reason of a failed send and the sign-in notice, until the next run", async () => {
    const container = await renderSection([
      record({ status: "retryNeeded", lastError: "error[api]: Backend Error" }),
    ]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 1,
      blocked: 0,
      unfinished: [unfinished({ reason: "error[api]: Backend Error" })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.notSent", {
        note: "tasks/active/alpha.md",
        reason: "error[api]: Backend Error",
      }),
    ]);

    // Google refused the sign-in, and the record could not be read again.
    vi.mocked(readTaskIntegrations).mockRejectedValue(new Error("unreadable"));
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      signInRequired: true,
      unfinished: [unfinished({ reason: "error[auth]: 401", signInRequired: true })],
    });
    await press("today.sync.retry");
    expect(results(container)).toContain(translate("ko", "today.sync.authHint"));
    expect(results(container)).not.toContain(translate("ko", "today.sync.retrySuccess"));

    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({ drained: 1, failed: 0, blocked: 0 });
    await press("today.sync.retry");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.listUnreadable", { reason: "unreadable" }),
      translate("ko", "today.sync.retrySuccess"),
    ]);
  });

  it("shows the reason of a held and of a failed request when the list cannot be read", async () => {
    const container = await renderSection([
      record({ id: "held", status: "authBlocked", taskPath: "tasks/active/held.md" }),
      record({ id: "failed", status: "retryNeeded", taskPath: "tasks/active/failed.md" }),
    ]);
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    vi.mocked(readTaskIntegrations).mockRejectedValue(new Error("unreadable"));
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 1,
      blocked: 1,
      unfinished: [
        unfinished({
          id: "held",
          relPath: "tasks/active/held.md",
          state: "held",
          reason: "insert_waits: check the note.",
        }),
        unfinished({ id: "failed", relPath: "tasks/active/failed.md", reason: "Backend Error" }),
      ],
    });
    await press("today.sync.refreshConfirm");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.listUnreadable", { reason: "unreadable" }),
      translate("ko", "today.sync.notSent", {
        note: "tasks/active/held.md",
        reason: "insert_waits: check the note.",
      }),
      translate("ko", "today.sync.notSent", {
        note: "tasks/active/failed.md",
        reason: "Backend Error",
      }),
    ]);
  });

  it("says that a request did not finish when its reason cannot be read", async () => {
    const container = await renderSection([
      record({ status: "retryNeeded", lastError: "error of an earlier run" }),
    ]);
    vi.mocked(readTaskIntegrations).mockRejectedValue(new Error("unreadable"));
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({
      drained: 0,
      failed: 1,
      blocked: 0,
      unfinished: [unfinished({})],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.listUnreadable", { reason: "unreadable" }),
      translate("ko", "today.sync.unfinished", { count: 1 }),
    ]);
  });

  it("tells a failed apply from a failed send after it", async () => {
    const container = await renderSection([], [webAction()]);
    vi.mocked(webActionsApply).mockRejectedValueOnce(new Error("lock busy"));
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.web.apply");
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    expect(results(container)).toEqual([
      translate("ko", "today.sync.applyFailed", { reason: "lock busy" }),
    ]);

    vi.mocked(webActionsApply).mockResolvedValueOnce({
      applied: 1,
      skipped: 0,
      stale: 0,
      invalid: 0,
      items: [],
      outboxIds: ["ob-web"],
    });
    vi.mocked(taskIntegrationsDrain).mockRejectedValue("cli_missing: gws CLI not found.");
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ id: "ob-web", status: "ready" })]),
    );
    await press("today.sync.web.apply");
    await press("today.sync.refreshConfirm");
    const shown = results(container);
    expect(shown).toHaveLength(2);
    expect(shown[0]).toContain("Git Sync");
    expect(shown[1]).toBe(
      translate("ko", "today.sync.failed", { reason: "cli_missing: gws CLI not found." }),
    );
  });

  it("does not show a request held by the last run as a sign-in problem", async () => {
    const container = await renderSection([
      record({ id: "held", status: "authBlocked", signInRequired: true, lastError: "401" }),
      record({ id: "other", status: "authBlocked", signInRequired: true, lastError: "401" }),
    ]);
    await act(async () => {
      headerButton(container).click();
    });
    const reason = "Receipt wa-1: unfinished intent. Review the pending web action.";
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      unfinished: [unfinished({ id: "held", state: "held", reason })],
    });
    await press("today.sync.retry");
    const [held, other] = container.querySelectorAll(".today-sync-status-row");
    expect(held.textContent).toContain(translate("ko", "today.sync.status.notSent"));
    expect(held.querySelector(".today-sync-status-hint")).toBeNull();
    expect(held.getAttribute("title")).toBe(reason);
    expect(other.textContent).toContain(translate("ko", "today.sync.authHint"));

    // The hold was of that run only: the next one shows the saved error again.
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      signInRequired: true,
      unfinished: [unfinished({ id: "held", reason: "401", signInRequired: true })],
    });
    await press("today.sync.retry");
    expect(container.querySelector(".today-sync-status-row")!.textContent).toContain(
      translate("ko", "today.sync.authHint"),
    );
  });

  it("says that the requests could not be read", async () => {
    const container = await renderSection([]);
    expect(container.querySelector(".today-sync-status")).toBeNull();
    vi.mocked(readTaskIntegrations).mockRejectedValue("Cannot read the outbox.");
    await renderWorkspace(roots[0], "/tmp/other");
    expect(headerButton(container).textContent).toContain(
      translate("ko", "today.sync.unreadable"),
    );
    await act(async () => {
      headerButton(container).click();
    });
    expect(results(container)).toEqual([
      translate("ko", "today.sync.listUnreadable", { reason: "Cannot read the outbox." }),
    ]);

    // A read that works takes the line away.
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([]));
    await press("today.sync.refresh");
    expect(results(container)).toEqual([translate("ko", "today.sync.refreshNothing")]);
  });

  it("names each outbox file that cannot be read, also when nothing else is shown", async () => {
    const container = await renderSection([]);
    const files = [
      { file: "/tmp/other/.maru/today/outbox/ob-1.json", reason: "expected value" },
      { file: "/tmp/other/.maru/today/outbox/ob-2.json", reason: "Permission denied" },
    ];
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([], files));
    await renderWorkspace(roots[0], "/tmp/other");
    expect(headerButton(container).textContent).toContain(
      translate("ko", "today.sync.unreadable"),
    );
    await act(async () => {
      headerButton(container).click();
    });
    const lines = files.map((entry) => translate("ko", "today.sync.fileUnreadable", entry));
    expect(results(container)).toEqual(lines);

    // The other requests stay in the list, and only they can be sent.
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ status: "ready" })], files),
    );
    await press("today.sync.refresh");
    expect(dialogRows()).toHaveLength(1);
    await press("dialog.cancel");
    expect(container.querySelectorAll(".today-sync-status-row")).toHaveLength(1);
    expect(results(container)).toEqual(lines);

    // The lines go once the files are repaired or removed.
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([]));
    await press("today.sync.refresh");
    expect(results(container)).toEqual([translate("ko", "today.sync.refreshNothing")]);
  });

  it("keeps the last result while refresh-all asks, and when it is cancelled", async () => {
    const container = await renderSection([record({ status: "retryNeeded", lastError: "busy" })]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 1,
      blocked: 0,
      unfinished: [unfinished({ reason: "busy" })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    const shown = results(container);
    expect(shown).toHaveLength(1);
    await press("today.sync.refresh");
    expect(results(container)).toEqual(shown);
    await press("dialog.cancel");
    expect(results(container)).toEqual(shown);

    // Also when there is no question, because the list cannot be read.
    vi.mocked(readTaskIntegrations).mockRejectedValueOnce("Cannot read the outbox.");
    await press("today.sync.refresh");
    expect(dialogRows()).toEqual([]);
    expect(results(container)).toEqual([
      translate("ko", "today.sync.listUnreadable", { reason: "Cannot read the outbox." }),
      ...shown,
    ]);
  });

  it("refresh-all sends an interrupted request of a note and says it can be removed", async () => {
    const container = await renderSection([record({ id: "ob-saved", status: "prepared" })]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 1, failed: 0, blocked: 0 });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    expect(dialogRows()[0]).toContain(translate("ko", "today.sync.refreshEffect.saved"));
    await press("today.sync.refreshConfirm");
    expect(vi.mocked(taskIntegrationsDrain).mock.calls[0][3]).toEqual(["ob-saved"]);
  });

  it("says that the top priorities from the web were not applied", async () => {
    const container = await renderSection([], [], true);
    vi.mocked(webActionsApply).mockResolvedValue({
      applied: 0,
      skipped: 0,
      stale: 0,
      invalid: 0,
      items: [],
      outboxIds: [],
    });
    await act(async () => {
      headerButton(container).click();
    });
    vi.mocked(webActionsImportTop).mockRejectedValueOnce("lock busy");
    await press("today.sync.web.apply");
    const line = translate("ko", "today.sync.web.topFailed", { reason: "lock busy" });
    expect(results(container)).toContain(line);

    await press("today.sync.web.apply");
    expect(results(container)).not.toContain(line);
  });

  it("never shows a result or a question of another workspace", async () => {
    const failing = record({ status: "retryNeeded" });
    const container = await renderSection([failing]);
    const root = roots[0];
    let reject: ((reason: unknown) => void) | undefined;
    vi.mocked(taskIntegrationsDrain).mockImplementationOnce(
      () => new Promise((_, fail) => { reject = fail; }),
    );
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    await renderWorkspace(root, "/tmp/other");
    await act(async () => {
      reject?.(new Error("late answer"));
    });
    await act(async () => {
      headerButton(container).click();
    });
    expect(results(container)).toEqual([]);

    // The other workspace is not held up by the first one, and its open
    // question goes away with it.
    await press("today.sync.refresh");
    expect(dialogRows()).toHaveLength(1);
    await renderWorkspace(root, "/tmp/work");
    expect(dialogRows()).toEqual([]);
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);

    // The late answer is where its run was started.
    await act(async () => {
      headerButton(container).click();
    });
    expect(results(container)).toEqual([
      translate("ko", "today.sync.failed", { reason: "late answer" }),
    ]);
  });

  it.each([
    "run finished",
    "run stopped by an error",
    "panel closed and opened after the answer",
    "panel closed and opened before the answer",
  ])("shows each request of the last run from its answer: %s", async (variant) => {
    const stopped = variant === "run stopped by an error";
    const notes = ["ready", "blocked", "late"].map((name) => `tasks/active/${name}.md`);
    let container = await renderSection([
      record({ id: "ob-ready", status: "ready", taskPath: notes[0] }),
      record({
        id: "ob-blocked",
        status: "authBlocked",
        taskPath: notes[1],
        signInRequired: true,
        lastError: "401 of an earlier run",
      }),
      record({ id: "ob-late", status: "retryNeeded", taskPath: notes[2], lastError: "old" }),
    ]);
    let answer: (outcome: DrainOutcome) => void = () => {};
    vi.mocked(taskIntegrationsDrain).mockImplementationOnce(
      () => new Promise((resolve) => { answer = resolve; }),
    );
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    const before = variant.endsWith("before the answer");
    if (before) {
      await closePanel();
      container = await reopenPanel();
      // The run still goes on, so nothing can start another one.
      const controls = container.querySelectorAll<HTMLButtonElement>(
        ".today-sync-status-body button",
      );
      expect(controls.length).toBeGreaterThan(1);
      controls.forEach((button) => expect(button.disabled).toBe(true));
    }
    const reasons = ["The note asks for something else.", "Receipt wa-1 is unfinished.", "Not reached."];
    await act(async () => {
      answer({
        drained: 0,
        failed: 0,
        blocked: 2,
        error: stopped ? "The disk is full." : undefined,
        unfinished: ["ob-ready", "ob-blocked", "ob-late"].map((id, index) => ({
          id,
          relPath: notes[index],
          state: index < 2 ? "held" : "notSent",
          reason: reasons[index],
          signInRequired: false,
        })),
      });
    });
    if (variant.endsWith("after the answer")) {
      await closePanel();
      container = await reopenPanel();
    }
    const rows = [...container.querySelectorAll(".today-sync-status-row")];
    expect(rows.map((row) => row.querySelector(".today-sync-badge")?.textContent)).toEqual(
      Array(3).fill(translate("ko", "today.sync.status.notSent")),
    );
    expect(rows.map((row) => row.getAttribute("title"))).toEqual(reasons);
    rows.forEach((row) => expect(row.querySelector("button")?.disabled).toBe(false));
    expect(container.querySelector(".today-spin")).toBeNull();
    expect(container.textContent).not.toContain(translate("ko", "today.sync.authHint"));
    expect(headerButton(container).textContent).toContain(
      translate("ko", "today.sync.problemCount", { count: 3 }),
    );
    expect(results(container)).toEqual([
      ...(stopped ? [translate("ko", "today.sync.failed", { reason: "The disk is full." })] : []),
      ...reasons.map((reason, index) =>
        translate("ko", "today.sync.notSent", { note: notes[index], reason }),
      ),
    ]);
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
  });

  it("names the request that stopped the run once, with its note", async () => {
    const container = await renderSection([record({ status: "ready" })]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 1,
      blocked: 0,
      error: "The disk is full.",
      unfinished: [unfinished({ reason: "The disk is full." })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.notSent", {
        note: "tasks/active/alpha.md",
        reason: "The disk is full.",
      }),
    ]);
  });

  it("says once that gws is missing, and names it on each row it stopped", async () => {
    const container = await renderSection([
      record({ id: "ob-a", status: "ready" }),
      record({ id: "ob-b", status: "retryNeeded", lastError: "503" }),
    ]);
    const missing = "cli_missing: gws was not found. Set its path in Settings.";
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 0,
      error: missing,
      unfinished: ["ob-a", "ob-b"].map((id) =>
        unfinished({ id, state: "notSent", reason: missing }),
      ),
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    expect(results(container)).toEqual([translate("ko", "today.sync.failed", { reason: missing })]);
    const rows = [...container.querySelectorAll(".today-sync-status-row")];
    expect(rows.map((row) => row.getAttribute("title"))).toEqual([missing, missing]);
  });

  it("says once each cause that a joined error and the rows it stopped share", async () => {
    const container = await renderSection([
      record({ id: "ob-a", status: "ready" }),
      record({ id: "ob-b", status: "ready" }),
    ]);
    const missing = "cli_missing: gws was not found. Set its path in Settings.";
    const unchecked = "Cannot use the send lock. Open Today again.";
    const run = (reasons: string[]) => ({
      drained: 0,
      failed: 0,
      blocked: 0,
      error: `${missing}\n${unchecked}`,
      unfinished: reasons.map((reason, index) =>
        unfinished({ id: index ? "ob-b" : "ob-a", state: "notSent", reason }),
      ),
    });
    await act(async () => {
      headerButton(container).click();
    });
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce(run([missing, unchecked]));
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.failed", { reason: `${missing}\n${unchecked}` }),
    ]);

    // A row that says more about one cause leaves only the other to the run.
    const stopped = `The run stopped: ${missing}`;
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce(run([stopped, unchecked]));
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    const lines = results(container);
    expect(lines).toHaveLength(2);
    expect(lines[0]).toBe(translate("ko", "today.sync.failed", { reason: unchecked }));
    expect(lines[1]).toContain(stopped);
  });

  it("shows why an interrupted request could not be checked, without a run", async () => {
    const unchecked = "Cannot use the send lock. Open Today again.";
    const container = await renderSection([]);
    const list = { ...listing([record({ status: "syncing" })]), unchecked };
    vi.mocked(readTaskIntegrations).mockResolvedValue(list);
    await renderWorkspace(roots[0], "/tmp/other");
    expect(headerButton(container).textContent).toContain(
      translate("ko", "today.sync.notChecked"),
    );
    await act(async () => {
      headerButton(container).click();
    });
    expect(results(container)).toEqual([
      translate("ko", "today.sync.unchecked", { reason: unchecked }),
    ]);

    // A run that says the same is not repeated.
    vi.mocked(readTaskIntegrations).mockResolvedValue({
      ...list,
      records: [...list.records, record({ id: "ob-b", status: "ready" })],
    });
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 0,
      error: unchecked,
    });
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    expect(results(container)).toEqual([
      translate("ko", "today.sync.failed", { reason: unchecked }),
    ]);

    // Once the lock works, a new reading takes the line away.
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([record({ status: "syncing" })]));
    await press("today.sync.refresh");
    expect(results(container)).not.toContain(
      translate("ko", "today.sync.unchecked", { reason: unchecked }),
    );
    expect(headerButton(container).textContent).not.toContain(
      translate("ko", "today.sync.notChecked"),
    );
  });

  it("names a lock problem once and keeps the next step of each request", async () => {
    const lockProblem = "Cannot use the send lock /locks/a.lock: denied. Check the file";
    const unchecked = `An interrupted request was left as it is. ${lockProblem}, then open Today again`;
    const rows = [record({ status: "syncing" }), record({ id: "ob-b", status: "ready" })];
    const container = await renderSection(rows);
    await act(async () => {
      headerButton(container).click();
    });
    const next = "Then choose Refresh all in Today";
    const run = {
      drained: 0,
      failed: 0,
      blocked: 1,
      lockProblem,
      unfinished: [
        unfinished({
          id: "ob-b",
          state: "held",
          reason: `Nothing was sent. ${lockProblem}. ${next}`,
        }),
      ],
    };
    // Once with the cause in the error of the run, once with it in the list alone.
    for (const error of [unchecked, undefined]) {
      vi.mocked(readTaskIntegrations).mockResolvedValue({
        ...listing(rows),
        unchecked,
      });
      vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({ ...run, error });
      await press("today.sync.refresh");
      await press("today.sync.refreshConfirm");
      const lines = results(container);
      expect(lines.filter((line) => line?.includes(lockProblem))).toHaveLength(1);
      expect(lines.filter((line) => line?.includes(`Nothing was sent. ${next}`))).toHaveLength(1);
    }

    // Without an interrupted request the first held one names the cause.
    const ready = [rows[1], record({ id: "ob-c", status: "ready" })];
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing(ready));
    const later = `${next}, or leave this request to a later sync`;
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      ...run,
      unfinished: [
        ...run.unfinished,
        unfinished({
          id: "ob-c",
          state: "held",
          reason: `Nothing was sent. ${lockProblem}. ${later}`,
        }),
      ],
    });
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    const lines = results(container);
    expect(lines).toHaveLength(2);
    expect(lines[0]).toContain(`${lockProblem}. ${next}`);
    expect(lines[1]).toContain(`Nothing was sent. ${later}`);

    // The lock works again: the list says nothing of it, and the run is still shown.
    const error = unchecked;
    vi.mocked(readTaskIntegrations).mockResolvedValue({ ...listing([rows[0], ...ready]), unchecked });
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      ...run,
      error,
      unfinished: [
        ...run.unfinished,
        unfinished({ id: "ob-c", state: "held", reason: `Nothing was sent. ${lockProblem}. ${later}` }),
      ],
    });
    await press("today.sync.refresh");
    await press("today.sync.refreshConfirm");
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing(ready));
    await closePanel();
    const shown = results(await reopenPanel());
    expect(shown.filter((line) => line?.includes(lockProblem))).toHaveLength(1);
  });

  it("shows the requests of a rejected run as not sent and not with their older error", async () => {
    const container = await renderSection([
      record({ id: "ob-1", status: "authBlocked", signInRequired: true, lastError: "401" }),
      record({ id: "ob-2", status: "authBlocked", signInRequired: true, lastError: "401" }),
    ]);
    vi.mocked(taskIntegrationsDrain).mockRejectedValueOnce("workspace is read-only");
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    const [sent, other] = container.querySelectorAll(".today-sync-status-row");
    expect(sent.textContent).toContain(translate("ko", "today.sync.status.notSent"));
    expect(sent.textContent).not.toContain(translate("ko", "today.sync.authHint"));
    expect(sent.getAttribute("title")).toBe("workspace is read-only");
    expect(other.textContent).toContain(translate("ko", "today.sync.authHint"));
    expect(results(container)).toEqual([
      translate("ko", "today.sync.failed", { reason: "workspace is read-only" }),
    ]);
  });

  it("does not call a request unsent that another sync finished before a rejected run", async () => {
    const container = await renderSection([record({ status: "retryNeeded", lastError: "503" })]);
    vi.mocked(taskIntegrationsDrain).mockRejectedValueOnce("workspace is read-only");
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([record({ status: "synced" })]));
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    const row = container.querySelector(".today-sync-status-row");
    expect(row?.textContent).toContain(translate("ko", "today.sync.status.synced"));
    expect(row?.textContent).not.toContain(translate("ko", "today.sync.status.notSent"));
  });

  it("says an error of the run once when a request names it", async () => {
    const container = await renderSection([record({ status: "retryNeeded", lastError: "503" })]);
    const error = "The disk is full.";
    const reason = `The run stopped before it sent anything: ${error} Settle that.`;
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 0,
      error,
      unfinished: [unfinished({ state: "notSent", reason })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    const shown = results(container);
    expect(shown.filter((line) => line?.includes(error))).toHaveLength(1);
    expect(shown[0]).toContain(reason);
  });

  /** Retry one row and return it as the run left it. */
  async function rowAfterRun(
    before: Partial<OutboxRecord>,
    entry: Partial<UnfinishedRequest>,
    after: (at: string) => Partial<OutboxRecord> = () => ({}),
  ) {
    const container = await renderSection([record(before)]);
    vi.mocked(taskIntegrationsDrain).mockImplementationOnce(async (_work, at) => {
      vi.mocked(readTaskIntegrations).mockResolvedValue(listing([
        record({ ...before, updatedAt: at, ...after(at) }),
      ]));
      return { drained: 0, failed: 0, blocked: 0, unfinished: [unfinished(entry)] };
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    return container.querySelector(".today-sync-status-row")!;
  }

  it("shows the entry of a request that the same run recovered", async () => {
    const reason = "The run stopped before it sent anything: disk full. Settle that.";
    const row = await rowAfterRun(
      { status: "retryNeeded", lastError: "503" },
      { state: "notSent", reason },
      () => ({ status: "ready" }),
    );
    expect(row.getAttribute("title")).toBe(reason);
    expect(row.textContent).toContain(translate("ko", "today.sync.status.notSent"));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.status.syncing"));
  });

  it("takes the state from the entry and not from an older unknown result", async () => {
    const reason = "cli_missing: gws was not found. Set its path in Settings.";
    const row = await rowAfterRun(
      { op: "complete", status: "authBlocked", googleTaskId: "g-1", lastError: UNKNOWN },
      { state: "notSent", reason },
    );
    expect(row.getAttribute("title")).toBe(reason);
    expect(row.textContent).toContain(translate("ko", "today.sync.status.notSent"));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.status.verifyExternal"));
    expect(row.querySelector("button")!.textContent).toBe(translate("ko", "today.sync.retry"));
  });

  it("offers no control for an insert whose result became unknown in this run", async () => {
    const row = await rowAfterRun(
      {
        op: "upsert",
        status: "authBlocked",
        googleTaskId: "",
        googleTaskListId: null,
        webActionId: "wa-1",
        recordRevision: "rev-1",
        taskListRefused: true,
        listRepaired: false,
      },
      { state: "failed", reason: UNKNOWN },
    );
    expect(row.querySelector("button")).toBeNull();
    expect(row.textContent).toContain(translate("ko", "today.sync.status.verifyExternal"));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.repairTaskListHint"));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.requestFailedHint"));
  });

  it("offers no control for an insert with a stored unknown result, whatever the entry says", async () => {
    const container = await renderSection([
      record({ id: "ob-1", status: "retryNeeded", lastError: "503" }),
      record({ id: "ob-2", op: "upsert", status: "authBlocked", googleTaskId: "", lastError: UNKNOWN }),
    ]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 1,
      blocked: 0,
      unfinished: [unfinished({ id: "ob-2", state: "failed", reason: "The note cannot be read." })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    const row = container.querySelectorAll(".today-sync-status-row")[1];
    expect(row.querySelector("button")).toBeNull();
    expect(row.textContent).toContain(translate("ko", "today.sync.status.requestFailed"));
    expect(row.textContent).toContain(
      translate("ko", "today.sync.unconfirmedInsertHint", {
        line: "googleTaskInsert: ob-2",
        field: "googleTaskId",
      }),
    );
    expect(row.textContent).not.toContain(translate("ko", "today.sync.requestFailedHint"));
  });

  it("shows a request from its record again after a later sync changed it", async () => {
    let container = await renderSection([record({ status: "retryNeeded" })]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      unfinished: [unfinished({ state: "held", reason: "The note is open elsewhere." })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    expect(results(container)).toHaveLength(1);

    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([
      record({ status: "retryNeeded", lastError: "Backend Error", updatedAt: "2099-01-01T00:00:00Z" }),
    ]));
    await closePanel();
    container = await reopenPanel();
    const row = container.querySelector(".today-sync-status-row")!;
    expect(row.getAttribute("title")).toBe("Backend Error");
    expect(row.textContent).toContain(translate("ko", "today.sync.status.retryNeeded"));
    expect(results(container)).toEqual([]);
  });

  it("keeps the reason of a run while another process sends the request", async () => {
    let container = await renderSection([record({ status: "retryNeeded" })]);
    const reason = "The note is open elsewhere.";
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      unfinished: [unfinished({ state: "held", reason })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");

    const readAgain = async (status: OutboxRecord["status"]) => {
      vi.mocked(readTaskIntegrations).mockResolvedValue(
        listing([record({ status, updatedAt: "2099-01-01T00:00:00Z" })]),
      );
      await closePanel();
      container = await reopenPanel();
      return container.querySelector(".today-sync-status-row")!;
    };
    const row = await readAgain("syncing");
    expect(row.textContent).toContain(translate("ko", "today.sync.status.syncing"));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.status.notSent"));
    expect(row.querySelector("button")).toBeNull();
    expect(results(container)).toHaveLength(1);
    expect(results(container)[0]).toContain(reason);

    await readAgain("ready");
    expect(results(container)).toEqual([]);
    // Another send of the same request does not bring the old reason back.
    await readAgain("syncing");
    expect(results(container)).toEqual([]);
  });

  it.each([
    ["the first send was on the screen", true],
    ["no send was on the screen", false],
  ])("drops the reason when the request is sent once more and %s", async (_, seen) => {
    let container = await renderSection([record({ status: "retryNeeded" })]);
    const reason = "The note is open elsewhere.";
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      unfinished: [unfinished({ state: "held", reason })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    const sending = async (hour: number, attempts: number) => {
      const updatedAt = `2099-01-01T0${hour}:00:00Z`;
      vi.mocked(readTaskIntegrations).mockResolvedValue(
        listing([record({ status: "syncing", attempts, updatedAt })]),
      );
      await closePanel();
      container = await reopenPanel();
      return results(container);
    };
    if (seen) expect(await sending(1, 1)).toHaveLength(1);
    // The failure of the first send and its wait were never on the screen.
    expect(await sending(2, 2)).toEqual([]);
  });

  it("keeps the reason of a send when a closed panel gets its older list late", async () => {
    const container = await renderSection([record({ status: "retryNeeded" })]);
    const reason = "The note is open elsewhere.";
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      unfinished: [unfinished({ state: "held", reason })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");

    let late: (list: OutboxListing) => void = () => {};
    vi.mocked(readTaskIntegrations).mockImplementationOnce(
      () => new Promise((resolve) => { late = resolve; }),
    );
    await closePanel();
    await reopenPanel();
    await closePanel();
    const at = { updatedAt: "2099-01-01T00:00:00Z" };
    vi.mocked(readTaskIntegrations).mockResolvedValue(
      listing([record({ status: "syncing", ...at })]),
    );
    const reopened = await reopenPanel();
    expect(results(reopened)).toHaveLength(1);
    await act(async () => late(listing([record({ status: "ready", ...at })])));
    expect(results(reopened)).toHaveLength(1);
    expect(results(reopened)[0]).toContain(reason);
  });

  it("shows the row of a request that another sync had before the run", async () => {
    const early = { updatedAt: "2026-07-21T00:02:00Z" };
    const reason = "Another sync is sending this request.";
    for (const seen of [true, false]) {
      const container = await renderSection([record({ status: "retryNeeded" })]);
      await act(async () => {
        headerButton(container).click();
      });
      const show = (status: OutboxRecord["status"]) =>
        vi.mocked(readTaskIntegrations).mockResolvedValue(listing([record({ status, ...early })]));
      const badge = (panel: HTMLElement) =>
        panel.querySelector(".today-sync-status-row")!.textContent;
      const label = (key: "syncing" | "retryNeeded" | "notSent") =>
        translate("ko", `today.sync.status.${key}`);
      show(seen ? "syncing" : "retryNeeded");
      vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
        drained: 0,
        failed: 0,
        blocked: 0,
        unfinished: [unfinished({ state: "notSent", reason, otherSync: true, ...early })],
      });
      await press("today.sync.retry");
      expect(badge(container)).toContain(label(seen ? "syncing" : "retryNeeded"));
      expect(badge(container)).not.toContain(label("notSent"));
      expect(results(container)[0]).toContain(reason);

      if (seen) {
        show("retryNeeded");
        await closePanel();
        const reopened = await reopenPanel();
        expect(badge(reopened)).toContain(label("retryNeeded"));
        expect(results(reopened)).toEqual([]);
      }
      await closePanel();
      resetSyncStateForTests();
    }
  });

  it.each([
    ["a held request", { state: "held" as const }],
    ["a request that another sync had", { state: "notSent" as const, otherSync: true }],
  ])("drops the reason when another process ends %s and its file is gone", async (_, entry) => {
    let container = await renderSection([record({ status: "retryNeeded" })]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({
      drained: 0,
      failed: 0,
      blocked: 1,
      unfinished: [unfinished({ reason: "The note is open elsewhere.", ...entry })],
    });
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    const readAgain = async (...list: Parameters<typeof listing>) => {
      vi.mocked(readTaskIntegrations).mockResolvedValue(listing(...list));
      await closePanel();
      container = await reopenPanel();
      return results(container).filter((line) => line?.includes("open elsewhere")).length;
    };
    expect(await readAgain([], [{ file: "/w/ob-1.json", reason: "damaged" }])).toBe(1);
    expect(await readAgain([])).toBe(0);
  });

  it("does not let an older read replace the list of a later one", async () => {
    const container = await renderSection([record({ status: "retryNeeded" })]);
    vi.mocked(taskIntegrationsDrain).mockResolvedValueOnce({ drained: 1, failed: 0, blocked: 0 });
    let older: (current: OutboxListing) => void = () => {};
    vi.mocked(readTaskIntegrations).mockImplementationOnce(
      () => new Promise((resolve) => { older = resolve; }),
    );
    await act(async () => {
      headerButton(container).click();
    });
    await press("today.sync.retry");
    vi.mocked(readTaskIntegrations).mockResolvedValue(listing([record({ status: "synced" })]));
    await press("today.sync.refresh");
    await act(async () => {
      older(listing([record({ status: "retryNeeded" })]));
    });
    expect(container.querySelector(".today-sync-badge")?.textContent).toBe(
      translate("ko", "today.sync.status.synced"),
    );
  });

  it("says that the plan changed while the top priorities were applied", async () => {
    const container = await renderSection([], [], true);
    vi.mocked(webActionsApply).mockResolvedValue({
      applied: 0,
      skipped: 0,
      stale: 0,
      invalid: 0,
      items: [],
      outboxIds: [],
    });
    await act(async () => {
      headerButton(container).click();
    });
    vi.mocked(webActionsImportTop).mockResolvedValueOnce({
      imported: 0,
      changed: false,
      truncated: 0,
      reason: "conflict",
    });
    await press("today.sync.web.apply");
    expect(results(container)).toContain(translate("ko", "today.sync.web.topConflict"));
    expect(contextReload).not.toHaveBeenCalled();
  });

  it("opens the changed plan also when the panel was closed during the apply", async () => {
    const container = await renderSection([], [], true);
    vi.mocked(webActionsApply).mockResolvedValue({
      applied: 0,
      skipped: 0,
      stale: 0,
      invalid: 0,
      items: [],
      outboxIds: [],
    });
    await act(async () => {
      headerButton(container).click();
    });
    let answer: () => void = () => {};
    vi.mocked(webActionsImportTop).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ imported: 3, changed: true, truncated: 0, reason: "imported" });
        }),
    );
    await press("today.sync.web.apply");
    await closePanel();
    await act(async () => {
      answer();
    });
    expect(contextReload).toHaveBeenCalledTimes(1);
  });

  it("shows the truncation notice even when nothing is pending", async () => {
    // The worst case: the plan already holds what fits, so `changed` is false
    // and there is nothing to apply, yet entries are dropped on every poll.
    // A notice hung off pending state, or the section's early return, would
    // hide that permanently.
    const container = await renderSection([], [], false, 2);

    expect(container.querySelector(".today-sync-status")).not.toBeNull();
    await act(async () => {
      headerButton(container).click();
    });
    expect(container.textContent).toContain(
      translate("ko", "today.sync.web.topTruncated", { count: 2, lane: 3 }),
    );
  });
});
