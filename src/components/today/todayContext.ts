// Maru Today — shared context for the Today pane.
// TodayPane loads the day snapshot (best-effort) and exposes it, together
// with the mutate/reload helpers, to the stage screens and side panels.

import { createContext, useContext } from "react";
import type { TasksTodaySettings } from "../../lib/settings";
import type {
  TodayFinalizeSetupOutcome,
  TodayFinalizeSetupRequest,
  TodayMutation,
  TodaySnapshot,
} from "../../lib/today";

/** A change that is built when its turn in the write queue comes, from the
 *  snapshot of that moment (and once more after a conflict, so it must have no
 *  lasting effects of its own). Null = nothing to write. */
export type TodayMutationBuilder = (current: TodaySnapshot) => TodayMutation | null;

export interface TodayContextValue {
  workPath: string | null;
  settings: TasksTodaySettings;
  timezone: string;
  /** TasksSettings.defaultCalendar — the target when
   *  `settings.calendarDestination === "defaultCalendar"`. */
  defaultCalendar?: string | null;
  /** TasksSettings.gwsBinary override for the gws shell-outs. */
  gwsBinary?: string | null;
  /** TasksSettings.defaultTaskList — the Google Tasks list a web `upsert`
   *  creates into when the note names none. */
  defaultTaskList?: string | null;
  /** `workspace.config.yaml` sets that list, not the settings of the app. */
  taskListFromWorkspace?: boolean;
  /** Loaded day snapshot. Null = degraded read-only mode (backend
   *  unavailable or `today.enabled` off); the shell still renders. */
  snapshot: TodaySnapshot | null;
  /** True while the first `todayOpen` is in flight. */
  loading: boolean;
  /** True while a manual/background coordinated refresh is in flight. */
  refreshing?: boolean;
  /** Last refresh failure; the last good snapshot stays rendered. */
  refreshError?: string | null;
  /** Increments only after a successful coordinated refresh. Child data
   *  loaders use this generation to refresh against the same snapshot. */
  refreshEpoch?: number;
  /** Apply a mutation against the current revision. Returns the new
   *  snapshot, or null in degraded mode / on failure (a conflict reloads
   *  the snapshot and retries the serialized mutation once). A change of a part
   *  of the plan is a builder: a plan is stored as a whole, so one that was made
   *  from a rendered snapshot undoes what was queued before it. */
  mutate: (mutation: TodayMutation | TodayMutationBuilder) => Promise<TodaySnapshot | null>;
  /** Why the last calendar selection or clearing was refused, when the person
   *  has to repair a file first. */
  selectionError?: string | null;
  /** Atomic Finish setup / Quick skip command. */
  finalizeSetup?: (
    request: TodayFinalizeSetupRequest,
  ) => Promise<TodayFinalizeSetupOutcome | null>;
  /** Re-run `todayOpen` (e.g. after an optimistic-concurrency conflict). */
  reload: () => Promise<TodaySnapshot | null | void>;
}

/** Names one day of one workspace. */
export const dayKey = (workPath: string | null, logicalDay = "") =>
  `${workPath ?? ""}\n${logicalDay}`;

export const TodayContext = createContext<TodayContextValue | null>(null);

export function useToday(): TodayContextValue {
  const ctx = useContext(TodayContext);
  if (!ctx) {
    throw new Error("useToday must be used inside <TodayContext.Provider>");
  }
  return ctx;
}
