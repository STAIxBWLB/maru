// Maru Today — TypeScript twin of the Rust contracts in src-tauri/src/today.rs
// (plus today_store.rs / today_lifecycle.rs / today_outbox.rs / today_notify.rs).
// Field names mirror the serde camelCase wire format exactly — keep stable.

import { invoke } from "@tauri-apps/api/core";
import { invokeE2EOverride } from "./e2eInvoke";
import { IpcError, normalizeIpcError } from "./ipcError";
import { requestsChanged } from "./todaySyncStore";
import type { TaskBucketTargets, TaskNoteRow, TaskStatus } from "./types";

/** Single invoke funnel for every Today command. In a plain browser (dev /
 *  Playwright) commands resolve through per-command e2e fixtures when
 *  registered; without a fixture the raw invoke rejects, preserving the
 *  previous degraded-mode behavior. In the Tauri shell this is a pass-through.
 *  The whole body is normalized so a fixture throw (e2e override, resolved
 *  before invoke) and a real Tauri rejection both surface the same shape to
 *  branch sites — unmigrated commands still reject with raw strings, which
 *  normalizeIpcError passes through unchanged. */
async function todayInvoke<T>(command: string, args: Record<string, unknown>): Promise<T> {
  try {
    const override = await invokeE2EOverride<T>(command, args);
    if (override !== null) return override;
    return await invoke<T>(command, args);
  } catch (err) {
    throw normalizeIpcError(err);
  }
}

/** For a command on a note that can queue a Google request. The request stays
 *  queued when the command stops after it, so every end reads the queue again.
 *  A sync run does not need this: `finishSyncRun` says the same at its end. */
async function queueingInvoke<T>(
  command: string,
  args: Record<string, unknown> & { workPath: string },
): Promise<T> {
  try {
    return await todayInvoke<T>(command, args);
  } finally {
    requestsChanged(args.workPath);
  }
}

export type TodayRoute =
  | "prepare"
  | "execute"
  | "review"
  | "calendar"
  | "capture"
  | "upcoming"
  | "log"
  | "all";

export type TodayStage = "prepare" | "execute" | "review";

export type DayState =
  | "unstarted"
  | "preparing"
  | "planned"
  | "skipped"
  | "executing"
  | "reviewed";

export type PlanLane = "top" | "flexible" | "overflow";

export type PlanItemRef =
  | { kind: "task"; taskId: string }
  | { kind: "capture"; captureId: string };

export interface ProposedBlock {
  startIso: string;
  endIso: string;
}

export type CalendarSyncStatus = "none" | "selected" | "syncing" | "synced" | "error";

export interface CalendarSyncState {
  status: CalendarSyncStatus;
  message?: string | null;
  /** Provider event id returned by a successful publish. */
  eventId?: string | null;
  /** Destination calendar id captured at selection time. */
  destination?: string | null;
}

/** True when Google Calendar may already have the event. Rust refuses to select
 *  such an item until the person has checked there and cleared it. */
export function isCalendarUnconfirmed(sync: CalendarSyncState): boolean {
  return (
    sync.status === "error" && (sync.message?.startsWith(PROVIDER_OUTCOME_UNKNOWN_PREFIX) ?? false)
  );
}

export interface DailyPlanItem {
  itemRef: PlanItemRef;
  lane: PlanLane;
  order: number;
  outcome?: string | null;
  estimateMinutes?: number | null;
  estimateProvisional: boolean;
  pinned: boolean;
  proposedBlock?: ProposedBlock | null;
  calendarSync: CalendarSyncState;
}

export interface DailyPlanV1 {
  logicalDay: string;
  /** Revision of the snapshot the plan was computed against. Enforced on
   *  `setPlan` so a stale AI draft cannot overwrite a newer day state. */
  inputRevision: string;
  top: DailyPlanItem[];
  flexible: DailyPlanItem[];
  overflow: DailyPlanItem[];
  reasons: string[];
  warnings: string[];
}

export type CaptureConfidence = "high" | "medium" | "low";

