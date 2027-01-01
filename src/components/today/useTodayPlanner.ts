// Maru Today — auto-plan orchestration for the Prepare stage. Wraps
// createAutoPlanner (todayPlan.ts) with the deterministic fallback planner as
// the invokePlan implementation; the AI invoke path (todayBuildPlanRequest →
// AI runtime → todayApplyPlanResult) lands in a later commit group and swaps
// in behind the same seam.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { TaskEntry } from "../../lib/tasks";
import type {
  CalendarCommitment,
  CaptureCandidate,
  DailyPlanItem,
  DailyPlanV1,
  PlanItemRef,
  TodayMutation,
  TodayNotes,
  TodaySnapshot,
} from "../../lib/today";
import {
  allPlanItems,
  buildDeterministicPlan,
  computeCapacitySummary,
  createAutoPlanner,
  diffPlans,
  planItemRefKey,
  preserveProtected,
  sharedTaskIds,
  type AutoPlanRunContext,
  type AutoPlanner,
} from "../../lib/todayPlan";
import { dayKey, useToday } from "./todayContext";
import { couldBeItem, notePath, sameNote } from "./useTodayNotes";
import { useTodayTasks } from "./useTodayTasks";

/** How a manual plan run ended, as the brain dump panel says it. */
export type PlanOutcome = "planned" | "planUnchanged" | "planUnread" | "planNotSaved";

export interface TodayPlanner {
  /** Most recently scanned task rows (title resolution + outcome picker). */
  tasks: TaskEntry[];
  /** True while a manual plan run is in flight. */
  planning: boolean;
  /** Item count adjusted by the last auto-applied plan (transient, for the
   *  subtle diff line near Undo). Null when nothing recent to report. */
  lastDiffCount: number | null;
  /** Debounced change notification (no-op when settings.autoPlan is off). */
  notifyChange: (kind: string) => void;
  /** Immediate plan run (the "자동 계획 만들기" button). Null when the person
   *  went to another workspace or day meanwhile. */
  runPlanNow: () => Promise<PlanOutcome | null>;
  /** Mark refs as manually ordered so auto-planning keeps their position. */
  markManualOrder: (refs: PlanItemRef[]) => void;
}

interface UseTodayPlannerArgs {
  /** Live read of the session's capture candidates (for accepted captures). */
  getCaptureCandidates: () => CaptureCandidate[];
  /** The logical day's busy intervals (calendar commitments); feeds the
   *  capacity budget that bounds the flexible lane. */
  commitments?: CalendarCommitment[];
  /** Which note each item means. */
  notes: TodayNotes | null;
  refreshNotes: () => Promise<TodayNotes | null>;
}

const DIFF_SUMMARY_MS = 6000;

function refsOf(plan: DailyPlanV1 | null): PlanItemRef[] {
  return [...(plan?.top ?? []), ...(plan?.flexible ?? []), ...(plan?.overflow ?? [])].map(
    (item) => item.itemRef,
  );
}

