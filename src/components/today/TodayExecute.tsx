// Maru Today — Execute stage. Real working view of the confirmed plan:
// Top 3 with complete/pin/open actions, the flexible queue, the fixed-event
// agenda strip, and the always-visible Done Today list with undo (reopen).
// Completions are explicit user actions through `task_transition` with
// expected-hash concurrency. Which note a row means and what is done comes
// from Rust (`useTodayNotes`); after a command the screen shows what the next
// read says. Sync badges reconcile against the integration outbox so states
// survive reloads.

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
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import { ipcErrorMessage } from "../../lib/ipcError";
import { rowToTaskEntry, type TaskEntry, type TaskSyncStatus } from "../../lib/tasks";
import type {
  DailyPlanItem,
  OutboxRecord,
  TaskTransitionKind,
  TodayNote,
  TodayRoute,
} from "../../lib/today";
import {
  isExternalReconciliation,
  isCalendarUnconfirmed,
  isTaskConflict,
  isTaskStateConflict,
  isTaskWebChangeUnreadable,
  isTaskWebChangeWaiting,
  readTaskIntegrations,
  taskTransition,
} from "../../lib/today";
import { planItemRefKey } from "../../lib/todayPlan";
import { requestsChanged, useSyncState } from "../../lib/todaySyncStore";
import { TaskSheet } from "./TaskSheet";
import { TodayStageScaffold } from "./TodayStageScaffold";
import { TodaySyncStatus } from "./TodaySyncStatus";
import { useToday } from "./todayContext";
import { planEdit } from "./todayPrepareUtils";
import { TodayNotesNotice } from "./TodayNotesNotice";
import {
  entryOfItem,
  isDoneItem,
  noteProblem,
  noteTitle,
  useTodayNotes,
} from "./useTodayNotes";
import { TodayUnconfirmedEvents } from "./TodayUnconfirmedEvents";
import { useTodayCalendarSync } from "./useTodayCalendarSync";