export interface CaptureCandidate {
  captureId: string;
  provider: string;
  providerItemId?: string | null;
  fingerprint: string;
  confidence: CaptureConfidence;
  category: string;
  title: string;
  summary: string;
  dueDate?: string | null;
  estimateMinutes?: number | null;
  project?: string | null;
  reason?: string | null;
  receivedAt: string;
}

export type CaptureDecision = "addToToday" | "keep" | "edit" | "defer" | "dismiss";

export type PersistedCaptureDecision = "deferred" | "dismissed" | "materialized";

export interface CaptureDecisionRecord {
  decision: PersistedCaptureDecision;
  deferDate?: string | null;
  taskId?: string | null;
  taskPath?: string | null;
}

export interface CaptureMaterializationInput {
  captureId: string;
  title: string;
  summary: string;
  project?: string | null;
  dueDate?: string | null;
  estimateMinutes?: number | null;
}

export interface CalendarCommitment {
  title: string;
  startIso: string;
  endIso: string;
  source: string;
}

export interface CapacitySummary {
  dayStart: string;
  sleepStart: string;
  freeMinutes: number;
  busyMinutes: number;
  /** Effective focus budget: `min(freeMinutes, callerCap)`. */
  focusCapMinutes: number;
  proposedMinutes: number;
  remainingMinutes: number;
  overCapacity: boolean;
  /** True when any planned item fell back to the provisional estimate. */
  provisional: boolean;
}

export interface SourceFreshness {
  source: string;
  lastLoadedAt?: string | null;
  stale: boolean;
}

export type YesterdayResolution = "today" | "flexible" | "defer" | "cancel" | "keepLater";

export interface YesterdayItem {
  taskId: string;
  title: string;
  status: string;
  progress?: number | null;
  resolution?: YesterdayResolution | null;
  deferDate?: string | null;
}

export interface CarryoverRef {
  itemRef: PlanItemRef;
  /** Logical day (YYYY-MM-DD) the item was carried over from. */
  carriedFrom: string;
  /** The path in `itemRef` is where the note was when this day began. */
  pathCurrent?: boolean;
}

export interface TodayNote extends TaskNoteRow {
  status: TaskStatus;
  /** Where the note was before its logged moves. No other note is there now. */
  earlierPaths: string[];
}

export type TodayItemNote =
  | { state: "open" | "closed"; note: TodayNote }
  | { state: "missing" }
  | { state: "uncertain"; reason: "duplicateTaskId" | "logUnreadable" | "moveNotLogged" };

export interface CompletedToday {
  title: string;
  completedAt?: string;
  /** Absent when the completed note is gone, for example to the trash. */
  note?: TodayNote;
}

/** Which note each plan item and completed row means, decided by Rust. */
export interface TodayNotes {
  logicalDay: string;
  completed: CompletedToday[];
  /** By the id in the plan item: a `taskId` or a path. */
  items: Record<string, TodayItemNote>;
  /** The event log could not be read. */
  logError?: string;
}

/** The per-day unit persisted at `<work>/.maru/today/YYYY-MM-DD.json`. */
export interface TodaySnapshot {
  logicalDay: string;
  generatedAt: string;
  /** sha256 hex of the canonical JSON (this field blanked). Bumped on every
   *  mutation; checked by `today_mutate` for optimistic concurrency. */
  revision: string;
  dayState: DayState;
  route: TodayRoute;
  stage?: TodayStage | null;
  timezone: string;
  dayStart: string;
  sleepStart: string;
  brainDump: string;
  plan?: DailyPlanV1 | null;
  yesterday: YesterdayItem[];
  capacity?: CapacitySummary | null;
  carryovers: CarryoverRef[];
  captureDecisions?: Record<string, CaptureDecisionRecord>;
  sources: SourceFreshness[];
  /** True when rollover carried preparation content across a day boundary
   *  before the user confirmed or skipped it. */
  unconfirmedContent: boolean;
  /** Events Google Calendar may already have whose item left the plan. Derived
   *  on every read; absent when there is none. */
  unconfirmedEvents?: UnconfirmedEvent[];
}

