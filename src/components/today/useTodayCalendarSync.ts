import { useCallback, useState } from "react";
import type { CalendarSyncOutcome, DailyPlanItem, PlanItemRef } from "../../lib/today";
import { calendarSyncRun, insertsUnreadable, isTodayConflict, todayCalendarPublish } from "../../lib/today";
import { ipcErrorMessage } from "../../lib/ipcError";
import { requestsChanged } from "../../lib/todaySyncStore";
import { useToday } from "./todayContext";

export type TodayCalendarNotice =
  | "conflict"
  | "error"
  /** Google sign-in is required. */
  | "calendarBlocked"
  /** Another failure stopped the publish; `blockedError` names it. */
  | "publishStopped"
  /** An error stopped the note sync; `blockedError` names it. */
  | "syncStopped"
  /** The note sync left requests held for another reason. */
  | "syncHeld"
  | null;

export function useTodayCalendarSync() {
  const { workPath, settings, defaultCalendar, gwsBinary, snapshot, mutate, reload } =
    useToday();
  const [publishing, setPublishing] = useState(false);
  const [notice, setNotice] = useState<TodayCalendarNotice>(null);
  const [blockedError, setBlockedError] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [lastSync, setLastSync] = useState<CalendarSyncOutcome | null>(null);

  const resolvedDestination = useCallback((): string | null => {
    const configured = settings.calendarDestination?.trim() ?? "";
    if (!configured || configured === "defaultCalendar") {
      return defaultCalendar?.trim() || null;
    }
    return configured;
  }, [settings.calendarDestination, defaultCalendar]);

  const setSelected = useCallback(
    (item: DailyPlanItem, selected: boolean) =>
      mutate({
        type: "setCalendarSync",
        itemRef: item.itemRef,
        selected,
        destination: selected
          ? item.calendarSync.destination ?? resolvedDestination()
          : null,
      }),
    [mutate, resolvedDestination],
  );

  /** The person looked in Google Calendar and lets an unconfirmed event go. */
  const clearUnconfirmed = useCallback(
    (itemRef: PlanItemRef) =>
      mutate({
        type: "setCalendarSync",
        itemRef,
        selected: false,
        destination: null,
        confirmed: true,
      }),
    [mutate],
  );

  const publishSelected = useCallback(
    async (revisionOverride?: string) => {
      if (!workPath || !snapshot || publishing) return;
      setPublishing(true);
      setNotice(null);
      try {
        const outcome = await todayCalendarPublish(
          workPath,
          snapshot.logicalDay,
          revisionOverride ?? snapshot.revision,
          resolvedDestination(),
          gwsBinary ?? null,
        );
        setBlockedError(outcome.blockedError ?? null);
        setNotice(
          !outcome.blocked
            ? null
            : outcome.signInRequired === false
              ? "publishStopped"
              : "calendarBlocked",
        );
        await reload();
      } catch (err) {
        const unreadable = insertsUnreadable(err);
        if (isTodayConflict(err)) {
          setNotice("conflict");
        } else if (unreadable) {
          setBlockedError(unreadable);
          setNotice("publishStopped");
        } else {
          setNotice("error");
        }
        // Events may have been sent before the failure.
        await reload();
      } finally {
        setPublishing(false);
        requestsChanged(workPath);
      }
    },
    [gwsBinary, publishing, reload, resolvedDestination, snapshot, workPath],
  );

  /** Manual trigger of the note → calendar reconcile; the daily job runs the
   *  same Rust entry point. */
  const syncNotes = useCallback(async () => {
    if (!workPath || syncing) return;
    setSyncing(true);
    setNotice(null);
    setLastSync(null);
    try {
      const outcome = await calendarSyncRun(workPath, resolvedDestination(), gwsBinary ?? null);
      setLastSync(outcome);
      setNotice(
        outcome.signInRequired ? "calendarBlocked" : outcome.blocked === 0 ? null : "syncHeld",
      );
      await reload();
    } catch (err) {
      setBlockedError(ipcErrorMessage(err));
      setNotice("syncStopped");
      // Requests may have been sent before the failure.
      await reload();
    } finally {
      setSyncing(false);
      requestsChanged(workPath);
    }
  }, [gwsBinary, reload, resolvedDestination, syncing, workPath]);

  const retryItem = useCallback(
    async (item: DailyPlanItem) => {
      const next = await setSelected(item, true);
      if (next) await publishSelected(next.revision);
    },
    [publishSelected, setSelected],
  );

  return {
    destination: resolvedDestination(),
    notice,
    blockedError,
    clearUnconfirmed,
    publishing,
    publishSelected,
    retryItem,
    setSelected,
    syncing,
    lastSync,
    syncNotes,
  };
}
