// Maru Today — Playwright fixture harness.
//
// The e2e webServer runs plain Vite (no Tauri backend), so every Today
// command wrapper (src/lib/today.ts, plus the api.ts browser fallbacks for
// scan_task_notes / scan_inbox_entries / read_document / save_document, and
// the catalog.ts e2e seam for catalog_scan / catalog_query used by the
// Today summary spec) resolves through per-command handlers registered here on
// `window.__MARU_E2E_INVOKE__` (see src/lib/e2eInvoke.ts). This module owns
// the deterministic fake: a serializable seed (logical day 2026-07-21, plan,
// yesterday items, captures, task events, outbox records) plus an in-page
// mini "today store" that applies mutations and records every invoke in
// `window.__MARU_E2E_CALLS__` for assertions.
//
// The whole page-side store lives inside the single addInitScript callback
// below — Playwright serializes that function, so it must stay self-contained
// (no imports, JSON-serializable seed only).

import { createHash } from "node:crypto";
import type { Page } from "@playwright/test";

export const FIXTURE_DAY = "2026-07-21";
export const FIXTURE_PREV_DAY = "2026-07-20";
export const FIXTURE_WORK_PATH = "mock://maru-sample-workspace";
// Workspace-scoped marker key (mirrors todayAutoOpenKey in todayRouting.ts).
export const TODAY_LAST_AUTO_OPEN_KEY = `maru:today:lastAutoOpenDay:v1:${FIXTURE_WORK_PATH}`;

export const TASK_A = "tasks/active/260720-plan-draft.md";
export const TASK_B = "tasks/active/260720-budget-review.md";
export const TASK_C = "tasks/active/260720-research-contract.md";
export const TASK_D = "tasks/active/260720-external-invite.md";
export const TASK_DONE = "tasks/archive/260719-weekly-report.md";

export const TASK_A_TITLE = "사업계획서 핵심안 확정";
export const TASK_B_TITLE = "공유대학 예산안 검토";
export const TASK_C_TITLE = "연구계약서 회신";
export const TASK_DONE_TITLE = "주간 보고 정리";

export interface TodaySeedOverrides {
  /** Value for the auto-open marker; null = marker absent (first launch). */
  markerDay?: string | null;
  /** Persisted ui.activeAppMode in the settings fallback (default "pkm"). */
  persistedMode?: string;
  locale?: string;
  themeMode?: string;
  dayState?: string;
  route?: string;
  autoOpen?: boolean;
  /** settings.today.enabled (default true). */
  todayEnabled?: boolean;
  /** settings.ui.todaySummaryRows (default: the app default). */
  todaySummaryRows?: number;
  /** settings.tasks.today.topLaneSize (default: the app default). */
  topLaneSize?: number;
  notificationsEnabled?: boolean;
  autoPlan?: boolean;
  plan?: unknown;
  yesterday?: unknown[];
  events?: unknown[];
  outbox?: unknown[];
  commitments?: unknown[];
  taskRows?: unknown[];
  inboxEntries?: unknown[];
  /** Rows for list_workspace_projects (default: three registry projects). */
  workspaceProjects?: unknown[];
  /** Rows for scan_project_activity (default: matches workspaceProjects). */
  projectActivity?: unknown[];
  /** Payload for catalog_scan (default: small deterministic report). */
  catalogReport?: unknown;
  /** Rows for catalog_query; filtered by req.kinds, capped by req.limit. */
  catalogEntries?: unknown[];
  /** Reject catalog_scan calls until the test explicitly recovers the mock. */
  catalogScanFailUntilRecovery?: boolean;
  documents?: Record<string, { content: string; revision?: string }>;
  brainDump?: string;
  rolloverFailures?: number;
}

export interface TodayInvokeCall {
  command: string;
  args: Record<string, unknown>;
}

function planItem(
  itemRef: unknown,
  lane: string,
  order: number,
  estimateMinutes: number | null,
  extra: Record<string, unknown> = {},
) {
  return {
    itemRef,
    lane,
    order,
    outcome: null,
    estimateMinutes,
    estimateProvisional: estimateMinutes === null,
    pinned: false,
    proposedBlock: null,
    calendarSync: { status: "none" },
    ...extra,
  };
}

function taskRow(
  relPath: string,
  title: string,
  status: string,
  frontmatterExtra: Record<string, unknown> = {},
  bucket = "active",
) {
  return {
    path: `${FIXTURE_WORK_PATH}/${relPath}`,
    relPath,
    fileName: relPath.split("/").pop(),
    bucket,
    sizeBytes: 320,
    updatedAt: "2026-07-20T18:00:00+09:00",
    frontmatter: { title, status, priority: "medium", project: "Maru", ...frontmatterExtra },
  };
}

function captureManifest(input: {
  id: string;
  channel: string;
  from: string;
  subject: string;
  receivedAt: string;
  estimate: number;
  description: string;
}) {
  return [
    `id: ${input.id}`,
    "status: pending",
    `channel: ${input.channel}`,
    `provider: ${input.channel}`,
    "kind: message",
    `received_at: ${input.receivedAt}`,
    "source:",
    `  from: ${input.from}`,
    `  subject: ${input.subject}`,
    "metadata:",
    "  classification: action",
    `  estimate_minutes: ${input.estimate}`,
    `  description: ${input.description}`,
    "",
  ].join("\n");
}