/** An event as it was sent to Google Calendar. */
export interface UnconfirmedEvent {
  itemRef: PlanItemRef;
  title: string;
  block: ProposedBlock;
  destination: string;
}

/** Append-only event line in `<work>/.maru/today/events/YYYY-MM.jsonl`. */
export interface TaskEvent {
  ts: string;
  /** Logical day the event belongs to; `ts` is UTC and can differ. */
  day?: string | null;
  kind: string;
  taskId?: string | null;
  payload: unknown;
}

export type TaskSyncStatus = "local" | "syncing" | "synced" | "retryNeeded" | "authBlocked";

export type TaskTransitionKind = "complete" | "reopen" | "cancel" | "defer";

export interface TaskTransitionRequest {
  taskId: string;
  taskPath: string;
  kind: TaskTransitionKind;
  /** sha256 of the task note content the caller based the transition on. */
  expectedTaskHash: string;
  bucketTargets?: TaskBucketTargets;
  deferDate?: string | null;
  /** Logical-day date (YYYY-MM-DD) written to `done` on complete and logged as
   *  the day of the event. Read the events of a day with its `day`. */
  date?: string | null;
  /** RFC3339 timestamp written to `completedAt` and the event `ts`. */
  nowIso?: string | null;
  payload?: unknown;
}

export interface TaskTransitionOutcome {
  taskId: string;
  newTaskHash: string;
  bucket: string;
  syncStatus: TaskSyncStatus;
}

/** Serde-tagged mutation applied by `today_mutate`. The `type` tag is the
 *  wire name the Rust side matches on. */
export type TodayMutation =
  | { type: "setRoute"; route: TodayRoute }
  | { type: "setBrainDump"; brainDump: string }
  | { type: "confirmSetup" }
  | { type: "quickSkip" }
  | {
      type: "applyYesterdayDecision";
      taskId: string;
      resolution: YesterdayResolution;
      deferDate?: string | null;
    }
  | {
      type: "setCaptureDecision";
      captureId: string;
      decision: PersistedCaptureDecision;
      deferDate?: string | null;
    }
  | { type: "setPlan"; plan: DailyPlanV1 }
  | {
      type: "setCalendarSync";
      itemRef: PlanItemRef;
      selected: boolean;
      destination?: string | null;
      /** The person checked Google Calendar and lets the item go. */
      confirmed?: boolean;
    }
  | { type: "undo" };

export interface LogicalDayInfo {
  logicalDay: string;
  previousLogicalDay: string;
  /** True once local time has passed today's day start (the fresh logical
   *  day began this civil morning); false while still in yesterday's tail. */
  isNewDayBoundary: boolean;
}

export interface TodayRolloverOutcome {
  closedDay: string | null;
  newDay: string;
  seeded: number;
}

export interface TodayFinalizeSetupRequest {
  logicalDay: string;
  expectedRevision: string;
  idempotencyKey: string;
  action: "confirm" | "skip";
  plan: DailyPlanV1 | null;
  captures: CaptureMaterializationInput[];
  unresolvedPolicy: "keepLater";
}

export interface MaterializedCapture {
  captureId: string;
  taskId: string;
  taskPath: string;
}

export interface TodayFinalizeSetupOutcome {
  snapshot: TodaySnapshot;
  materialized: MaterializedCapture[];
  replayed: boolean;
}

export function todayFinalizeIdempotencyKey(
  snapshot: Pick<TodaySnapshot, "logicalDay" | "revision">,
  action: TodayFinalizeSetupRequest["action"],
  plan: DailyPlanV1 | null,
  captures: CaptureMaterializationInput[],
): string {
  const captureIds = captures.map((capture) => capture.captureId).sort().join(",");
  const planRefs = plan
    ? [...plan.top, ...plan.flexible, ...plan.overflow]
        .map((item) =>
          item.itemRef.kind === "task"
            ? `task:${item.itemRef.taskId}`
            : `capture:${item.itemRef.captureId}`,
        )
        .join(",")
    : "";
  return [
    "today-finalize-v1",
    snapshot.logicalDay,
    action,
    snapshot.revision,
    planRefs,
    captureIds,
  ].join("|");
}

