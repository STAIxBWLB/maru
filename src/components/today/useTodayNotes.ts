// Maru Today: the one answer about which note a Today item means, and what was
// completed on the day. Rust derives it from one scan and the event log
// (`read_today_notes`); the screens only show it and never join it with a scan
// of their own.

import { useCallback, useEffect, useRef, useState } from "react";
import { rowToTaskEntry, type TaskEntry } from "../../lib/tasks";
import {
  readTodayNotes,
  type PlanItemRef,
  type TodayItemNote,
  type TodayNotes,
  type YesterdayItem,
} from "../../lib/today";
import { useSyncState } from "../../lib/todaySyncStore";
import { resolveRefTitle } from "./todayPrepareUtils";
import { useToday } from "./todayContext";

export interface TodayNotesState {
  /** The last answer for this workspace and day. */
  notes: TodayNotes | null;
  /** Why the last read failed. `notes` is then the answer before it. */
  error: string | null;
  /** Reads again. Resolves when the newest read has landed, also when that is
   *  a later one than this. */
  refresh: () => Promise<void>;
}

interface LastRead {
  workPath: string;
  logicalDay: string;
  notes: TodayNotes | null;
  error: string | null;
}

export function useTodayNotes(): TodayNotesState {
  const { workPath, snapshot, refreshEpoch } = useToday();
  const { changes } = useSyncState(workPath);
  const logicalDay = snapshot?.logicalDay ?? "";
  const [last, setLast] = useState<LastRead | null>(null);
  const newest = useRef({ seq: 0, read: Promise.resolve() });

  const refresh = useCallback((): Promise<void> => {
    if (!workPath || !logicalDay) return Promise.resolve();
    const seq = newest.current.seq + 1;
    const read = (async () => {
      let notes: TodayNotes | null = null;
      let error: string | null = null;
      try {
        notes = await readTodayNotes(workPath, logicalDay);
      } catch (err) {
        error = err instanceof Error ? err.message : String(err);
      }
      if (newest.current.seq !== seq) return newest.current.read;
      setLast((before) => ({
        workPath,
        logicalDay,
        notes:
          notes ??
          (before?.workPath === workPath && before.logicalDay === logicalDay
            ? before.notes
            : null),
        error,
      }));
    })();
    newest.current = { seq, read };
    return read;
  }, [workPath, logicalDay]);

  // A command and a send change notes (`changes`), and so does "Apply web
  // changes" (`refreshEpoch`). A new revision can have other items.
  useEffect(() => {
    void refresh();
  }, [refresh, changes, refreshEpoch, snapshot?.revision]);

  const current = last?.workPath === workPath && last.logicalDay === logicalDay ? last : null;
  return { notes: current?.notes ?? null, error: current?.error ?? null, refresh };
}

/** The note of an item, as the rows and the sheet use it. */
export function entryOfItem(item: TodayItemNote | undefined): TaskEntry | null {
  return item && "note" in item ? rowToTaskEntry(item.note) : null;
}

export function isDoneItem(item: TodayItemNote | undefined): boolean {
  return item?.state === "closed" && item.note.status === "done";
}

/** Whether an item of the yesterday list still asks the person for a decision.
 *  The stored status of the item does not say so. */
export function needsDecision(item: YesterdayItem, notes: TodayNotes | null): boolean {
  return item.resolution == null && notes?.items[item.taskId]?.state !== "closed";
}

/** Why an item has no note, as the last part of an i18n key. */
export function noteProblem(item: TodayItemNote | undefined) {
  if (item?.state === "missing") return "missing" as const;
  return item?.state === "uncertain" ? item.reason : null;
}

/** The title of the note that a command on the item changes. */
export function noteTitle(ref: PlanItemRef, notes: TodayNotes | null, untitled: string): string {
  const entry = ref.kind === "task" ? entryOfItem(notes?.items[ref.taskId]) : null;
  return entry?.title ?? resolveRefTitle(ref, [], [], untitled);
}