function inboxEntry(input: {
  id: string;
  channel: string;
  title: string;
  receivedAt: string;
  intakeMode?: string;
}) {
  const manifestPath = `inbox/items/pending/${input.id}/manifest.yaml`;
  return {
    id: input.id,
    kind: "pendingItem",
    path: `${FIXTURE_WORK_PATH}/${manifestPath}`,
    relPath: manifestPath,
    title: input.title,
    channel: input.channel,
    sourceKind: "message",
    dropPath: null,
    configuredRoot: "inbox",
    itemId: input.id,
    status: "pending",
    manifestPath,
    summaryPath: null,
    routePath: null,
    sizeBytes: 640,
    receivedAt: input.receivedAt,
    intakeMode: input.intakeMode ?? "auto",
  };
}

const CAPTURES = [
  {
    id: "2026-07-21-gws-budget",
    channel: "gws",
    from: "이수진 <soojin.lee@univ.ac.kr>",
    subject: "공유대학 예산안 검토 요청",
    receivedAt: "2026-07-20T21:14:00+09:00",
    estimate: 45,
    description: "예산안 초안을 검토하고 의견을 회신해 주세요.",
  },
  {
    id: "2026-07-21-gws-plan",
    channel: "gws",
    from: "김태훈 <taehoon.kim@partners.co.kr>",
    subject: "사업계획서 핵심안 초안 확인 부탁드립니다",
    receivedAt: "2026-07-20T17:42:00+09:00",
    estimate: 30,
    description: "핵심안 초안 검토 후 확정 여부를 알려주세요.",
  },
  {
    id: "2026-07-21-telegram-contract",
    channel: "telegram",
    from: "연구협력팀",
    subject: "연구계약서 3차 검토 의견 반영",
    receivedAt: "2026-07-20T15:08:00+09:00",
    estimate: 60,
    description: "3차 검토 의견을 반영한 계약서를 회신해 주세요.",
  },
  {
    id: "2026-07-21-kakao-hr",
    channel: "kakao",
    from: "카카오톡 채팅",
    subject: "인사팀 근무제도 변경 안내 확인 부탁",
    receivedAt: "2026-07-20T12:38:00+09:00",
    estimate: 20,
    description: "변경 안내문을 확인하고 팀에 공유해 주세요.",
  },
  {
    id: "2026-07-21-mso-followup",
    channel: "mso",
    from: "Outlook",
    subject: "주간 사업 점검 회의 후속: 지표 업데이트",
    receivedAt: "2026-07-20T10:10:00+09:00",
    estimate: 25,
    description: "회의에서 합의한 지표 업데이트를 반영해 주세요.",
  },
];

function defaultDocuments(): Record<string, { content: string; revision?: string }> {
  const documents: Record<string, { content: string; revision?: string }> = {};
  for (const capture of CAPTURES) {
    documents[`inbox/items/pending/${capture.id}/manifest.yaml`] = {
      content: captureManifest(capture),
    };
  }
  for (const [relPath, title] of [
    [TASK_A, TASK_A_TITLE],
    [TASK_B, TASK_B_TITLE],
    [TASK_C, TASK_C_TITLE],
    [TASK_D, "외부 위원 초청 일정 확정"],
    [TASK_DONE, TASK_DONE_TITLE],
  ] as const) {
    documents[relPath] = {
      content: `---\ntitle: ${title}\nstatus: active\n---\n# ${title}\n`,
    };
  }
  documents[`tasks/daily/${FIXTURE_DAY}.md`] = {
    content: [
      "---",
      "type: journal",
      "---",
      `# ${FIXTURE_DAY}`,
      "",
      "<!-- maru:today -->",
      "",
      "## Reflection",
      "",
      "",
    ].join("\n"),
  };
  return documents;
}

function defaultTaskRows() {
  return [
    // The one open task with a Google link.
    taskRow(TASK_A, TASK_A_TITLE, "active", {
      googleTaskId: "gt-plan-draft",
      priority: "high",
      due: FIXTURE_DAY,
      project: "rise-a2cl",
    }),
    // On a project nothing has touched since April: open work on a quiet
    // project is the portfolio card's second attention reason.
    taskRow(TASK_B, TASK_B_TITLE, "active", {
      priority: "high",
      project: "oda-koica-tiu",
    }),
    taskRow(TASK_C, TASK_C_TITLE, "active"),
    taskRow(TASK_D, "외부 위원 초청 일정 확정", "active"),
    taskRow(
      TASK_DONE,
      TASK_DONE_TITLE,
      "done",
      { done: FIXTURE_DAY, completedAt: "2026-07-21T09:05:00+09:00", googleTaskId: "gt-1" },
      "archive",
    ),
  ];
}

/** A parent, its sub-project, and an unrelated unit — enough to exercise
 *  folding, category chips, and the attention sort. */
function defaultWorkspaceProjects() {
  return [
    { id: "rise", name: "RISE 사업단", path: "projects/rise", status: "active" },
    {
      id: "rise-a2cl",
      name: "A2CL 성장엔진",
      path: "projects/rise/a2cl-growth-engine",
      status: "active",
    },
    { id: "oda-koica-tiu", name: "KOICA TIU", path: "projects/oda/koica-tiu", status: "active" },
  ];
}