export interface TaskTrashOutcome {
  trashedPath: string;
}

export type OutboxOp =
  | "complete"
  | "reopen"
  | "delete"
  | "upsert"
  | "calendarUpsert"
  | "calendarDelete";

export type OutboxStatus =
  | "prepared"
  | "ready"
  | "syncing"
  | "synced"
  | "retryNeeded"
  | "authBlocked";

export interface UpsertPayload {
  title: string;
  notes: string;
  due?: string | null;
}

export interface OutboxRecord {
  id: string;
  op: OutboxOp;
  taskPath: string;
  googleTaskId: string;
  googleTaskListId?: string | null;
  /** `upsert` only: the fields sent to Google Tasks. */
  payload?: UpsertPayload | null;
  status: OutboxStatus;
  /** Set when the op came from a web-action receipt (see WebActionSummary). */
  webActionId?: string | null;
  attempts: number;
  nextRetryAt?: string | null;
  lastError?: string | null;
  /** Whether a repair changed the list since the last call, so that `lastError`
   *  is about another list. Absent in records of older versions. */
  listRepaired?: boolean | null;
  createdAt: string;
  updatedAt: string;
  /** Canonical durable-record identity, supplied by Rust for guarded writes. */
  recordRevision?: string | null;
  /** `authBlocked` only: whether the saved error is a sign-in failure. Any
   *  other held request failed for the reason in `lastError`. */
  signInRequired?: boolean | null;
  /** Computed by Rust: Google refused the task list in its last answer. */
  taskListRefused?: boolean | null;
}

// Plan 12 reconciliation markers (today_outbox.rs): an unknown external
// outcome or a provider-succeeded/local-commit-failed record needs external
// verification, not blind requeueing.
const PROVIDER_OUTCOME_UNKNOWN_PREFIX = "provider_outcome_unknown:";
const PROVIDER_LOCAL_COMMIT_FAILED_PREFIX = "provider_succeeded_local_commit_failed:";

/** Mirrors `insert_unconfirmed` in today_outbox/send_gate.rs: only an insert
 *  can leave an item behind whose ID the person has to write into the note.
 *  A record being sent carries this mark too, in case the app stops then. */
export function isInsertUnconfirmed(record: OutboxRecord): boolean {
  return (
    (record.op === "upsert" || record.op === "calendarUpsert") &&
    !record.googleTaskId.trim() &&
    isExternalReconciliation(record)
  );
}

export function isExternalReconciliation(record: OutboxRecord): boolean {
  const error = record.lastError ?? "";
  return (
    record.status !== "syncing" &&
    (error.startsWith(PROVIDER_OUTCOME_UNKNOWN_PREFIX) ||
      error.startsWith(PROVIDER_LOCAL_COMMIT_FAILED_PREFIX))
  );
}

export type WebActionOperation = "upsert" | "complete";

export type WebActionState = "pending" | "applied" | "skipped" | "stale" | "invalid";

/** One `maru.web-task-action.v1` receipt committed by the Maru web app. */
export interface WebActionSummary {
  receiptPath: string;
  id: string;
  operation: WebActionOperation | null;
  taskPath: string;
  requestedAt: string;
  requestedBy: string;
  state: WebActionState;
  reason?: string | null;
}

export interface TopImportOutcome {
  /** Number of Top entries the snapshot holds, when a change landed. */
  imported: number;
  changed: boolean;
  /** Resolvable journal entries the lane had no room for. */
  truncated: number;
  reason?: string | null;
}

export interface WebActionsOutcome {
  applied: number;
  skipped: number;
  stale: number;
  invalid: number;
  items: WebActionSummary[];
  /** Requests of the accepted actions that have not been sent, for the drain
   *  that follows. */
  outboxIds: string[];
  /** Why `outboxIds` may miss some of them. The actions are applied. */
  listProblem?: string | null;
}

