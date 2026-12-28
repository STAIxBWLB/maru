// @vitest-environment jsdom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleContext, t as translate } from "../../lib/i18n";
import "../../lib/i18n/testing";
import { DEFAULT_MARU_SETTINGS } from "../../lib/settings";
import type { OutboxRecord, TodaySnapshot, WebActionSummary } from "../../lib/today";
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

async function renderSection(
  records: OutboxRecord[],
  pending: WebActionSummary[] = [],
  topPending = false,
  topTruncated = 0,
): Promise<HTMLElement> {
  vi.mocked(readTaskIntegrations).mockResolvedValue(records);
  vi.mocked(webActionsScan).mockResolvedValue(pending);
  vi.mocked(webActionsImportTop).mockResolvedValue(
    topPending
      ? { imported: 3, changed: true, truncated: topTruncated, reason: "pending" }
      : { imported: 0, changed: false, truncated: topTruncated, reason: "already_current" },
  );
  const contextValue: TodayContextValue = {
    workPath: "/tmp/work",
    settings: { ...DEFAULT_MARU_SETTINGS.tasks.today, autoPlan: false },
    timezone: "Asia/Seoul",
    gwsBinary: "/opt/gws",
    defaultTaskList: "list-default",
    snapshot: { logicalDay: "2026-08-16" } as TodaySnapshot,
    loading: false,
    mutate: vi.fn(async () => null),
    reload: contextReload,
  };
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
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
  return container;
}

function headerButton(container: HTMLElement): HTMLButtonElement {
  return container.querySelector<HTMLButtonElement>(".today-sync-status-header")!;
}

