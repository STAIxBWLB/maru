// Maru Today — shared task scan for the stage screens. Wraps
// scanTaskNotes + rowsToTaskEntries (the same loading approach the Prepare
// planner uses) so Execute/Review/TaskSheet consumers resolve plan itemRefs
// to real task rows without duplicating the scan plumbing.
// A send writes the Google ID into the note, so the rows are read again after
// each run: a change made with the revision before it would be refused.

import { useCallback, useEffect, useRef, useState } from "react";
import { scanTaskNotes } from "../../lib/api";
import { rowsToTaskEntries, type TaskEntry } from "../../lib/tasks";
import { useSyncState } from "../../lib/todaySyncStore";
import { useToday } from "./todayContext";

export interface TodayTasks {
  /** Most recently scanned task rows (empty until the first scan lands). */
  tasks: TaskEntry[];
  /** Re-scan and return the fresh rows (callers needing the result inline).
   *  Null when the scan failed: that is not a workspace without tasks. */
  refresh: () => Promise<TaskEntry[] | null>;
}

export function useTodayTasks(): TodayTasks {
  const { workPath, refreshEpoch } = useToday();
  const { changes } = useSyncState(workPath);
  const [tasks, setTasks] = useState<TaskEntry[]>([]);
  // A scan that was overtaken by a later one must not replace its rows.
  const scanSeq = useRef(0);

  const refresh = useCallback(async (): Promise<TaskEntry[] | null> => {
    if (!workPath) return [];
    const seq = ++scanSeq.current;
    try {
      const entries = rowsToTaskEntries(await scanTaskNotes(workPath));
      if (seq === scanSeq.current) setTasks(entries);
      return entries;
    } catch {
      return null;
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- refreshEpoch is the deliberate re-fetch trigger from useToday(); the callback body doesn't read it directly but must be re-created so callers pick up the bump
  }, [workPath, refreshEpoch]);

  useEffect(() => {
    void refresh();
  }, [refresh, changes]);

  return { tasks, refresh };
}