/** Result of the narrow local-only repair for one blocked web task upsert. */
export interface WebActionLinkageRepairOutcome {
  changed: boolean;
}

/** A new item Google refused for good. Its request is gone; `reason` is the
 *  answer. */
export interface RefusedInsert {
  relPath: string;
  reason: string;
}

/** A request that a run chose and did not finish. */
export interface UnfinishedRequest {
  id: string;
  relPath: string;
  /** `held`: Maru did not send it, or it was sent and Maru could not save the
   *  answer or does not know it; `reason` says which. `failed`: the send did not
   *  succeed.
   *  `notSent`: the run did not get to it. */
  state: "held" | "failed" | "notSent";
  reason: string;
  signInRequired: boolean;
  /** Another sync had the request, so its row says more about it than this. */
  otherSync?: boolean;
  /** The row as the run left it, if it could be read. The run's own later writes
   *  carry its start time. */
  updatedAt?: string;
  attempts?: number;
}

export interface DrainOutcome {
  /** Why the run could not use the send lock. The reason of each request that it
   *  held for that contains this text. */
  lockProblem?: string;
  drained: number;
  failed: number;
  blocked: number;
  signInRequired?: boolean;
  refused?: RefusedInsert[];
  /** One entry per request that the run did not finish. */
  unfinished?: UnfinishedRequest[];
  /** The error that stopped the run. */
  error?: string;
}

export interface RetryOutcome {
  requeued: number;
}

export interface TodayNotifyOutcome {
  sent: boolean;
  permission: string;
}

export interface CalendarPublishOutcome {
  published: number;
  failed: number;
  /** True when a held gws failure stopped the run; remaining `selected`
   *  items are untouched so the user can fix the cause and republish. */
  blocked: boolean;
  signInRequired?: boolean;
  /** First line of the failure that stopped the run. */
  blockedError?: string | null;
  snapshot: TodaySnapshot;
}

export type CalendarSyncAction =
  | "insert"
  | "patch"
  | "delete"
  | "adopt"
  | "skipForeign"
  | "pending"
  | "refused"
  | "held"
  | "failed";

export interface CalendarSyncChange {
  relPath: string;
  action: CalendarSyncAction;
  eventId?: string | null;
  /** Why the note or request waits, or what Google answered. */
  reason?: string | null;
}

/** One `calendar_sync_run` (issue #316): timed notes reconciled one-way to
 *  the configured calendar. Planned ops are enqueued into the Google outbox
 *  and drained in the same run, which sends calendar requests only: a task
 *  request leaves when the person chooses it in Sync status (#782). */
export interface CalendarSyncOutcome {
  destination: string;
  dryRun: boolean;
  scanned: number;
  inserts: number;
  patches: number;
  deletes: number;
  adopted: number;
  unchanged: number;
  skippedForeign: number;
  pending: number;
  drained: number;
  failed: number;
  blocked: number;
  signInRequired?: boolean;
  /** Events whose result nobody knows, included in `blocked`. */
  unconfirmed?: number;
  /** What Google confirmed; `inserts`, `patches` and `deletes` are the plan. */
  sent: { inserts: number; patches: number; deletes: number };
  changes: CalendarSyncChange[];
}

// --- Commands --------------------------------------------------------------

export async function todayLogicalDay(
  workPath: string,
  nowIso: string,
  timezone: string,
  dayStart: string,
): Promise<LogicalDayInfo> {
  return todayInvoke<LogicalDayInfo>("today_logical_day", { workPath, nowIso, timezone, dayStart });
}

export async function todayOpen(
  workPath: string,
  nowIso: string,
  timezone: string,
  dayStart: string,
  sleepStart: string,
): Promise<TodaySnapshot> {
  return todayInvoke<TodaySnapshot>("today_open", { workPath, nowIso, timezone, dayStart, sleepStart });
}

