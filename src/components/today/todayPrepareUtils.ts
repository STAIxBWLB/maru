// Maru Today — Prepare-stage shared helpers: plan shell for the first
// mutation of the day, task/ref key helpers, and capture channel mapping.

import type { CaptureCandidate, DailyPlanV1, PlanItemRef, TodaySnapshot } from "../../lib/today";
import type { TaskEntry } from "../../lib/tasks";
import type { TodayMutationBuilder } from "./todayContext";

/** Empty plan used as the base when the day's first plan edit (capture add /
 *  manual outcome) lands before any planner run produced one. */
export function emptyPlanShell(snapshot: TodaySnapshot): DailyPlanV1 {
  return {
    logicalDay: snapshot.logicalDay,
    inputRevision: snapshot.revision,
    top: [],
    flexible: [],
    overflow: [],
    reasons: [],
    warnings: [],
  };
}

/** A change of the plan for the write queue. It is for one day only: after a
 *  rollover the plan belongs to another one. */
export function planEdit(
  logicalDay: string,
  edit: (plan: DailyPlanV1) => DailyPlanV1 | null,
): TodayMutationBuilder {
  return (current) => {
    if (current.logicalDay !== logicalDay) return null;
    const plan = edit(current.plan ?? emptyPlanShell(current));
    return plan && { type: "setPlan", plan };
  };
}

/** Stable task key, mirroring todayPlan.ts `taskKey`. */
export function taskKeyOf(task: TaskEntry): string {
  return task.taskId ?? task.relPath;
}

/** Channel/provider key used for capture filter chips and brand icons. */
export function captureChannel(candidate: CaptureCandidate): string {
  return candidate.provider || "unknown";
}

/** Display title for a plan item ref without its note: the capture title, else
 *  the readable part of the id. `noteTitle` gives the title of a task. */
export function resolveRefTitle(
  ref: PlanItemRef,
  captures: CaptureCandidate[],
  untitled = "Untitled task",
): string {
  if (ref.kind === "task") return humanizeTaskIdentifier(ref.taskId, untitled);
  return (
    captures.find((capture) => capture.captureId === ref.captureId)?.title ??
    humanizeTaskIdentifier(ref.captureId, untitled)
  );
}

/** Last-resort readable label for legacy events/plans that stored only a
 *  path. Scanner titles remain the primary source of truth. */
export function humanizeTaskIdentifier(value: string | null | undefined, untitled: string): string {
  const file = (value ?? "").split(/[\\/]/).pop()?.replace(/\.(md|markdown|mdx)$/i, "") ?? "";
  const readable = file
    .replace(/^(?:\d{6}|\d{8})[-_]+/, "")
    .replace(/[-_]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  return readable || untitled;
}

/** YYYY-MM-DD `days` after the given logical day (plain date math, no tz). */
export function addDaysIso(logicalDay: string, days: number): string {
  const [year, month, day] = logicalDay.split("-").map(Number);
  const date = new Date(Date.UTC(year, (month || 1) - 1, day || 1));
  date.setUTCDate(date.getUTCDate() + days);
  return date.toISOString().slice(0, 10);
}