interface TodayExecuteProps {
  onNavigate: (route: TodayRoute) => void;
}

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
  const answer = useTodayNotes();
  const { notes, refresh } = answer;
  const {
    notice: calendarNotice,
    blockedError,
    clearUnconfirmed,
    publishing,
    publishSelected,
    retryItem: retryCalendarItem,
    setSelected: setCalendarSelected,
  } = useTodayCalendarSync();

  const [outbox, setOutbox] = useState<OutboxRecord[]>([]);
  /** Paths of the notes that a command or the read after it is changing. */
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const [taskNotice, setTaskNotice] = useState<
    "conflict" | "alreadyDone" | "webWaiting" | "webUnreadable" | "notDone" | "error" | null
  >(null);
  /** Which file of a web change could not be read, in the words of the backend. */
  const [unreadReason, setUnreadReason] = useState("");
  const [sheetTaskId, setSheetTaskId] = useState<string | null>(null);

  const logicalDay = snapshot?.logicalDay ?? "";
  const { changes } = useSyncState(workPath);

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

  // Apply web changes may have done what this notice asks for.
  useEffect(() => {
    setTaskNotice((shown) => (shown?.startsWith("web") ? null : shown));
  }, [changes]);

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

  const completed = notes?.completed ?? [];

  /** The status of the task request of a note: the latest one that is not sent,
   *  else the latest. A calendar request says nothing about the completion. A
   *  request with a Google ID is for the note with that ID. Only one without is
   *  found by the path that the note has or had: two notes can have had the same
   *  path one after the other. What was sent before a completion that queued
   *  nothing does not say that the completion was sent. */
  const syncStatusFor = (note: TodayNote): RowSyncStatus | null => {
    const { googleTaskId, syncStatus } = rowToTaskEntry(note);
    const paths = [note.relPath, ...note.earlierPaths];
    let latest: OutboxRecord | undefined;
    for (const record of outbox) {
      if (record.op === "calendarUpsert" || record.op === "calendarDelete") continue;
      if (
        record.googleTaskId
          ? record.googleTaskId !== googleTaskId
          : !paths.includes(record.taskPath)
      ) {
        continue;
      }
      const sent = record.status === "synced";
      if (sent && record.op === "upsert" && note.status === "done") continue;
      const latestSent = latest?.status === "synced";
      if (!latest || (sent === latestSent ? latest.updatedAt <= record.updatedAt : latestSent)) {
        latest = record;
      }
    }
    if (latest?.op === "reopen" && latest.status === "synced" && note.status === "done") {
      return null;
    }
    return latest ? outboxToSyncStatus(latest) : (syncStatus ?? null);
  };

  const runTransition = async (entry: TaskEntry, kind: TaskTransitionKind, itemId: string) => {
    if (!workPath || !snapshot || busy.has(entry.relPath)) return;
    setBusy((before) => new Set(before).add(entry.relPath));
    try {
      await taskTransition(workPath, {
        taskId: entry.taskId ?? itemId,
        taskPath: entry.relPath,
        kind,
        expectedTaskHash: entry.revision,
        bucketTargets: entry.bucketTargets,
        date: snapshot.logicalDay,
        nowIso: new Date().toISOString(),
        payload: { displayTitle: entry.title },
      });
      setTaskNotice(null);
    } catch (err) {
      if (isTaskConflict(err)) {
        setTaskNotice("conflict");
        void reload();
      } else if (isTaskStateConflict(err)) {
        setTaskNotice(kind === "complete" ? "alreadyDone" : "notDone");
      } else if (isTaskWebChangeWaiting(err)) {
        setTaskNotice("webWaiting");
      } else if (isTaskWebChangeUnreadable(err)) {
        setTaskNotice("webUnreadable");
        setUnreadReason(ipcErrorMessage(err));
      } else {
        setTaskNotice("error");
      }
    }
    // A command that stopped can have changed the note before it did.
    await refresh();
    setBusy((before) => new Set([...before].filter((path) => path !== entry.relPath)));
  };

  const togglePin = (item: DailyPlanItem) => {
    if (!snapshot) return;
    const flip = (items: DailyPlanItem[]) =>
      items.map((entry) =>
        planItemRefKey(entry.itemRef) === planItemRefKey(item.itemRef)
          ? { ...entry, pinned: !entry.pinned }
          : entry,
      );
    void mutate(
      planEdit(snapshot.logicalDay, (current) => ({
        ...current,
        top: flip(current.top),
        flexible: flip(current.flexible),
      })),
    );
  };

  const promote = (item: DailyPlanItem) => {
    if (!snapshot || top.length >= topLaneSize) return;
    const isItem = (entry: DailyPlanItem) =>
      planItemRefKey(entry.itemRef) === planItemRefKey(item.itemRef);
    void mutate(
      planEdit(snapshot.logicalDay, (current) => {
        const queued = current.flexible.find(isItem);
        if (!queued || current.top.length >= topLaneSize) return null;
        return {
          ...current,
          top: [...current.top, { ...queued, lane: "top", order: current.top.length }],
          flexible: current.flexible
            .filter((entry) => !isItem(entry))
            .map((entry, index) => ({ ...entry, order: index })),
        };
      }),
    );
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

  // A new entry replaces the row that the sheet saved last, so it has to come
  // from a new answer and not from a render.
  const sheetEntry = useMemo(
    () => (sheetTaskId ? entryOfItem(notes?.items[sheetTaskId]) : null),
    [sheetTaskId, notes],
  );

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
    const itemNote = isTask ? notes?.items[ref.taskId] : undefined;
    const entry = entryOfItem(itemNote);
    const done = isDoneItem(itemNote);
    // A completion that stopped before the move to the archive can run again.
    const stopped = done && entry !== null && entry.bucket !== "archive";
    const problem = noteProblem(itemNote);
    const title = noteTitle(ref, notes, t("today.task.untitled"));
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
          {item.outcome || title}
          {entry && item.outcome && item.outcome !== title ? (
            <span className="today-exec-subtitle">{title}</span>
          ) : null}
          {problem ? (
            <span className="today-exec-subtitle">{t(`today.notes.reason.${problem}`)}</span>
          ) : null}
        </span>
        {item.estimateMinutes ? (
          <span className="today-exec-estimate">
            {t("today.execute.estimate", { minutes: item.estimateMinutes })}
            {rank !== null && item.estimateProvisional ? (
              <span className="today-exec-provisional">{t("today.execute.provisional")}</span>
            ) : null}
          </span>
        ) : null}
        {done && itemNote?.state === "closed" ? (
          <SyncBadge status={syncStatusFor(itemNote.note)} />
        ) : null}
        {!done && itemNote?.state === "closed" ? (
          <span className="today-sync-badge">{t("today.review.deferred.cancelled")}</span>
        ) : null}
        <span className="today-exec-actions" onClick={(event) => event.stopPropagation()}>
          {rank === null && top.length < topLaneSize ? (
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
          {ref.kind === "task" && (itemNote?.state !== "closed" || stopped) ? (
            <button
              type="button"
              className="today-icon-button today-icon-button-sm today-exec-complete"
              aria-label={t("today.execute.complete")}
              title={t("today.execute.complete")}
              disabled={
                (itemNote?.state !== "open" && !stopped) || !entry || busy.has(entry.relPath)
              }
              onClick={() => entry && void runTransition(entry, "complete", ref.taskId)}
            >
              <Check size={14} strokeWidth={2.2} aria-hidden="true" />
            </button>
          ) : null}
          {rank !== null ? (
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
          ) : null}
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
            {taskNotice === "webUnreadable" ? ` (${unreadReason})` : null}
          </p>
        ) : null}
        <TodayNotesNotice {...answer} />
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
                        {item.outcome || noteTitle(item.itemRef, notes, t("today.task.untitled"))}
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
                  {flexible.map((item) => renderPlanRow(item, null))}
                </ol>
              )}
            </div>
          </section>

          <section className="today-panel today-panel-done">
            <header className="today-panel-header">
              <h3 className="today-panel-title">{t("today.execute.done.title")}</h3>
            </header>
            <div className="today-panel-body">
              {completed.length === 0 ? (
                <p className="today-panel-empty">
                  {t(answer.notes ? "today.execute.done.empty" : "today.notes.unread")}
                </p>
              ) : (
                <ol className="today-exec-list">
                  {completed.map(({ title, completedAt, note }, index) => (
                    <li key={note?.relPath ?? `trashed:${index}`} className="today-exec-row done">
                      <span className="today-exec-title">{title}</span>
                      {completedAt ? (
                        <span className="today-exec-time">{formatTime(completedAt)}</span>
                      ) : null}
                      {note ? null : (
                        <span className="today-exec-subtitle">{t("today.execute.done.noteGone")}</span>
                      )}
                      <SyncBadge status={note ? syncStatusFor(note) : null} />
                      <span className="today-exec-actions">
                        <button
                          type="button"
                          className="today-icon-button today-icon-button-sm"
                          aria-label={t("today.execute.done.undo")}
                          title={t("today.execute.done.undo")}
                          onClick={() =>
                            note && void runTransition(rowToTaskEntry(note), "reopen", note.relPath)
                          }
                          disabled={!note || busy.has(note.relPath)}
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