export async function todayMutate(
  workPath: string,
  logicalDay: string,
  expectedRevision: string,
  mutation: TodayMutation,
): Promise<TodaySnapshot> {
  return todayInvoke<TodaySnapshot>("today_mutate", {
    workPath,
    logicalDay,
    expectedRevision,
    mutation,
  });
}

export async function todayFinalizeSetup(
  workPath: string,
  request: TodayFinalizeSetupRequest,
): Promise<TodayFinalizeSetupOutcome> {
  return todayInvoke<TodayFinalizeSetupOutcome>("today_finalize_setup", {
    workPath,
    request,
  });
}

export async function todayRollover(
  workPath: string,
  nowIso: string,
  timezone: string,
  dayStart: string,
  sleepStart: string,
): Promise<TodayRolloverOutcome> {
  return todayInvoke<TodayRolloverOutcome>("today_rollover", {
    workPath,
    nowIso,
    timezone,
    dayStart,
    sleepStart,
  });
}

export async function readTaskEvents(
  workPath: string,
  month?: string | null,
  day?: string | null,
): Promise<TaskEvent[]> {
  return todayInvoke<TaskEvent[]>("read_task_events", {
    workPath,
    month: month ?? null,
    day: day ?? null,
  });
}

/** The note of each plan item and the tasks completed on `logicalDay`. */
export async function readTodayNotes(workPath: string, logicalDay: string): Promise<TodayNotes> {
  return todayInvoke<TodayNotes>("read_today_notes", { workPath, logicalDay });
}

export async function taskTransition(
  workPath: string,
  request: TaskTransitionRequest,
): Promise<TaskTransitionOutcome> {
  return queueingInvoke<TaskTransitionOutcome>("task_transition", { workPath, request });
}

export async function taskTrash(
  workPath: string,
  taskPath: string,
  expectedTaskHash: string,
  remoteDelete?: boolean | null,
): Promise<TaskTrashOutcome> {
  return queueingInvoke<TaskTrashOutcome>("task_trash", {
    workPath,
    taskPath,
    expectedTaskHash,
    remoteDelete: remoteDelete ?? null,
  });
}

/** Sends waiting requests to Google. `ids` limits the run to those requests,
 *  and an empty list sends nothing; without `ids`, every due request goes. */
export async function taskIntegrationsDrain(
  workPath: string,
  nowIso: string,
  gwsPath?: string | null,
  ids?: string[] | null,
): Promise<DrainOutcome> {
  return todayInvoke<DrainOutcome>("task_integrations_drain", {
    workPath,
    nowIso,
    gwsPath: gwsPath ?? null,
    ids: ids ?? null,
  });
}

export async function taskIntegrationsRetry(
  workPath: string,
  ids: string[] | null,
  nowIso: string,
): Promise<RetryOutcome> {
  return todayInvoke<RetryOutcome>("task_integrations_retry", { workPath, ids: ids ?? null, nowIso });
}

/** The stored requests, the outbox files that Maru cannot read, and why it cannot
 *  tell if a request that is marked as syncing is still being sent. */
export interface OutboxListing {
  records: OutboxRecord[];
  unreadable: { file: string; reason: string }[];
  unchecked?: string;
}

export async function readTaskIntegrations(workPath: string): Promise<OutboxListing> {
  return todayInvoke<OutboxListing>("read_task_integrations", { workPath });
}

export async function webActionsScan(workPath: string): Promise<WebActionSummary[]> {
  return todayInvoke<WebActionSummary[]>("web_actions_scan", { workPath });
}

/**
 * Applies pending web-action receipts. Explicit and local-only: it never
 * stages, commits, or pushes — the pending -> applied move rides the user's
 * normal Git Sync cadence.
 */
export async function webActionsApply(
  workPath: string,
  nowIso: string,
  defaultTaskListId?: string | null,
): Promise<WebActionsOutcome> {
  return todayInvoke<WebActionsOutcome>("web_actions_apply", {
    workPath,
    nowIso,
    defaultTaskListId: defaultTaskListId ?? null,
  });
}