function defaultProjectActivity() {
  return [
    // Fresh relative to FIXTURE_DAY, so RISE is active rather than quiet.
    { id: "rise", path: "projects/rise", lastMeetingDay: "2026-07-18", lastActivityAt: "2026-07-20T18:00:00+09:00" },
    {
      id: "rise-a2cl",
      path: "projects/rise/a2cl-growth-engine",
      lastMeetingDay: "2026-07-19",
      lastActivityAt: "2026-07-20T09:00:00+09:00",
    },
    // Untouched for months: open work here should read as gone quiet.
    {
      id: "oda-koica-tiu",
      path: "projects/oda/koica-tiu",
      lastMeetingDay: null,
      lastActivityAt: "2026-04-02T09:00:00+09:00",
    },
  ];
}

function defaultYesterday() {
  const done = [1, 2, 3, 4, 5, 6].map((index) => ({
    taskId: `yd-${index}`,
    title: [
      "공유대학 TF 정기 회의 및 결정사항 정리",
      "파트너사 미팅 및 제안 범위 확정",
      "주간 KPI 보고서 송부",
      "실습실 장비 점검 요청",
      "강의 평가 결과 검토",
      "예산 집행률 취합",
    ][index - 1],
    status: "done",
    progress: null,
    resolution: null,
    deferDate: null,
  }));
  return [
    ...done,
    {
      taskId: "yp-1",
      title: "사업계획서 초안 작성",
      status: "in-progress",
      progress: 70,
      resolution: null,
      deferDate: null,
    },
    {
      taskId: "yp-2",
      title: "연구성과 지표 수집 및 정리",
      status: "in-progress",
      progress: 40,
      resolution: null,
      deferDate: null,
    },
    {
      taskId: "yc-1",
      title: "외부 위원 초청 일정 확정",
      status: "active",
      progress: 0,
      resolution: null,
      deferDate: null,
    },
    {
      taskId: "yc-2",
      title: "하계 인턴 모집 공고 게시",
      status: "active",
      progress: 0,
      resolution: null,
      deferDate: null,
    },
    {
      taskId: "yc-3",
      title: "서버 증설 견적 비교",
      status: "active",
      progress: 0,
      resolution: null,
      deferDate: null,
    },
  ];
}

function defaultPlan() {
  return {
    logicalDay: FIXTURE_DAY,
    inputRevision: "rev-1",
    top: [
      planItem({ kind: "task", taskId: TASK_A }, "top", 0, 45),
      planItem({ kind: "task", taskId: TASK_B }, "top", 1, 30),
      planItem({ kind: "task", taskId: TASK_C }, "top", 2, 60),
    ],
    flexible: [],
    overflow: [],
    reasons: [],
    warnings: [],
  };
}

function defaultEvents() {
  return [
    {
      ts: "2026-07-21T09:41:00+09:00",
      kind: "task_completed",
      taskId: TASK_B,
      payload: { taskPath: TASK_B },
    },
    {
      ts: "2026-07-21T08:55:00+09:00",
      kind: "task_deferred",
      taskId: TASK_D,
      payload: { deferDate: "2026-07-22", taskPath: TASK_D },
    },
  ];
}

function defaultOutbox() {
  return [
    {
      id: "obx-1",
      op: "complete",
      taskPath: TASK_DONE,
      googleTaskId: "gt-1",
      googleTaskListId: null,
      status: "retryNeeded",
      attempts: 2,
      nextRetryAt: null,
      lastError: "mock HTTP 401 unauthorized",
      createdAt: "2026-07-21T09:00:00+09:00",
      updatedAt: "2026-07-21T09:05:00+09:00",
    },
  ];
}

function defaultCommitments() {
  return [
    {
      title: "주간 사업 점검 회의",
      startIso: "2026-07-21T10:00:00+09:00",
      endIso: "2026-07-21T11:30:00+09:00",
      source: "local",
    },
    {
      title: "온라인 협의",
      startIso: "2026-07-21T14:00:00+09:00",
      endIso: "2026-07-21T15:00:00+09:00",
      source: "local",
    },
  ];
}

function defaultCatalogReport() {
  return {
    scanned_at: "2026-07-21T03:30:00+09:00",
    entries_count: 4,
    by_kind: { "deadline-due": 2, "approval-in-flight": 1, "evidence-unlinked": 1 },
    bus_seen: ["AI혁신처"],
    warnings: [],
    elapsed_ms: 3,
  };
}

function defaultCatalogEntries() {
  const base = {
    business_unit: "AI혁신처",
    last_updated: "2026-07-20T09:00:00+09:00",
  };
  return [
    {
      ...base,
      path: "ops/ai-innovation/rise-interim-report.md",
      kind: "deadline-due",
      title: "RISE 사업 중간보고서",
      category: "formal-report",
      deadline: "2026-07-25",
      approval_status: null,
      evidence_kind: null,
    },
    {
      ...base,
      path: "ops/ai-innovation/koica-plan.md",
      kind: "deadline-due",
      title: "KOICA 사업계획서",
      category: "formal-report",
      deadline: "2026-07-28",
      approval_status: null,
      evidence_kind: null,
    },
    {
      ...base,
      path: "ops/ai-innovation/summer-budget-approval.md",
      kind: "approval-in-flight",
      title: "여름학기 예산 결재",
      category: "admin-approval",
      deadline: null,
      approval_status: "in-review",
      evidence_kind: null,
    },
    {
      ...base,
      path: "ops/ai-innovation/equipment-receipt.md",
      kind: "evidence-unlinked",
      title: "실습실 장비 구입 증빙",
      category: "evidence-cert",
      deadline: null,
      approval_status: null,
      evidence_kind: "receipt",
    },
  ];
}