describe("TodaySyncStatus", () => {
  afterEach(() => {
    vi.clearAllMocks();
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
    });
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 0, failed: 0, blocked: 0 });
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
    });
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 0, failed: 0, blocked: 0 });
    await act(async () => {
      apply!.click();
    });
    // The real import runs without dryRun, and a change reloads the snapshot.
    expect(webActionsImportTop).toHaveBeenCalledWith("/tmp/work", "2026-08-16", false, 3);
    expect(contextReload).toHaveBeenCalled();
  });

  it("applying web actions drains and reloads, and never commits", async () => {
    const container = await renderSection([], [webAction(), webAction({ id: "wa-2" })]);
    vi.mocked(webActionsApply).mockResolvedValue({
      applied: 1,
      skipped: 0,
      stale: 1,
      invalid: 0,
      items: [],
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
    const loadsBefore = vi.mocked(readTaskIntegrations).mock.calls.length;
    await act(async () => {
      apply.click();
    });
    expect(webActionsApply).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "list-default",
    );
    // The provider ops the receipts queued go out in the same click.
    expect(taskIntegrationsDrain).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "/opt/gws",
    );
    expect(vi.mocked(readTaskIntegrations).mock.calls.length).toBe(loadsBefore + 1);
    // Result line reports every bucket, and points at Git Sync for the push.
    const result = container.querySelector(".today-sync-web-result")?.textContent ?? "";
    expect(result).toContain("Git Sync");
    expect(result).toContain("재시도 필요 1건");
    // The web-selected Top 3 is reconciled in the same click, and a change
    // reloads the snapshot so the plan on screen matches.
    expect(webActionsImportTop).toHaveBeenCalledWith("/tmp/work", "2026-08-16", false, 3);
    expect(contextReload).toHaveBeenCalled();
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
    // In-flight states (prepared/ready/syncing) all read as "syncing".
    expect(rows[1].textContent).toContain("다시 열기");
    expect(rows[1].textContent).toContain("동기화 중");
  });

  it("shows the guarded repair only for one blocked web upsert, then leaves provider work to Retry", async () => {
    const blocked = record({
      op: "upsert",
      status: "authBlocked",
      googleTaskId: "",
      googleTaskListId: "invalid-list",
      webActionId: "wa-1",
      lastError: "Invalid task list",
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
    vi.mocked(taskIntegrationsRetry).mockResolvedValue({ requeued: 1 });
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 0, failed: 0, blocked: 1 });
    await act(async () => {
      retry!.click();
    });
    expect(taskIntegrationsRetry).toHaveBeenCalledWith("/tmp/work", ["ob-1"], expect.any(String));
    expect(taskIntegrationsDrain).toHaveBeenCalledWith("/tmp/work", expect.any(String), "/opt/gws");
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
    vi.mocked(taskIntegrationsRetry).mockResolvedValue({ requeued: 1 });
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
    vi.mocked(readTaskIntegrations).mockResolvedValue([]);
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
    vi.mocked(taskIntegrationsRetry).mockResolvedValue({ requeued: 1 });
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
    expect(taskIntegrationsRetry).toHaveBeenCalledTimes(1);
    expect(taskIntegrationsRetry).toHaveBeenCalledWith(
      "/tmp/work",
      ["ob-repaired"],
      expect.any(String),
    );
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
    expect(taskIntegrationsDrain).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "/opt/gws",
    );
    expect(vi.mocked(readTaskIntegrations).mock.calls.length).toBe(loadsBefore + 1);
    expect(container.querySelectorAll(".today-sync-status-row")).toHaveLength(1);
    expect(container.textContent).toContain(translate("ko", "today.sync.retrySuccess"));
  });

  it("locks a retry against rapid double activation", async () => {
    const failing = record({ id: "ob-double", status: "authBlocked", attempts: 0 });
    const container = await renderSection([failing]);
    let finishRetry: ((value: { requeued: number }) => void) | undefined;
    vi.mocked(taskIntegrationsRetry).mockImplementation(
      () => new Promise((resolve) => { finishRetry = resolve; }),
    );
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 1, failed: 0, blocked: 0 });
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
    expect(taskIntegrationsRetry).toHaveBeenCalledTimes(1);
    await act(async () => {
      finishRetry?.({ requeued: 1 });
      await Promise.resolve();
    });
    expect(taskIntegrationsDrain).toHaveBeenCalledTimes(1);
  });

  it("shows a retry IPC failure, reloads the row, and does not drain", async () => {
    const failing = record({ id: "ob-error", status: "authBlocked", attempts: 0 });
    const container = await renderSection([failing]);
    vi.mocked(taskIntegrationsRetry).mockRejectedValue(new Error("write denied"));
    await act(async () => {
      headerButton(container).click();
    });
    const retry = container.querySelector<HTMLButtonElement>(".today-sync-status-row .today-panel-link")!;
    const loadsBefore = vi.mocked(readTaskIntegrations).mock.calls.length;
    await act(async () => {
      retry.click();
    });
    expect(taskIntegrationsRetry).toHaveBeenCalledWith("/tmp/work", ["ob-error"], expect.any(String));
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
    expect(vi.mocked(readTaskIntegrations).mock.calls.length).toBe(loadsBefore + 1);
    expect(container.textContent).toContain(translate("ko", "today.sync.retryError"));
  });

  it("disables the guarded repair and Retry while the local repair is busy", async () => {
    const container = await renderSection([
      record({
        op: "upsert",
        status: "authBlocked",
        googleTaskId: "",
        googleTaskListId: null,
        webActionId: "wa-1",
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
      lastError: "Invalid task list",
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
    expect(errorContainer.textContent).toContain(translate("ko", "today.sync.repairTaskListError"));
    expect(taskIntegrationsRetry).not.toHaveBeenCalled();
    expect(taskIntegrationsDrain).not.toHaveBeenCalled();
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

  it("retry button requeues, drains, then reloads", async () => {
    const failing = record({ id: "ob-9", status: "retryNeeded", attempts: 3 });
    const container = await renderSection([failing]);
    vi.mocked(taskIntegrationsRetry).mockResolvedValue({ requeued: 1 });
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
    expect(taskIntegrationsRetry).toHaveBeenCalledWith("/tmp/work", ["ob-9"], expect.any(String));
    // The configured gws binary reaches the drain; PATH lookup is a fallback.
    expect(taskIntegrationsDrain).toHaveBeenCalledWith(
      "/tmp/work",
      expect.any(String),
      "/opt/gws",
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
    expect(row.textContent).not.toContain(translate("ko", "today.sync.unconfirmedInsertHint", { line: "googleTaskInsert: ob-1" }));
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
    expect(row.textContent).toContain(translate("ko", "today.sync.unconfirmedInsertHint", { line: "googleTaskInsert: ob-1" }));
    expect(row.textContent).not.toContain(translate("ko", "today.sync.authHint"));
  });

  it("refresh-all requeues everything failed, drains, and reloads", async () => {
    const container = await renderSection([record({ id: "ob-1", status: "synced" })]);
    vi.mocked(taskIntegrationsRetry).mockResolvedValue({ requeued: 0 });
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 1, failed: 0, blocked: 0 });
    await act(async () => {
      headerButton(container).click();
    });
    const refresh = container.querySelector<HTMLButtonElement>(
      ".today-sync-status-toolbar .today-panel-link",
    )!;
    const loadsBefore = vi.mocked(readTaskIntegrations).mock.calls.length;
    await act(async () => {
      refresh.click();
    });
    expect(taskIntegrationsRetry).toHaveBeenCalledWith("/tmp/work", null, expect.any(String));
    expect(taskIntegrationsDrain).toHaveBeenCalled();
    expect(vi.mocked(readTaskIntegrations).mock.calls.length).toBe(loadsBefore + 1);
  });
  it("shows why refresh-all sent nothing when gws is missing", async () => {
    const container = await renderSection([record({ id: "ob-1", status: "authBlocked" })]);
    vi.mocked(taskIntegrationsRetry).mockResolvedValue({ requeued: 1 });
    const reason = "cli_missing: gws CLI not found. Set the path in inbox settings";
    vi.mocked(taskIntegrationsDrain).mockRejectedValue(reason);
    await act(async () => {
      headerButton(container).click();
    });
    const refresh = container.querySelector<HTMLButtonElement>(
      ".today-sync-status-toolbar .today-panel-link",
    )!;
    await act(async () => {
      refresh.click();
    });
    const alerts = Array.from(container.querySelectorAll('[role="alert"]'));
    expect(alerts.map((alert) => alert.textContent)).toEqual([
      translate("ko", "today.sync.failed", { reason }),
    ]);

    // The next sync that finishes takes the message away.
    vi.mocked(taskIntegrationsDrain).mockResolvedValue({ drained: 1, failed: 0, blocked: 0 });
    await act(async () => {
      refresh.click();
    });
    expect(container.querySelector('[role="alert"]')).toBeNull();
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