/**
 * Changes only the task-list linkage for one guarded, web-originated blocked
 * upsert. It never calls Google, drains the outbox, commits, or moves a
 * receipt; the request waits until the person sends it with Retry or Refresh all.
 */
export async function webActionRepairTaskListLinkage(
  workPath: string,
  record: Pick<
    OutboxRecord,
    "id" | "updatedAt" | "webActionId" | "taskPath" | "recordRevision"
  >,
  defaultTaskListId: string,
): Promise<WebActionLinkageRepairOutcome> {
  return todayInvoke<WebActionLinkageRepairOutcome>("web_action_repair_task_list_linkage", {
    workPath,
    recordId: record.id,
    expectedRecordRevision: record.recordRevision ?? "",
    expectedUpdatedAt: record.updatedAt,
    expectedWebActionId: record.webActionId ?? "",
    expectedTaskPath: record.taskPath,
    defaultTaskListId,
  });
}

/**
 * Reconciles a web-rewritten `## Top` lane in `tasks/daily/<day>.md` back into
 * the local day snapshot. Declines on a revision conflict rather than
 * clobbering a plan Maru changed in the meantime. `dryRun` reports whether an
 * import would change anything without touching the snapshot.
 */
export async function webActionsImportTop(
  workPath: string,
  logicalDay: string,
  dryRun?: boolean,
  topLaneSize?: number,
): Promise<TopImportOutcome> {
  return todayInvoke<TopImportOutcome>("web_actions_import_top", {
    workPath,
    logicalDay,
    dryRun: dryRun ?? null,
    topLaneSize: topLaneSize ?? null,
  });
}

export async function todayNotifyNewDay(
  workPath: string,
  logicalDay: string,
  title?: string | null,
  body?: string | null,
): Promise<TodayNotifyOutcome> {
  return todayInvoke<TodayNotifyOutcome>("today_notify_new_day", {
    workPath,
    logicalDay,
    title: title ?? null,
    body: body ?? null,
  });
}

/** Busy intervals for one logical day from local calendar notes, clipped to
 *  the day window. `calendars` empty = all discovered notes; otherwise only
 *  notes whose `calendarId` (or `local`) is listed. */
export async function todayCalendarCommitments(
  workPath: string,
  logicalDay: string,
  timezone: string,
  dayStart: string,
  sleepStart: string,
  calendars: string[],
): Promise<CalendarCommitment[]> {
  return todayInvoke<CalendarCommitment[]>("today_calendar_commitments", {
    workPath,
    logicalDay,
    timezone,
    dayStart,
    sleepStart,
    calendars,
  });
}

/** Toggle ONE plan item's calendarSync between `none` and `selected`
 *  (explicit per-block opt-in). Never publishes. */
export async function taskCalendarSetSync(
  workPath: string,
  logicalDay: string,
  expectedRevision: string,
  itemRef: PlanItemRef,
  selected: boolean,
  destination?: string | null,
): Promise<TodaySnapshot> {
  return todayInvoke<TodaySnapshot>("task_calendar_set_sync", {
    workPath,
    logicalDay,
    expectedRevision,
    itemRef,
    selected,
    destination: destination ?? null,
  });
}

/** Publish every `selected` plan item with a proposedBlock to the destination
 *  calendar. Explicit policy: `none` items are never published. */
export async function todayCalendarPublish(
  workPath: string,
  logicalDay: string,
  expectedRevision: string,
  destination?: string | null,
  gwsPath?: string | null,
  nowIso?: string,
): Promise<CalendarPublishOutcome> {
  return todayInvoke<CalendarPublishOutcome>("today_calendar_publish", {
    workPath,
    logicalDay,
    expectedRevision,
    destination: destination ?? null,
    gwsPath: gwsPath ?? null,
    nowIso: nowIso ?? new Date().toISOString(),
  });
}