/** Build the JSON-serializable seed for the in-page fake Today backend. */
export function buildTodaySeed(overrides: TodaySeedOverrides = {}) {
  const documents = overrides.documents ?? defaultDocuments();
  const taskRows = (overrides.taskRows ?? defaultTaskRows()).map(row => {
    if (!row || typeof row !== "object" || !("relPath" in row) || typeof row.relPath !== "string") return row;
    const content = documents[row.relPath]?.content ?? JSON.stringify(row);
    return { revision: createHash("sha256").update(content).digest("hex"), ...row };
  });
  const snapshot = {
    logicalDay: FIXTURE_DAY,
    generatedAt: "2026-07-21T03:30:00+09:00",
    revision: "rev-1",
    dayState: overrides.dayState ?? "preparing",
    route: overrides.route ?? "prepare",
    stage: "prepare",
    timezone: "Asia/Seoul",
    dayStart: "03:30",
    sleepStart: "21:30",
    brainDump: overrides.brainDump ?? "",
    plan: overrides.plan === undefined ? defaultPlan() : overrides.plan,
    yesterday: overrides.yesterday ?? defaultYesterday(),
    capacity: null,
    carryovers: [],
    captureDecisions: {},
    sources: [],
    unconfirmedContent: false,
  };
  return {
    workPath: FIXTURE_WORK_PATH,
    logicalDay: FIXTURE_DAY,
    previousLogicalDay: FIXTURE_PREV_DAY,
    markerKey: TODAY_LAST_AUTO_OPEN_KEY,
    markerDay: overrides.markerDay === undefined ? FIXTURE_DAY : overrides.markerDay,
    locale: overrides.locale ?? "ko",
    settings: {
      ui: {
        activeAppMode: overrides.persistedMode ?? "pkm",
        themeMode: overrides.themeMode ?? "light",
        ...(overrides.todaySummaryRows === undefined
          ? {}
          : { todaySummaryRows: overrides.todaySummaryRows }),
        // The reference shell has no right pane. The app auto-closes it on
        // mode *change* into tasks, but a straight boot into tasks keeps it.
        // Seed it closed to match the reference layout.
        layout: { outlineOpen: false },
      },
      tasks: {
        today: {
          enabled: overrides.todayEnabled ?? true,
          ...(overrides.topLaneSize === undefined
            ? {}
            : { topLaneSize: overrides.topLaneSize }),
          dayStart: "03:30",
          sleepStart: "21:30",
          notificationEnabled: overrides.notificationsEnabled ?? true,
          autoOpenFirstDailyLaunch: overrides.autoOpen ?? true,
          // Deterministic tests drive plan changes explicitly; the debounced
          // auto-planner would add timing-dependent setPlan mutations.
          autoPlan: overrides.autoPlan ?? false,
        },
      },
    },
    snapshot,
    events: overrides.events ?? defaultEvents(),
    outbox: overrides.outbox ?? defaultOutbox(),
    commitments: overrides.commitments ?? defaultCommitments(),
    rolloverFailures: overrides.rolloverFailures ?? 0,
    catalogReport: overrides.catalogReport ?? defaultCatalogReport(),
    catalogEntries: overrides.catalogEntries ?? defaultCatalogEntries(),
    catalogScanFailUntilRecovery: overrides.catalogScanFailUntilRecovery ?? false,
    taskRows,
    workspaceProjects: overrides.workspaceProjects ?? defaultWorkspaceProjects(),
    projectActivity: overrides.projectActivity ?? defaultProjectActivity(),
    inboxEntries:
      overrides.inboxEntries ??
      CAPTURES.map((capture, index) =>
        inboxEntry({
          id: capture.id,
          channel: capture.channel,
          title: capture.subject,
          receivedAt: capture.receivedAt,
          intakeMode: index % 2 === 0 ? "auto" : "manual",
        }),
      ),
    documents,
  };
}

export type TodaySeed = ReturnType<typeof buildTodaySeed>;

/**
 * Register the fake Today backend on every load of `page`. Also seeds
 * localStorage (locale, settings fallback, auto-open marker) before any app
 * code runs.
 */
