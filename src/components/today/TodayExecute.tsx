// Maru Today — Execute stage. Real working view of the confirmed plan:
// Top 3 with complete/pin/open actions, the flexible queue, the fixed-event
// agenda strip, and the always-visible Done Today list with undo (reopen).
// Completions are explicit user actions through `task_transition` with
// expected-hash optimistic concurrency; local completion shows immediately
// and is never rolled back. Sync badges reconcile against the integration
// outbox so states survive reloads.

import { format } from "date-fns";
import {
  ArrowUpToLine,
  CalendarPlus,
  Check,
  Clock,
  Loader2,
  Pin,
  PinOff,
  TriangleAlert,
  Undo2,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import type { TaskEntry, TaskSyncStatus } from "../../lib/tasks";
import type {
  DailyPlanItem,
  OutboxRecord,
  TaskEvent,
  TaskTransitionKind,
  TodayRoute,
} from "../../lib/today";
import {
  isExternalReconciliation,
  isCalendarUnconfirmed,
  isTaskConflict,
  isTaskStateConflict,
  readTaskEvents,
  readTaskIntegrations,
  taskTransition,
} from "../../lib/today";
import { planItemRefKey } from "../../lib/todayPlan";
import { requestsChanged, useSyncState } from "../../lib/todaySyncStore";
import { TaskSheet } from "./TaskSheet";
import { TodayStageScaffold } from "./TodayStageScaffold";
import { TodaySyncStatus } from "./TodaySyncStatus";
import { useToday } from "./todayContext";
import {
  humanizeTaskIdentifier,
  resolveRefTitle,
  taskKeyOf,
} from "./todayPrepareUtils";
import { useTodayTasks } from "./useTodayTasks";
import { TodayUnconfirmedEvents } from "./TodayUnconfirmedEvents";
import { useTodayCalendarSync } from "./useTodayCalendarSync";

interface TodayExecuteProps {
  onNavigate: (route: TodayRoute) => void;
}

/** One row in the Done Today list (optimistic, event-sourced, or scan-based). */
interface DoneRow {
  taskId: string;
  /** The key of its completion event: the taskId, or the path before the move. */
  eventKey: string;
  title: string;
  completedAt: string | null;
  /** Current note path (null when the task vanished from the scan). */
  relPath: string | null;
  syncStatus: RowSyncStatus | null;
}

/** A plan names a note by its taskId or by its path, whatever the event used. */
const isRowOf = (row: DoneRow, key: string) => row.taskId === key || row.eventKey === key;

/** The note of a completion: at the path its move ended at, else by its key.
 *  Never an open note, because a new one can have the path from before the move. */
const doneNoteOf = (tasks: TaskEntry[], key: string, relPath?: string | null) => {
  const done = tasks.filter((task) => task.done);
  return (
    done.find((task) => task.relPath === relPath) ?? done.find((task) => taskKeyOf(task) === key)
  );
};

/** Row badge vocabulary: a request waits until it is sent, and a held one also
 *  says why it is held. */
type RowSyncStatus = TaskSyncStatus | "waiting" | "requestFailed" | "verifyExternal";

/** Outbox status folded into the row-level sync badge vocabulary. */
function outboxToSyncStatus(record: OutboxRecord): RowSyncStatus {
  switch (record.status) {
    case "synced":
      return "synced";
    case "retryNeeded":
      return "retryNeeded";
    case "authBlocked":
      if (isExternalReconciliation(record)) return "verifyExternal";
      return record.signInRequired === false ? "requestFailed" : "authBlocked";
    case "syncing":
      return "syncing";
    default:
      return "waiting";
  }
}

export function TodayExecute({ onNavigate }: TodayExecuteProps) {
  const { t } = useTranslation();
  const { workPath, snapshot, mutate, reload, settings, refreshEpoch } = useToday();
  const topLaneSize = settings.topLaneSize;
  const { tasks, refresh } = useTodayTasks();
  const {
    notice: calendarNotice,
    blockedError,
    clearUnconfirmed,
    publishing,
    publishSelected,
    retryItem: retryCalendarItem,
    setSelected: setCalendarSelected,
  } = useTodayCalendarSync();

  const [events, setEvents] = useState<TaskEvent[]>([]);
  const [outbox, setOutbox] = useState<OutboxRecord[]>([]);
  /** Optimistic completions/reopens keyed by the plan ref task id. */
  const [optimistic, setOptimistic] = useState<Record<string, DoneRow | null>>({});
  const [taskNotice, setTaskNotice] = useState<
    "conflict" | "alreadyDone" | "notDone" | "error" | null
  >(null);
  const [sheetTaskId, setSheetTaskId] = useState<string | null>(null);

  const logicalDay = snapshot?.logicalDay ?? "";
  const { changes } = useSyncState(workPath);

  useEffect(() => {
    if (!workPath || !logicalDay) return;
    let cancelled = false;
    readTaskEvents(workPath, null, logicalDay)
      .then((rows) => {
        if (!cancelled) setEvents(rows);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
    // "Apply web changes" completes tasks too: read with the notes again.
  }, [workPath, logicalDay, refreshEpoch, changes]);

  // Together with Sync status below, which also says why a read failed. Opening
  // the day settles the requests that an earlier run left open, so not before it.
  useEffect(() => {
    if (!workPath || !logicalDay) return;
    let cancelled = false;
    readTaskIntegrations(workPath)
      .then(({ records }) => {
        if (!cancelled) setOutbox(records);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [workPath, logicalDay, refreshEpoch, changes]);

  const steps = useMemo(
    () => [
      { id: "prepare", label: t("today.nav.prepare") },
      { id: "execute", label: t("today.nav.execute") },
      { id: "review", label: t("today.nav.review") },
    ],
    [t],
  );

  const plan = snapshot?.plan ?? null;
  const top = useMemo(() => [...(plan?.top ?? [])].sort((a, b) => a.order - b.order), [plan]);
  const flexible = useMemo(
    () => [...(plan?.flexible ?? [])].sort((a, b) => a.order - b.order),
    [plan],
  );
  const fixedItems = useMemo(
    () =>
      [...(plan?.top ?? []), ...(plan?.flexible ?? []), ...(plan?.overflow ?? [])]
        .filter((item) => item.proposedBlock)
        .sort((a, b) =>
          (a.proposedBlock?.startIso ?? "").localeCompare(b.proposedBlock?.startIso ?? ""),
        ),
    [plan],
  );

  /** The status of the task request of a note: the latest one that is not sent,
   *  else the latest. A calendar request says nothing about the completion. A
   *  completion moves the note, and its request names the old path until it is
   *  sent, so the Google ID counts too. */
  const syncStatusFor = useCallback(
    (row: DoneRow): RowSyncStatus | null => {
      const googleTaskId = doneNoteOf(tasks, row.taskId, row.relPath)?.googleTaskId;
      let latest: OutboxRecord | undefined;
      for (const record of outbox) {
        if (record.op === "calendarUpsert" || record.op === "calendarDelete") continue;
        if (
          record.taskPath !== row.relPath &&
          !(googleTaskId && record.googleTaskId === googleTaskId)
        ) {
          continue;
        }
        const sent = record.status === "synced";
        const latestSent = latest?.status === "synced";
        if (!latest || (sent === latestSent ? latest.updatedAt <= record.updatedAt : latestSent)) {
          latest = record;
        }
      }
      return latest ? outboxToSyncStatus(latest) : row.syncStatus;
    },
    [outbox, tasks],
  );

  const doneRows = useMemo<DoneRow[]>(() => {
    const rows = new Map<string, DoneRow>();
    // Event fold: completed adds, reopened removes (same-day undo).
    for (const event of events) {
      if (!event.taskId) continue;
      if (event.kind === "task_completed") {
        const payload = (event.payload ?? {}) as {
          taskPath?: string;
          displayTitle?: string;
        };
        const entry = doneNoteOf(tasks, event.taskId, payload.taskPath);
        const taskId = entry?.taskId ?? event.taskId;
        rows.set(taskId, {
          taskId,
          eventKey: event.taskId,
          title:
            entry?.title ||
            payload.displayTitle ||
            tasks.find((task) => taskKeyOf(task) === event.taskId)?.title ||
            humanizeTaskIdentifier(
              payload.taskPath ?? event.taskId,
              t("today.task.untitled"),
            ),
          completedAt: event.ts,
          relPath: entry?.relPath ?? payload.taskPath ?? null,
          syncStatus: null,
        });
      } else if (event.kind === "task_reopened") {
        // An undo of a row that had no event yet names the note by its path.
        for (const [key, row] of rows) {
          if (isRowOf(row, event.taskId) || row.relPath === event.taskId) rows.delete(key);
        }
      }
    }
    // Scan-based completions (done === today) the event log may predate.
    for (const entry of tasks) {
      if (entry.done !== logicalDay) continue;
      const taskId = taskKeyOf(entry);
      // A note without a taskId has a new key after its move, not a second row.
      if (rows.has(taskId) || [...rows.values()].some((row) => row.relPath === entry.relPath)) {
        continue;
      }
      rows.set(taskId, {
        taskId,
        eventKey: taskId,
        title: entry.title,
        completedAt: entry.completedAt ?? null,
        relPath: entry.relPath,
        syncStatus: entry.syncStatus ?? null,
      });
    }
    // Optimistic overrides (null = optimistically reopened).
    for (const [taskId, row] of Object.entries(optimistic)) {
      const shown = [...rows].find(([, other]) => isRowOf(other, taskId));
      if (row === null) {
        if (shown) rows.delete(shown[0]);
        // The event names the note where it is now.
      } else if (!shown) rows.set(taskId, row);
    }
    return [...rows.values()].map((row) => ({
      ...row,
      syncStatus: syncStatusFor(row),
    }));
  }, [events, tasks, logicalDay, optimistic, syncStatusFor, t]);

  const doneIds = useMemo(
    () => new Set(doneRows.flatMap((row) => [row.taskId, row.eventKey])),
    [doneRows],
  );

  const runTransition = async (entry: TaskEntry, kind: TaskTransitionKind, refTaskId: string) => {
    if (!workPath || !snapshot) return;
    const nowIso = new Date().toISOString();
    try {
      await taskTransition(workPath, {
        // An undo takes back the completion that was written under its key.
        taskId: kind === "reopen" ? refTaskId : (entry.taskId ?? refTaskId),
        taskPath: entry.relPath,
        kind,
        expectedTaskHash: entry.revision,
        bucketTargets: entry.bucketTargets,
        date: snapshot.logicalDay,
        nowIso,
        payload: { displayTitle: entry.title },
      });
      setTaskNotice(null);
      if (kind === "complete") {
        // Optimistic: local completion shows immediately, never rolls back.
        setOptimistic((prev) => ({
          ...prev,
          [refTaskId]: {
            taskId: refTaskId,
            eventKey: refTaskId,
            title: entry.title,
            completedAt: nowIso,
            relPath: entry.relPath,
            // The queue, read again after the command, says what its request does.
            syncStatus: null,
          },
        }));
      } else {
        setOptimistic((prev) => ({ ...prev, [refTaskId]: null }));
      }
    } catch (err) {
      if (isTaskConflict(err)) {
        setTaskNotice("conflict");
        void reload();
      } else if (isTaskStateConflict(err)) {
        setTaskNotice(kind === "complete" ? "alreadyDone" : "notDone");
      } else {
        setTaskNotice("error");
      }
    }
    // A command that stopped can have changed the note before it did.
    void refresh();
    readTaskEvents(workPath, null, snapshot.logicalDay)
      .then(setEvents)
      .catch(() => {});
  };

  const completeItem = (item: DailyPlanItem) => {
    const ref = item.itemRef;
    if (ref.kind !== "task") return;
    const entry = tasks.find((task) => taskKeyOf(task) === ref.taskId);
    if (entry) void runTransition(entry, "complete", ref.taskId);
  };

  const reopenRow = (row: DoneRow) => {
    const entry = doneNoteOf(tasks, row.taskId, row.relPath);
    if (entry) void runTransition(entry, "reopen", row.eventKey);
  };

  const togglePin = (item: DailyPlanItem) => {
    if (!plan) return;
    const flip = (items: DailyPlanItem[]) =>
      items.map((entry) =>
        planItemRefKey(entry.itemRef) === planItemRefKey(item.itemRef)
          ? { ...entry, pinned: !entry.pinned }
          : entry,
      );
    void mutate({
      type: "setPlan",
      plan: { ...plan, top: flip(plan.top), flexible: flip(plan.flexible) },
    });
  };

  const promote = (item: DailyPlanItem) => {
    if (!plan || top.length >= topLaneSize) return;
    const nextTop = [...top, { ...item, lane: "top" as const, order: top.length }];
    const nextFlexible = plan.flexible
      .filter((entry) => planItemRefKey(entry.itemRef) !== planItemRefKey(item.itemRef))
      .map((entry, index) => ({ ...entry, order: index }));
    void mutate({ type: "setPlan", plan: { ...plan, top: nextTop, flexible: nextFlexible } });
  };

  const openSheet = (item: DailyPlanItem) => {
    if (item.itemRef.kind === "task") setSheetTaskId(item.itemRef.taskId);
  };

  const renderCalendarControl = (item: DailyPlanItem) => {
    const sync = item.calendarSync;
    switch (sync.status) {
      case "selected":
        return (
          <>
            <span className="today-sync-badge">{t("today.calendar.selected")}</span>
            <button
              type="button"
              className="today-panel-link"
              disabled={publishing}
              onClick={() => void publishSelected()}
            >
              {t("today.calendar.publishNow")}
            </button>
          </>
        );
      case "syncing":
        return (
          <span className="today-sync-badge">
            <Loader2 size={12} strokeWidth={1.9} className="today-spin" aria-hidden="true" />
            {t("today.execute.sync.syncing")}
          </span>
        );
      case "synced":
        return (
          <span className="today-sync-badge">
            <Check size={12} strokeWidth={2.2} aria-hidden="true" />
            {t("today.calendar.synced")}
          </span>
        );
      case "error": {
        const unconfirmed = isCalendarUnconfirmed(sync);
        return (
          <>
            <span
              className="today-sync-badge warn"
              title={sync.message ?? undefined}
            >
              <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
              {t(unconfirmed ? "today.calendar.status.unconfirmed" : "today.calendar.error")}
            </span>
            <button
              type="button"
              className="today-panel-link"
              disabled={publishing}
              onClick={() =>
                void (unconfirmed ? clearUnconfirmed(item.itemRef) : retryCalendarItem(item))
              }
            >
              {t(unconfirmed ? "today.calendar.clearUnconfirmed" : "today.calendar.retry")}
            </button>
            {unconfirmed ? null : (
              <button
                type="button"
                className="today-panel-link"
                disabled={publishing}
                onClick={() => void setCalendarSelected(item, false)}
              >
                {t("today.calendar.remove")}
              </button>
            )}
          </>
        );
      }
      default:
        return (
          <button
            type="button"
            className="today-panel-link today-calendar-add"
            onClick={() => void setCalendarSelected(item, true)}
          >
            <CalendarPlus size={12} strokeWidth={1.9} aria-hidden="true" />
            {t("today.calendar.add")}
          </button>
        );
    }
  };

  const sheetEntry = sheetTaskId
    ? (tasks.find((task) => taskKeyOf(task) === sheetTaskId) ?? null)
    : null;

  /** Rows open the sheet on click; mirror that for keyboard users. */
  const handleRowKeyDown = (event: React.KeyboardEvent, item: DailyPlanItem) => {
    if (event.target !== event.currentTarget) return; // inner buttons handle themselves
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      openSheet(item);
    }
  };

  const renderPlanRow = (item: DailyPlanItem, rank: number | null) => {
    const ref = item.itemRef;
    const isTask = ref.kind === "task";
    const refId = isTask ? ref.taskId : null;
    const done = refId !== null && doneIds.has(refId);
    const doneRow = refId !== null ? doneRows.find((row) => isRowOf(row, refId)) : undefined;
    return (
      <li
        key={planItemRefKey(item.itemRef)}
        className={done ? "today-exec-row done" : "today-exec-row"}
        tabIndex={0}
        onClick={() => openSheet(item)}
        onKeyDown={(event) => handleRowKeyDown(event, item)}
      >
        {rank !== null ? <span className="today-exec-rank">{rank}</span> : null}
        <span className="today-exec-title">
          {item.outcome ||
            resolveRefTitle(item.itemRef, tasks, [], t("today.task.untitled"))}
          {item.outcome ? (
            <span className="today-exec-subtitle">
              {resolveRefTitle(item.itemRef, tasks, [], t("today.task.untitled"))}
            </span>
          ) : null}
        </span>
        {item.estimateMinutes ? (
          <span className="today-exec-estimate">
            {t("today.execute.estimate", { minutes: item.estimateMinutes })}
            {item.estimateProvisional ? (
              <span className="today-exec-provisional">{t("today.execute.provisional")}</span>
            ) : null}
          </span>
        ) : null}
        {doneRow ? <SyncBadge status={doneRow.syncStatus} /> : null}
        <span className="today-exec-actions" onClick={(event) => event.stopPropagation()}>
          {isTask && !done ? (
            <button
              type="button"
              className="today-icon-button today-icon-button-sm today-exec-complete"
              aria-label={t("today.execute.complete")}
              title={t("today.execute.complete")}
              onClick={() => completeItem(item)}
            >
              <Check size={14} strokeWidth={2.2} aria-hidden="true" />
            </button>
          ) : null}
          <button
            type="button"
            className="today-icon-button today-icon-button-sm"
            aria-label={item.pinned ? t("today.execute.unpin") : t("today.execute.pin")}
            title={item.pinned ? t("today.execute.unpin") : t("today.execute.pin")}
            aria-pressed={item.pinned}
            onClick={() => togglePin(item)}
          >
            {item.pinned ? (
              <PinOff size={14} strokeWidth={1.9} aria-hidden="true" />
            ) : (
              <Pin size={14} strokeWidth={1.9} aria-hidden="true" />
            )}
          </button>
        </span>
      </li>
    );
  };

  return (
    <TodayStageScaffold
      steps={steps}
      activeStepId="execute"
      onSelectStep={(id) => onNavigate(id as TodayRoute)}
    >
      <div className="today-content">
        {taskNotice ? (
          <p className="today-notice" role="alert">
            <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
            {t(`today.execute.${taskNotice}`)}
          </p>
        ) : null}
        {calendarNotice ? (
          <p className="today-notice" role="alert">
            <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
            {calendarNotice === "conflict"
              ? t("today.execute.conflict")
              : calendarNotice === "calendarBlocked"
                ? t("today.calendar.blocked")
                : calendarNotice === "publishStopped"
                  ? t("today.calendar.publishStopped", { error: blockedError ?? "gws" })
                  : t("today.execute.error")}
          </p>
        ) : null}
        <TodayUnconfirmedEvents disabled={publishing} />
        <div className="today-grid today-grid-execute">
          <section className="today-panel today-panel-top3">
            <header className="today-panel-header">
              <h3 className="today-panel-title">{t("today.execute.top3.title")}</h3>
            </header>
            <div className="today-panel-body">
              {top.length === 0 ? (
                <p className="today-panel-empty">{t("today.execute.top3.empty")}</p>
              ) : (
                <ol className="today-exec-list">
                  {top.map((item, index) => renderPlanRow(item, index + 1))}
                </ol>
              )}
            </div>
          </section>

          <section className="today-panel today-panel-fixed">
            <header className="today-panel-header">
              <h3 className="today-panel-title">{t("today.execute.fixed.title")}</h3>
            </header>
            <div className="today-panel-body">
              {fixedItems.length === 0 ? (
                <p className="today-panel-empty">{t("today.execute.fixed.empty")}</p>
              ) : (
                <ol className="today-exec-agenda">
                  {fixedItems.map((item) => (
                    <li key={planItemRefKey(item.itemRef)} className="today-exec-agenda-row">
                      <span className="today-exec-agenda-time">
                        {formatBlockRange(item.proposedBlock!.startIso, item.proposedBlock!.endIso)}
                      </span>
                      <span className="today-exec-title">
                        {item.outcome || resolveRefTitle(item.itemRef, tasks, [])}
                      </span>
                      <span className="today-exec-agenda-calendar">
                        {renderCalendarControl(item)}
                      </span>
                    </li>
                  ))}
                </ol>
              )}
            </div>
          </section>

          <section className="today-panel today-panel-flexible">
            <header className="today-panel-header">
              <h3 className="today-panel-title">{t("today.execute.flexible.title")}</h3>
            </header>
            <div className="today-panel-body">
              {flexible.length === 0 ? (
                <p className="today-panel-empty">{t("today.execute.flexible.empty")}</p>
              ) : (
                <ol className="today-exec-list">
                  {flexible.map((item) => (
                    <li
                      key={planItemRefKey(item.itemRef)}
                      className="today-exec-row"
                      tabIndex={0}
                      onClick={() => openSheet(item)}
                      onKeyDown={(event) => handleRowKeyDown(event, item)}
                    >
                      <span className="today-exec-title">
                        {item.outcome || resolveRefTitle(item.itemRef, tasks, [])}
                      </span>
                      {item.estimateMinutes ? (
                        <span className="today-exec-estimate">
                          {t("today.execute.estimate", { minutes: item.estimateMinutes })}
                        </span>
                      ) : null}
                      <span
                        className="today-exec-actions"
                        onClick={(event) => event.stopPropagation()}
                      >
                        {top.length < topLaneSize ? (
                          <button
                            type="button"
                            className="today-icon-button today-icon-button-sm"
                            aria-label={t("today.execute.flexible.promote")}
                            title={t("today.execute.flexible.promote")}
                            onClick={() => promote(item)}
                          >
                            <ArrowUpToLine size={14} strokeWidth={1.9} aria-hidden="true" />
                          </button>
                        ) : null}
                        {item.itemRef.kind === "task" ? (
                          <button
                            type="button"
                            className="today-icon-button today-icon-button-sm today-exec-complete"
                            aria-label={t("today.execute.complete")}
                            title={t("today.execute.complete")}
                            onClick={() => completeItem(item)}
                          >
                            <Check size={14} strokeWidth={2.2} aria-hidden="true" />
                          </button>
                        ) : null}
                      </span>
                    </li>
                  ))}
                </ol>
              )}
            </div>
          </section>

          <section className="today-panel today-panel-done">
            <header className="today-panel-header">
              <h3 className="today-panel-title">{t("today.execute.done.title")}</h3>
            </header>
            <div className="today-panel-body">
              {doneRows.length === 0 ? (
                <p className="today-panel-empty">{t("today.execute.done.empty")}</p>
              ) : (
                <ol className="today-exec-list">
                  {doneRows.map((row) => (
                    <li key={row.taskId} className="today-exec-row done">
                      <span className="today-exec-title">{row.title}</span>
                      {row.completedAt ? (
                        <span className="today-exec-time">{formatTime(row.completedAt)}</span>
                      ) : null}
                      <SyncBadge status={row.syncStatus} />
                      <span className="today-exec-actions">
                        <button
                          type="button"
                          className="today-icon-button today-icon-button-sm"
                          aria-label={t("today.execute.done.undo")}
                          title={t("today.execute.done.undo")}
                          onClick={() => reopenRow(row)}
                          disabled={!doneNoteOf(tasks, row.taskId, row.relPath)}
                        >
                          <Undo2 size={14} strokeWidth={1.9} aria-hidden="true" />
                        </button>
                      </span>
                    </li>
                  ))}
                </ol>
              )}
              <TodaySyncStatus />
            </div>
          </section>
        </div>
      </div>
      <TaskSheet
        entry={sheetEntry}
        open={sheetTaskId !== null}
        onClose={() => setSheetTaskId(null)}
        onSaved={() => {
          void refresh();
          if (workPath) requestsChanged(workPath);
        }}
      />
    </TodayStageScaffold>
  );
}

function SyncBadge({ status }: { status: RowSyncStatus | null }) {
  const { t } = useTranslation();
  if (!status || status === "local") return null;
  if (status === "syncing") {
    return (
      <span className="today-sync-badge" role="status">
        <Loader2 size={12} strokeWidth={1.9} className="today-spin" aria-hidden="true" />
        {t("today.execute.sync.syncing")}
      </span>
    );
  }
  if (status === "waiting") {
    return (
      <span className="today-sync-badge" role="status">
        <Clock size={12} strokeWidth={1.9} aria-hidden="true" />
        {t("today.sync.status.waiting")}
      </span>
    );
  }
  if (status === "synced") {
    return (
      <span className="today-sync-badge" role="status">
        <Check size={12} strokeWidth={2.2} aria-hidden="true" />
        {t("today.execute.sync.synced")}
      </span>
    );
  }
  return (
    <span className="today-sync-badge warn" role="status">
      <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
      {status === "authBlocked"
        ? t("today.execute.sync.authBlocked")
        : status === "requestFailed" || status === "verifyExternal"
          ? t(`today.sync.status.${status}`)
          : t("today.execute.sync.retryNeeded")}
    </span>
  );
}

function formatTime(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : format(date, "HH:mm");
}

function formatBlockRange(startIso: string, endIso: string): string {
  return `${formatTime(startIso)}–${formatTime(endIso)}`;
}