export function useTodayPlanner({
  getCaptureCandidates,
  commitments,
  notes,
  refreshNotes,
}: UseTodayPlannerArgs): TodayPlanner {
  const { workPath, settings, snapshot, mutate } = useToday();
  const { tasks, refresh: refreshTasks } = useTodayTasks();
  const [planning, setPlanning] = useState(false);
  // With the day that it changed: a plan that is stored late is not news, and
  // no step to undo, for another day or workspace.
  const [lastDiff, setLastDiff] = useState<{ count: number; day: string } | null>(null);
  const lastDiffCount =
    lastDiff?.day === dayKey(workPath, snapshot?.logicalDay) ? lastDiff.count : null;

  const snapshotRef = useRef<TodaySnapshot | null>(snapshot);
  snapshotRef.current = snapshot;
  const commitmentsRef = useRef<CalendarCommitment[]>(commitments ?? []);
  commitmentsRef.current = commitments ?? [];
  const notesRef = useRef<TodayNotes | null>(notes);
  notesRef.current = notes;
  const manualOrderRef = useRef<Set<string>>(new Set());
  const diffTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const announceDiff = useCallback((prev: DailyPlanV1 | null, next: TodaySnapshot) => {
    const diff = diffPlans(prev, next.plan ?? null);
    const count = diff.added.length + diff.removed.length + diff.moved.length + diff.changed.length;
    if (count === 0) return;
    setLastDiff({ count, day: dayKey(workPath, next.logicalDay) });
    if (diffTimerRef.current !== null) clearTimeout(diffTimerRef.current);
    diffTimerRef.current = setTimeout(() => setLastDiff(null), DIFF_SUMMARY_MS);
  }, [workPath]);

  useEffect(
    () => () => {
      if (diffTimerRef.current !== null) clearTimeout(diffTimerRef.current);
    },
    [],
  );

  /** Stores a plan, if there is one, only on the snapshot from which it was made. */
  const storePlan = useCallback(
    async (plan: DailyPlanV1 | null, revision: string) => {
      let outdated = false;
      const next = await mutate((current) => {
        outdated = current.revision !== revision;
        if (!outdated) return plan && { type: "setPlan", plan };
        // The next run can start before this snapshot is rendered.
        snapshotRef.current = current;
        return null;
      });
      return { next, outdated };
    },
    [mutate],
  );

  /** One plan run. Deterministic fallback for now; the AI path replaces the
   *  body of this callback behind the same AutoPlanner seam. A string says
   *  why there is no new plan. */
  const invokePlan = useCallback(
    async (
      ctx: AutoPlanRunContext,
    ): Promise<DailyPlanV1 | "planUnchanged" | "planUnread"> => {
      const snap = snapshotRef.current;
      if (!snap) return "planUnread";
      const [scanned, firstAnswer] = await Promise.all([
        refreshTasks(),
        notesRef.current ? null : refreshNotes(),
      ]);
      // Without an answer a task could get a second item under another key, and
      // without a scan the plan would lose every item.
      const answer = notesRef.current ?? firstAnswer;
      if (!answer || !scanned) return "planUnread";
      const existing = snap.plan ?? null;
      const existingRefs = refsOf(existing);
      const taskRefs = existingRefs.filter((ref) => ref.kind === "task");
      const plannedIds = new Set(taskRefs.map((ref) => ref.taskId));
      const plannedPaths = new Set(taskRefs.map((ref) => notePath(ref.taskId, answer)));
      const plannedCaptureIds = new Set(
        existingRefs
          .filter((ref) => ref.kind === "capture")
          .map((ref) => planItemRefKey(ref)),
      );
      const acceptedCaptures = getCaptureCandidates().filter((candidate) =>
        plannedCaptureIds.has(planItemRefKey({ kind: "capture", captureId: candidate.captureId })),
      );
      // Real busy intervals from the day's calendar commitments bound the
      // capacity budget (merge/clip handled by computeCapacitySummary).
      const capacity = computeCapacitySummary({
        dayStart: snap.dayStart,
        sleepStart: snap.sleepStart,
        busy: commitmentsRef.current,
        focusCapMinutes: settings.dailyFocusCapMinutes,
        plan: existing,
        provisionalEstimateMinutes: settings.provisionalEstimateMinutes,
      });
      const shared = sharedTaskIds(scanned);
      const proposed = buildDeterministicPlan({
        logicalDay: snap.logicalDay,
        inputRevision: ctx.inputRevision ?? snap.revision,
        tasks: scanned.filter(
          (task) =>
            (!couldBeItem(task, answer) && !shared.has(task.taskId ?? "")) ||
            plannedPaths.has(task.relPath) ||
            (task.taskId && plannedIds.has(task.taskId)),
        ),
        acceptedCaptures,
        yesterday: snap.yesterday,
        pinned: existing,
        capacityMinutes: capacity.focusCapMinutes,
        provisionalEstimateMinutes: settings.provisionalEstimateMinutes,
        topLaneSize: settings.topLaneSize,
        notePathOf: (id) => notePath(id, answer),
      });
      // The stored decisions say which carried-over items the person placed, so
      // their lane stays also after Prepare was left and opened again.
      const placed = snap.yesterday.filter(
        (item) => item.resolution === "today" || item.resolution === "flexible",
      );
      const manualOrder = new Set(manualOrderRef.current);
      // Two items can mean one note after a shared `taskId` was changed. One
      // stays, and a pinned one before others.
      const pinnedRefs = allPlanItems(existing)
        .filter((item) => item.pinned)
        .map((item) => item.itemRef);
      const idOfPath = new Map<string, string>();
      const isRepeated = (itemRef: PlanItemRef) => {
        const path = itemRef.kind === "task" && notePath(itemRef.taskId, answer);
        if (!path) return false;
        if (!idOfPath.has(path)) idOfPath.set(path, itemRef.taskId);
        return idOfPath.get(path) !== itemRef.taskId;
      };
      const repeated = new Set(
        [...pinnedRefs, ...refsOf(proposed), ...existingRefs].filter(isRepeated).map(planItemRefKey),
      );
      const once = (plan: DailyPlanV1): DailyPlanV1 => {
        const keep = (item: DailyPlanItem) => !repeated.has(planItemRefKey(item.itemRef));
        return {
          ...plan,
          top: plan.top.filter(keep),
          flexible: plan.flexible.filter(keep),
          overflow: plan.overflow.filter(keep),
        };
      };
      for (const itemRef of [...existingRefs, ...refsOf(proposed)]) {
        if (itemRef.kind !== "task") continue;
        if (
          placed.some((item) => sameNote(item.taskId, itemRef.taskId, answer)) ||
          // Its task cannot be found now, which does not mean that it is gone.
          answer.items[itemRef.taskId]?.state === "uncertain"
        ) {
          manualOrder.add(planItemRefKey(itemRef));
        }
      }
      const merged = preserveProtected(
        existing && once(existing),
        once(proposed),
        { manualOrder },
        settings.topLaneSize,
      );
      if (!existing && merged.top.length === 0 && merged.flexible.length === 0) {
        return "planUnchanged";
      }
      const diff = diffPlans(existing, merged);
      const changed =
        diff.added.length + diff.removed.length + diff.moved.length + diff.changed.length;
      return changed > 0 ? merged : "planUnchanged";
    },
    [refreshTasks, refreshNotes, getCaptureCandidates, settings],
  );

  const invokePlanRef = useRef(invokePlan);
  invokePlanRef.current = invokePlan;

  const plannerRef = useRef<AutoPlanner | null>(null);
  const logicalDay = snapshot?.logicalDay ?? "";
  useEffect(() => {
    if (!workPath || !logicalDay) {
      plannerRef.current = null;
      return;
    }
    const planner = createAutoPlanner({
      workPath,
      logicalDay,
      getSnapshot: () => snapshotRef.current,
      mutate: async (mutation: TodayMutation, expectedRevision: string) => {
        if (mutation.type !== "setPlan") throw new Error("today planner: not a plan");
        const prevPlan = snapshotRef.current?.plan ?? null;
        const { next } = await storePlan(mutation.plan, expectedRevision);
        if (!next) throw new Error("today planner: mutate failed");
        announceDiff(prevPlan, next);
        return next;
      },
      invokePlan: async (ctx) => {
        const plan = await invokePlanRef.current(ctx);
        return typeof plan === "string" ? null : plan;
      },
    });
    plannerRef.current = planner;
    return () => planner.cancel();
  }, [workPath, logicalDay, storePlan, announceDiff]);

  const notifyChange = useCallback(
    (kind: string) => {
      if (!settings.autoPlan) return;
      plannerRef.current?.notifyChange(kind);
    },
    [settings.autoPlan],
  );

  // Single-flight manual run: a click while one is in flight marks a rerun
  // instead of starting a concurrent run.
  const manualRunRef = useRef<"idle" | "running" | "rerun">("idle");
  const workPathRef = useRef(workPath);
  workPathRef.current = workPath;
  const runPlanNow = useCallback(async (): Promise<PlanOutcome | null> => {
    if (manualRunRef.current !== "idle") {
      manualRunRef.current = "rerun";
      return null;
    }
    manualRunRef.current = "running";
    plannerRef.current?.cancel();
    setPlanning(true);
    const startedOn = snapshotRef.current?.logicalDay;
    let outcome: PlanOutcome | null = null;
    try {
      do {
        manualRunRef.current = "running";
        const snap = snapshotRef.current;
        // The person asked for a plan of the day on which the run was started.
        if (!snap || snap.logicalDay !== startedOn) break;
        const plan = await invokePlanRef.current({
          workPath: workPath ?? "",
          logicalDay: snap.logicalDay,
          inputRevision: snap.revision,
          reason: "brainDump",
        });
        const found = typeof plan === "string" ? null : plan;
        // Also a run that found nothing to plan asks whether the day changed.
        const { next, outdated } = await storePlan(found, snap.revision);
        if (typeof plan === "string") outcome = plan;
        else outcome = next ? "planned" : "planNotSaved";
        if (found && next) announceDiff(snap.plan ?? null, next);
        if (outdated) manualRunRef.current = "rerun";
      } while ((manualRunRef.current as string) === "rerun");
    } finally {
      manualRunRef.current = "idle";
      setPlanning(false);
    }
    const shown = workPathRef.current === workPath && snapshotRef.current?.logicalDay === startedOn;
    return shown ? outcome : null;
  }, [workPath, storePlan, announceDiff]);

  const markManualOrder = useCallback((refs: PlanItemRef[]) => {
    for (const ref of refs) manualOrderRef.current.add(planItemRefKey(ref));
  }, []);

  return useMemo(
    () => ({
      tasks,
      planning,
      lastDiffCount,
      notifyChange,
      runPlanNow,
      markManualOrder,
    }),
    [tasks, planning, lastDiffCount, notifyChange, runPlanNow, markManualOrder],
  );
}