/** Reconcile every timed note under tasks/ and calendar/ with the destination
 *  calendar (config default unless `destination` names a config key or id),
 *  then drain the outbox. Same entry point as the daily `maru calendar-sync`
 *  job. `dryRun` only reports the plan. */
export async function calendarSyncRun(
  workPath: string,
  destination?: string | null,
  gwsPath?: string | null,
  dryRun = false,
  nowIso?: string,
): Promise<CalendarSyncOutcome> {
  return todayInvoke<CalendarSyncOutcome>("calendar_sync_run", {
    workPath,
    destination: destination ?? null,
    gwsPath: gwsPath ?? null,
    nowIso: nowIso ?? new Date().toISOString(),
    dryRun,
  });
}

/** Request payload built by `today_build_plan_request` (Rust side owns the
 *  prompt/request assembly for the `maru_today_plan_v1` AI run). The shape is
 *  still stabilizing on the Rust side; keep this open-ended on purpose. */
export interface TodayPlanRequest {
  prompt?: string | null;
  [key: string]: unknown;
}

/** Ask Rust to assemble the plan-request payload (prompt + context) for one
 *  logical day. The result is handed to the AI runtime; the raw AI output then
 *  goes back through `todayApplyPlanResult`. */
export async function todayBuildPlanRequest(
  workPath: string,
  logicalDay: string,
): Promise<TodayPlanRequest> {
  return todayInvoke<TodayPlanRequest>("today_build_plan_request", { workPath, logicalDay });
}

/** Hand raw AI output for `maru_today_plan_v1` back to Rust for validation
 *  and application. `expectedRevision` is the snapshot revision the run
 *  started from (stale drafts are rejected), `validRefs` the item refs the
 *  plan may reference, `sleepStart` the day-window end used for sleep-boundary
 *  checks on proposed blocks. */
export async function todayApplyPlanResult(
  workPath: string,
  logicalDay: string,
  expectedRevision: string,
  outputJson: string,
  validRefs: PlanItemRef[],
  sleepStart: string,
): Promise<TodaySnapshot> {
  return todayInvoke<TodaySnapshot>("today_apply_plan_result", {
    workPath,
    logicalDay,
    expectedRevision,
    outputJson,
    validRefs,
    sleepStart,
  });
}

// --- Pure helpers ----------------------------------------------------------

/** sha256 hex of `text` — used for expected task hashes and content
 *  fingerprints (matches the Rust side's canonical-content hashing). */
export async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** Optimistic-concurrency conflict from `today_mutate` (stale revision). */
export function isTodayConflict(err: unknown): boolean {
  return err instanceof IpcError && err.code === "today_conflict";
}

/** Marker from today_calendar/inserts.rs. */
const INSERTS_UNREADABLE = "today_inserts_unreadable:";

/** The text for the person when the day's list of sent events cannot be read:
 *  it names the file and what to do with it. */
export function insertsUnreadable(err: unknown): string | null {
  return String(err).split(INSERTS_UNREADABLE)[1]?.trim() ?? null;
}

/** Optimistic-concurrency conflict from `task_transition` / `task_trash`
 *  (stale expected task hash). */
export function isTaskConflict(err: unknown): boolean {
  return err instanceof IpcError && err.code === "task_conflict";
}

/** `task_transition` refused a completion, a cancellation or a deferral of a
 *  closed note, or an undo of a note that is not closed. Nothing was written. */
export function isTaskStateConflict(err: unknown): boolean {
  return err instanceof IpcError && err.code === "task_state_conflict";
}

/** `task_transition` refused to complete a note whose completion from the web
 *  waits for Apply web changes. Nothing was written. */
export function isTaskWebChangeWaiting(err: unknown): boolean {
  return err instanceof IpcError && err.code === "task_web_change_waiting";
}

/** `task_transition` refused to complete a note because a change from the web
 *  that may belong to it cannot be read. Nothing was written. */
export function isTaskWebChangeUnreadable(err: unknown): boolean {
  return err instanceof IpcError && err.code === "task_web_change_unreadable";
}