export async function installTodayMocks(page: Page, seed: TodaySeed): Promise<void> {
  await page.addInitScript((injected: TodaySeed) => {
    const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

    // --- localStorage seeds (locale, persisted settings, auto-open marker) --
    // Init scripts re-run on every navigation; seed only once per tab
    // (sessionStorage survives reloads) so mode switches the test performs
    // stay persisted — the same guard pattern as e2e/smoke.spec.ts.
    if (window.sessionStorage.getItem("maru:e2e:today-seeded") !== "true") {
      if (injected.locale) window.localStorage.setItem("maru:locale:v1", injected.locale);
      window.localStorage.setItem(
        `maru:settings:fallback:v1:${injected.workPath}`,
        JSON.stringify(injected.settings),
      );
      if (injected.markerDay) {
        window.localStorage.setItem(injected.markerKey, injected.markerDay);
      }
      window.sessionStorage.setItem("maru:e2e:today-seeded", "true");
    }

    // --- fake backend state --------------------------------------------------
    const state = {
      logicalDay: injected.logicalDay,
      previousLogicalDay: injected.previousLogicalDay,
      snapshot: clone(injected.snapshot),
      revisionCounter: 1,
      events: clone(injected.events),
      outbox: clone(injected.outbox),
      commitments: clone(injected.commitments),
      taskRows: clone(injected.taskRows),
      inboxEntries: clone(injected.inboxEntries),
      workspaceProjects: clone(injected.workspaceProjects),
      projectActivity: clone(injected.projectActivity),
      documents: clone(injected.documents) as Record<string, { content: string; revision?: string }>,
      transitionCounter: 0,
      rolloverFailures: injected.rolloverFailures,
      catalogScanFailUntilRecovery: injected.catalogScanFailUntilRecovery,
    };

    const calls: Array<{ command: string; args: Record<string, unknown> }> = [];
    (window as unknown as { __MARU_E2E_CALLS__: typeof calls }).__MARU_E2E_CALLS__ = calls;

    const bumpRevision = () => `rev-${(state.revisionCounter += 1)}`;

    const refKey = (ref: { kind: string; taskId?: string; captureId?: string }) =>
      ref.kind === "task" ? `task:${ref.taskId ?? ""}` : `capture:${ref.captureId ?? ""}`;

    const applyMutation = (mutation: {
      type: string;
      route?: string;
      brainDump?: string;
      plan?: unknown;
      taskId?: string | null;
      resolution?: string;
      deferDate?: string | null;
      itemRef?: { kind: string; taskId?: string; captureId?: string };
      selected?: boolean;
      destination?: string | null;
      captureId?: string;
      decision?: string;
      taskPath?: string | null;
    }) => {
      const snap = state.snapshot as Record<string, unknown> & {
        yesterday: Array<Record<string, unknown>>;
        captureDecisions: Record<string, Record<string, unknown>>;
        plan: {
          top: Array<Record<string, unknown>>;
          flexible: Array<Record<string, unknown>>;
          overflow: Array<Record<string, unknown>>;
        } | null;
      };
      switch (mutation.type) {
        case "setRoute":
          snap.route = mutation.route;
          break;
        case "setBrainDump":
          snap.brainDump = mutation.brainDump;
          break;
        case "confirmSetup":
          snap.dayState = "planned";
          break;
        case "quickSkip":
          snap.dayState = "skipped";
          break;
        case "setPlan":
          snap.plan = mutation.plan as typeof snap.plan;
          break;
        case "applyYesterdayDecision": {
          const item = snap.yesterday.find((entry) => entry.taskId === mutation.taskId);
          if (item) {
            item.resolution = mutation.resolution;
            item.deferDate = mutation.deferDate ?? null;
          }
          break;
        }
        case "setCaptureDecision":
          if (mutation.captureId && mutation.decision) {
            snap.captureDecisions[mutation.captureId] = {
              decision: mutation.decision,
              deferDate: mutation.deferDate ?? null,
              taskId: mutation.taskId ?? null,
              taskPath: mutation.taskPath ?? null,
            };
          }
          break;
        case "setCalendarSync": {
          if (snap.plan && mutation.itemRef) {
            const key = refKey(mutation.itemRef);
            const items = [...snap.plan.top, ...snap.plan.flexible, ...snap.plan.overflow];
            const item = items.find(
              (entry) => refKey(entry.itemRef as never) === key,
            );
            if (item) {
              item.calendarSync = mutation.selected
                ? { status: "selected", destination: mutation.destination ?? null }
                : { status: "none" };
            }
          }
          break;
        }
        case "undo":
          // The real backend pops the undo stack; the fake keeps the current
          // snapshot (undo availability is asserted in unit tests).
          break;
        default:
          break;
      }
      snap.revision = bumpRevision();
    };

    const documentPayload = (path: string, content: string, revision?: string) => ({
      path: `${injected.workPath}/${path}`,
      relPath: path,
      title: path.split("/").pop() ?? path,
      content,
      body: content.replace(/^---[\s\S]*?---\n/, ""),
      revision: revision ?? "rev-doc-1",
    });

    const handlers: Record<string, (args: Record<string, unknown>) => unknown> = {
      today_logical_day: () => ({
        logicalDay: state.logicalDay,
        previousLogicalDay: state.previousLogicalDay,
        isNewDayBoundary: true,
      }),
      today_open: () => ({ ...clone(state.snapshot), logicalDay: state.logicalDay }),
      today_mutate: (args) => {
        // Mirror the Rust optimistic-concurrency guards (today_store.rs):
        // stale expectedRevision and stale setPlan inputRevision both reject
        // with the same today_conflict error shape.
        const snapRevision = String((state.snapshot as { revision?: unknown }).revision ?? "");
        const expected = String(args.expectedRevision ?? "");
        if (expected !== snapRevision) {
          throw Object.assign(
            new Error(`expected revision ${expected}, found ${snapRevision}`),
            { code: "today_conflict" },
          );
        }
        const mutation = args.mutation as { type?: string; plan?: { inputRevision?: string } };
        if (mutation.type === "setPlan" && mutation.plan?.inputRevision !== snapRevision) {
          throw Object.assign(
            new Error(
              `expected revision ${mutation.plan?.inputRevision ?? ""}, found ${snapRevision}`,
            ),
            { code: "today_conflict" },
          );
        }
        applyMutation(args.mutation as never);
        return clone(state.snapshot);
      },
      today_finalize_setup: (args) => {
        const request = args.request as {
          logicalDay: string;
          expectedRevision: string;
          action: "confirm" | "skip";
          plan: {
            top: Array<Record<string, unknown>>;
            flexible: Array<Record<string, unknown>>;
            overflow: Array<Record<string, unknown>>;
          } | null;
          captures: Array<{
            captureId: string;
            title: string;
            summary?: string | null;
          }>;
        };
        const snap = state.snapshot as Record<string, unknown> & {
          revision: string;
          yesterday: Array<Record<string, unknown>>;
          captureDecisions: Record<string, Record<string, unknown>>;
          plan: typeof request.plan;
        };
        if (request.logicalDay !== state.logicalDay) {
          throw new Error(`today_plan_day_mismatch: ${request.logicalDay} != ${state.logicalDay}`);
        }
        if (request.expectedRevision !== snap.revision) {
          throw Object.assign(
            new Error(
              `expected revision ${request.expectedRevision}, found ${snap.revision}`,
            ),
            { code: "today_conflict" },
          );
        }

        const materialized: Array<{
          captureId: string;
          taskId: string;
          taskPath: string;
        }> = [];
        const captureById = new Map(request.captures.map((capture) => [capture.captureId, capture]));
        const plan = request.action === "confirm" ? clone(request.plan) : null;
        if (plan) {
          for (const item of [...plan.top, ...plan.flexible, ...plan.overflow]) {
            const itemRef = item.itemRef as
              | { kind: "capture"; captureId: string }
              | { kind: "task"; taskId: string };
            if (itemRef.kind !== "capture") continue;
            const capture = captureById.get(itemRef.captureId);
            if (!capture) {
              throw new Error(`today_finalize_capture_missing: ${itemRef.captureId}`);
            }
            const relPath = `tasks/active/e2e-capture-${itemRef.captureId}.md`;
            const taskId = `e2e-task-${itemRef.captureId}`;
            materialized.push({ captureId: itemRef.captureId, taskId, taskPath: relPath });
            item.itemRef = { kind: "task", taskId };
            snap.captureDecisions[itemRef.captureId] = {
              decision: "materialized",
              taskId,
              taskPath: relPath,
            };
            if (
              !state.taskRows.some(
                (row) => (row as { taskId?: string }).taskId === taskId,
              )
            ) {
              state.taskRows.push({
                path: `${injected.workPath}/${relPath}`,
                relPath,
                fileName: relPath.split("/").pop(),
                revision: `capture-${taskId}`,
                bucket: "active",
                taskId,
                title: capture.title,
                sizeBytes: 128,
                updatedAt: "2026-07-21T09:00:00+09:00",
                frontmatter: {
                  taskId,
                  title: capture.title,
                  status: "active",
                },
              });
            }
          }
        }
        for (const item of snap.yesterday) {
          if (item.resolution == null) item.resolution = "keepLater";
        }
        snap.plan = plan;
        snap.dayState = request.action === "confirm" ? "planned" : "skipped";
        snap.stage = "execute";
        snap.route = "execute";
        snap.revision = bumpRevision();
        return {
          snapshot: clone(state.snapshot),
          materialized,
          replayed: false,
        };
      },
      create_task_note: (args) => {
        const draft = args.draft as {
          title?: string;
          frontmatter?: Record<string, unknown>;
        };
        const title = String(draft.title ?? "새 작업");
        const relPath = `tasks/active/e2e-created-${(state.transitionCounter += 1)}.md`;
        return {
          path: `${injected.workPath}/${relPath}`,
          relPath,
          fileName: relPath.split("/").pop(),
          revision: `created-${state.transitionCounter}`,
          bucket: "active",
          sizeBytes: 128,
          updatedAt: "2026-07-21T09:00:00+09:00",
          frontmatter: { title, status: "active", ...(draft.frontmatter ?? {}) },
        };
      },
      today_rollover: () => {
        if (state.rolloverFailures > 0) {
          state.rolloverFailures -= 1;
          throw new Error("mock rollover failure");
        }
        return {
          closedDay: state.previousLogicalDay,
          newDay: state.logicalDay,
          seeded: 0,
        };
      },
      today_notify_new_day: () => ({ sent: true, permission: "granted" }),
      read_task_events: (args) => {
        const day = typeof args.day === "string" ? args.day : null;
        return clone(
          day
            ? state.events.filter((event) => String((event as { ts?: string }).ts).startsWith(day))
            : state.events,
        );
      },
      // Like the backend: the one answer about which note an item means. The
      // event log also closes a note here, because the scan rows do not move.
      read_today_notes: (args) => {
        const day = String(args.logicalDay);
        type Row = Record<string, unknown> & {
          relPath: string;
          displayTitle?: string;
          frontmatter: Record<string, unknown>;
        };
        // The time of the completion; null after an undo or a cancellation.
        const closedBy = new Map<string, string | null>();
        const cancelled = new Set<string>();
        for (const event of state.events as {
          ts: string;
          kind: string;
          taskId: string;
          payload?: { taskPath?: string };
        }[]) {
          const path = event.payload?.taskPath ?? event.taskId;
          if (event.kind === "task_completed") closedBy.set(path, event.ts);
          if (event.kind === "task_reopened") closedBy.set(path, null);
          if (event.kind === "task_cancelled") {
            closedBy.set(path, null);
            cancelled.add(path);
          } else if (event.kind === "task_completed" || event.kind === "task_reopened") {
            cancelled.delete(path);
          }
        }
        const items: Record<string, unknown> = {};
        const completed: unknown[] = [];
        for (const row of clone(state.taskRows) as Row[]) {
          const logged = closedBy.get(row.relPath);
          const at = logged ?? row.frontmatter.completedAt;
          const done = logged === undefined ? row.frontmatter.status === "done" : logged !== null;
          const gone =
            cancelled.has(row.relPath) ||
            (logged === undefined && row.frontmatter.status === "cancelled");
          const status = done ? "done" : gone ? "cancelled" : "active";
          const note = { ...row, status, earlierPaths: [] };
          const item = { state: done || gone ? "closed" : "open", note };
          items[row.relPath] = item;
          if (row.frontmatter.taskId) items[String(row.frontmatter.taskId)] = item;
          if (done && (row.frontmatter.done === day || logged?.startsWith(day))) {
            completed.push({
              title: String(row.displayTitle ?? row.frontmatter.title ?? row.relPath),
              completedAt: at,
              note,
            });
          }
        }
        // The seeded carryovers have no scan rows of their own.
        for (const entry of state.snapshot.yesterday as { taskId: string; title: string; status: string }[]) {
          if (items[entry.taskId]) continue;
          const done = entry.status === "done";
          const relPath = `tasks/${done ? "archive" : "active"}/${entry.taskId}.md`;
          items[entry.taskId] = {
            state: done ? "closed" : "open",
            note: {
              path: `${injected.workPath}/${relPath}`,
              relPath,
              fileName: `${entry.taskId}.md`,
              revision: `seed-${entry.taskId}`,
              bucket: done ? "archive" : "active",
              sizeBytes: 128,
              updatedAt: null,
              frontmatter: { taskId: entry.taskId, title: entry.title, status: entry.status },
              status: done ? "done" : "active",
              earlierPaths: [],
            },
          };
        }
        return { logicalDay: day, completed, items };
      },
      task_transition: (args) => {
        const request = args.request as {
          taskId: string;
          taskPath: string;
          kind: string;
          date: string;
          nowIso?: string | null;
        };
        state.transitionCounter += 1;
        state.events.push({
          // The day of the fixture: `nowIso` is the real time of the run.
          ts: `${request.date}T12:00:00+09:00`,
          kind: {
            complete: "task_completed",
            reopen: "task_reopened",
            defer: "task_deferred",
            cancel: "task_cancelled",
          }[request.kind],
          taskId: request.taskId,
          payload: { taskPath: request.taskPath },
        });
        // Like the backend: only the completion of a task with a Google link
        // leaves a request in the outbox.
        const task = (
          state.taskRows as { relPath: string; frontmatter: Record<string, string> }[]
        ).find((row) => row.relPath === request.taskPath);
        const googleTaskId = request.kind === "complete"
          ? (task?.frontmatter.googleTaskId ?? task?.frontmatter.google_task_id)
          : null;
        if (googleTaskId) {
          state.outbox.push({
            id: `obx-transition-${state.transitionCounter}`,
            op: request.kind,
            taskPath: request.taskPath,
            googleTaskId,
            googleTaskListId: null,
            status: "ready",
            attempts: 0,
            nextRetryAt: null,
            lastError: null,
            createdAt: request.nowIso ?? "2026-07-21T12:00:00+09:00",
            updatedAt: request.nowIso ?? "2026-07-21T12:00:00+09:00",
          });
        }
        return {
          taskId: request.taskId,
          newTaskHash: `mock-hash-${state.transitionCounter}`,
          bucket: request.kind === "complete" ? "done" : "active",
          syncStatus: googleTaskId ? "syncing" : "local",
        };
      },
      task_trash: (args) => ({ trashedPath: String(args.taskPath ?? "") }),
      // Like the backend: with `ids`, only those requests are sent.
      task_integrations_drain: (args) => {
        const ids = args.ids as string[] | null | undefined;
        const sent = (state.outbox as { id: string; status: string }[]).filter(
          (record) =>
            ["ready", "retryNeeded", "authBlocked"].includes(record.status) &&
            (ids?.includes(record.id) ?? record.status !== "authBlocked"),
        );
        for (const record of sent) record.status = "synced";
        return { drained: sent.length, failed: 0, blocked: 0 };
      },
      task_integrations_retry: () => ({ requeued: 0 }),
      read_task_integrations: () => ({ records: clone(state.outbox), unreadable: [] }),
      today_calendar_commitments: () => clone(state.commitments),
      catalog_scan: () => {
        if (state.catalogScanFailUntilRecovery) {
          throw new Error("mock catalog scan failure");
        }
        return clone(injected.catalogReport);
      },
      catalog_query: (args) => {
        const req = (args.req ?? {}) as { kinds?: string[]; limit?: number };
        const entries = clone(injected.catalogEntries) as Array<Record<string, unknown>>;
        const kinds = Array.isArray(req.kinds) ? req.kinds : null;
        const filtered =
          kinds && kinds.length > 0
            ? entries.filter((entry) => kinds.includes(String(entry.kind)))
            : entries;
        return filtered.slice(0, typeof req.limit === "number" ? req.limit : 50);
      },
      task_calendar_set_sync: (args) => {
        applyMutation({
          type: "setCalendarSync",
          itemRef: args.itemRef as never,
          selected: Boolean(args.selected),
          destination: (args.destination as string | null) ?? null,
        });
        return clone(state.snapshot);
      },
      today_calendar_publish: () => ({
        published: 0,
        failed: 0,
        blocked: false,
        snapshot: clone(state.snapshot),
      }),
      today_build_plan_request: () => ({ prompt: "mock" }),
      today_apply_plan_result: () => clone(state.snapshot),
      scan_task_notes: () => clone(state.taskRows),
      read_task_metadata: (args) => {
        const relPath = String(args.relPath);
        const row = state.taskRows.find(item =>
          (item as { relPath?: string }).relPath === relPath,
        ) as { revision: string; frontmatter: Record<string, unknown> } | undefined;
        if (!row) return null;
        const content = state.documents[relPath]?.content ?? "";
        const body = content.replace(/^---[\s\S]*?---\n/, "");
        return { relPath, revision: row.revision, frontmatter: row.frontmatter, body,
          preview: body, lineCount: content.split("\n").length, charCount: content.length, tags: [] };
      },
      scan_inbox_entries: () => clone(state.inboxEntries),
      list_workspace_projects: () => clone(state.workspaceProjects),
      scan_project_activity: () => ({
        generatedAt: "2026-07-21T03:30:00+09:00",
        rows: clone(state.projectActivity),
        warnings: [],
        elapsedMs: 4,
      }),
      read_document: (args) => {
        const path = String(args.documentPath ?? "");
        const doc = state.documents[path];
        // null = not part of the fixture; the api.ts browser fallback
        // (readMockDocument) takes over for the regular sample documents.
        return doc ? documentPayload(path, doc.content, doc.revision) : null;
      },
      save_document: (args) => {
        const path = String(args.documentPath ?? "");
        const content = String(args.content ?? "");
        if (!state.documents[path]) return null;
        state.documents[path] = { content, revision: `rev-doc-${(state.revisionCounter += 1)}` };
        return documentPayload(path, content, state.documents[path].revision);
      },
    };

    const invokeMap: Record<string, (args: Record<string, unknown>) => unknown> = {};
    for (const [command, handler] of Object.entries(handlers)) {
      invokeMap[command] = (args) => {
        calls.push({ command, args: clone(args ?? {}) });
        return handler(args ?? {});
      };
    }
    // Record EVERY invoked command, registered or not — "command never fired"
    // assertions must be able to fail. Unregistered commands record the call
    // and return null, which invokeE2EOverride treats as "no handler" so the
    // caller's normal browser fallback still runs.
    const recordingMap = new Proxy(invokeMap, {
      get(target, command) {
        if (typeof command !== "string") return undefined;
        if (command in target) return target[command];
        return (args: Record<string, unknown>) => {
          calls.push({ command, args: clone(args ?? {}) });
          return null;
        };
      },
    });
    (
      window as unknown as {
        __MARU_E2E_INVOKE__: Record<string, (args: Record<string, unknown>) => unknown>;
      }
    ).__MARU_E2E_INVOKE__ = recordingMap;

    // Test control handle (rollover driving, state inspection).
    (
      window as unknown as {
        __MARU_TODAY_MOCK__: {
          calls: typeof calls;
          setLogicalDay: (day: string) => void;
          recoverCatalogScan: () => void;
        };
      }
    ).__MARU_TODAY_MOCK__ = {
      calls,
      setLogicalDay: (day: string) => {
        state.previousLogicalDay = state.logicalDay;
        state.logicalDay = day;
      },
      recoverCatalogScan: () => {
        state.catalogScanFailUntilRecovery = false;
      },
    };
  }, seed);
}

/** Read the recorded invoke log from the page. */
export async function readTodayCalls(page: Page): Promise<TodayInvokeCall[]> {
  return page.evaluate(
    () =>
      (
        window as unknown as {
          __MARU_E2E_CALLS__?: Array<{ command: string; args: Record<string, unknown> }>;
        }
      ).__MARU_E2E_CALLS__ ?? [],
  );
}

/** Recorded mutations of one type, in order. */
export function mutationCalls(calls: TodayInvokeCall[], type: string) {
  return calls.filter(
    (call) =>
      call.command === "today_mutate" &&
      (call.args.mutation as { type?: string } | undefined)?.type === type,
  );
}
