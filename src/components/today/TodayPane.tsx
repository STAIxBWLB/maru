// Maru Today — root pane for the "today" app mode. Owns the day snapshot
// (best-effort load; the shell renders in a degraded read-only mode when
// the backend is unavailable), persists route changes into the snapshot,
// and routes internally between the stage screens and the calendar sync
// panel. The standalone task manager lives in the separate "tasks" mode.

import "./today.css";
import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { useTranslation } from "../../lib/i18n";
import type { LayoutSettings, TasksSettings } from "../../lib/settings";
import { TODAY_LAYOUT_LIMITS } from "../../lib/todayLayout";
import { resolveRouteForDayState } from "../../lib/todayRouting";
import {
  insertsUnreadable,
  isTodayConflict,
  todayFinalizeSetup,
  todayMutate,
  todayOpen,
  type DayState,
  type TodayFinalizeSetupRequest,
  type TodayMutation,
  type TodayRoute,
  type TodaySnapshot,
} from "../../lib/today";
import { PaneResizeHandle } from "../ui/PaneResizeHandle";
import {
  TodayContext,
  type TodayContextValue,
  type TodayMutationBuilder,
} from "./todayContext";
import { TodayCalendarSyncPanel } from "./TodayCalendarSyncPanel";
import { TodayExecute } from "./TodayExecute";
import { TodayPrepare } from "./TodayPrepare";
import { TodayReview } from "./TodayReview";
import { TodaySidebar } from "./TodaySidebar";
import { TodaySummaryHeader, type TodaySummaryLinks } from "./TodaySummaryHeader";

const PLANNER_ROUTES: readonly TodayRoute[] = ["prepare", "execute", "review", "calendar"];

function availableTodayRoute(route: TodayRoute, dayState: DayState | null): TodayRoute {
  if (PLANNER_ROUTES.includes(route)) return route;
  // Retired routes (capture/upcoming/log) and the former "all" task list land
  // on the stage matching the current day; without a snapshot, Prepare is the
  // safest degraded default.
  return dayState ? resolveRouteForDayState(dayState) : "prepare";
}

interface TodayPaneProps {
  route: TodayRoute;
  onRouteChange: (route: TodayRoute) => void;
  workPath: string | null;
  effectiveSettings: TasksSettings;
  layout?: Pick<
    LayoutSettings,
    "todaySidebarWidth" | "tasksSidebarWidth" | "calendarAgendaWidth" | "taskDetailsWidth"
  >;
  onLayoutChange?: (
    patch: Partial<
      Pick<
        LayoutSettings,
        "todaySidebarWidth" | "tasksSidebarWidth" | "calendarAgendaWidth" | "taskDetailsWidth"
      >
    >,
  ) => void;
  logicalDay?: string | null;
  summary?: TodaySummaryLinks;
  rolloverEpoch?: number;
  refreshRequestEpoch?: number;
  /** Opens the standalone Tasks mode (the former route "all"). */
  onOpenTasksMode: () => void;
  /** Optional sidebar counts — rendered only when provided. */
  calendarCount?: number;
  inboxCount?: number;
  upcomingCount?: number;
}

export const TodayPane = memo(function TodayPane({
  route,
  onRouteChange,
  workPath,
  effectiveSettings,
  layout,
  onLayoutChange,
  logicalDay,
  summary,
  rolloverEpoch = 0,
  refreshRequestEpoch = 0,
  onOpenTasksMode,
  calendarCount,
  inboxCount,
  upcomingCount,
}: TodayPaneProps) {
  const { t } = useTranslation();
  const timezone = effectiveSettings.timezone ?? "Asia/Seoul";
  const todaySettings = effectiveSettings.today;
  const resolvedLayout = {
    todaySidebarWidth:
      layout?.todaySidebarWidth ?? TODAY_LAYOUT_LIMITS.todaySidebarWidth.defaultValue,
    tasksSidebarWidth:
      layout?.tasksSidebarWidth ?? TODAY_LAYOUT_LIMITS.tasksSidebarWidth.defaultValue,
    calendarAgendaWidth:
      layout?.calendarAgendaWidth ?? TODAY_LAYOUT_LIMITS.calendarAgendaWidth.defaultValue,
    taskDetailsWidth:
      layout?.taskDetailsWidth ?? TODAY_LAYOUT_LIMITS.taskDetailsWidth.defaultValue,
  };
  const [todaySidebarWidth, setTodaySidebarWidth] = useState(
    resolvedLayout.todaySidebarWidth,
  );

  useEffect(() => {
    setTodaySidebarWidth(resolvedLayout.todaySidebarWidth);
  }, [resolvedLayout.todaySidebarWidth]);

  const [snapshot, setSnapshot] = useState<TodaySnapshot | null>(null);
  const [loading, setLoading] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [selectionError, setSelectionError] = useState<string | null>(null);
  const [refreshEpoch, setRefreshEpoch] = useState(0);
  const snapshotRef = useRef<TodaySnapshot | null>(null);
  const mutationQueueRef = useRef<Promise<void>>(Promise.resolve());
  const paneIdentityRef = useRef(0);
  const closedRef = useRef(false);
  const workPathRef = useRef(workPath);
  const refreshGenerationRef = useRef(0);
  // Seeded with the mount-time epoch: only rollovers that happen while this
  // pane is mounted re-route; a remount after an earlier rollover keeps the
  // route the user was on (the fresh todayOpen already loads the new day).
  const appliedRolloverEpochRef = useRef(rolloverEpoch);
  const appliedRefreshRequestRef = useRef(refreshRequestEpoch);

  const applySnapshot = useCallback((next: TodaySnapshot | null) => {
    snapshotRef.current = next;
    setSnapshot(next);
  }, []);

  const availableRoute = availableTodayRoute(route, snapshot?.dayState ?? null);

  useEffect(() => {
    workPathRef.current = workPath;
    paneIdentityRef.current += 1;
    refreshGenerationRef.current += 1;
    mutationQueueRef.current = Promise.resolve();
    applySnapshot(null);
    setRefreshError(null);
    setSelectionError(null);
    setRefreshEpoch(0);
  }, [applySnapshot, workPath]);

  useEffect(() => {
    closedRef.current = false;
    return () => {
      closedRef.current = true;
    };
  }, []);

  const reload = useCallback(async () => {
    // A sync that outlived a change of workspace still holds the old reload,
    // which must not open that workspace here.
    if (workPathRef.current !== workPath) return null;
    const identity = paneIdentityRef.current;
    const generation = ++refreshGenerationRef.current;
    if (!workPath || !todaySettings.enabled) {
      applySnapshot(null);
      setLoading(false);
      setRefreshing(false);
      return null;
    }
    const firstLoad = snapshotRef.current === null;
    if (firstLoad) setLoading(true);
    setRefreshing(true);
    setRefreshError(null);
    try {
      const loaded = await todayOpen(
        workPath,
        new Date().toISOString(),
        timezone,
        todaySettings.dayStart,
        todaySettings.sleepStart,
      );
      if (
        identity !== paneIdentityRef.current ||
        generation !== refreshGenerationRef.current
      ) {
        return null;
      }
      applySnapshot(loaded);
      setRefreshEpoch((epoch) => epoch + 1);
      if (rolloverEpoch > appliedRolloverEpochRef.current) {
        appliedRolloverEpochRef.current = rolloverEpoch;
        onRouteChange(resolveRouteForDayState(loaded.dayState));
      }
      return loaded;
    } catch (err) {
      if (
        identity !== paneIdentityRef.current ||
        generation !== refreshGenerationRef.current
      ) {
        return null;
      }
      console.warn("today open failed", err);
      setRefreshError(err instanceof Error ? err.message : String(err));
      // Preserve the last good snapshot. Only the first failed load enters
      // degraded mode.
      if (snapshotRef.current === null) applySnapshot(null);
      return null;
    } finally {
      if (
        identity === paneIdentityRef.current &&
        generation === refreshGenerationRef.current
      ) {
        setLoading(false);
        setRefreshing(false);
      }
    }
  }, [
    workPath,
    todaySettings,
    timezone,
    rolloverEpoch,
    applySnapshot,
    onRouteChange,
  ]);

  // Load on mount/workspace/settings changes. The generation guard ensures a
  // slower prior workspace cannot overwrite the active one.
  useEffect(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    if (refreshRequestEpoch <= appliedRefreshRequestRef.current) return;
    appliedRefreshRequestRef.current = refreshRequestEpoch;
    void reload();
  }, [refreshRequestEpoch, reload]);

  const mutate = useCallback(
    (source: TodayMutation | TodayMutationBuilder): Promise<TodaySnapshot | null> => {
      // A command that outlived a change of workspace still holds the old mutate.
      if (workPathRef.current !== workPath) return Promise.resolve(null);
      const identity = paneIdentityRef.current;
      return new Promise<TodaySnapshot | null>((resolve) => {
        const run = async () => {
          const current = snapshotRef.current;
          if (!workPath || !current || identity !== paneIdentityRef.current) {
            resolve(null);
            return;
          }

          const prepareMutation = (base: TodaySnapshot): TodayMutation | null => {
            const mutation = typeof source === "function" ? source(base) : source;
            return mutation?.type === "setPlan"
              ? {
                  ...mutation,
                  plan: { ...mutation.plan, inputRevision: base.revision },
                }
              : mutation;
          };

          const execute = async (
            base: TodaySnapshot,
            retryOnConflict: boolean,
          ): Promise<TodaySnapshot | null> => {
            const mutation = prepareMutation(base);
            if (!mutation) return null;
            try {
              return await todayMutate(workPath, base.logicalDay, base.revision, mutation);
            } catch (err) {
              if (!retryOnConflict || !isTodayConflict(err)) throw err;
              // The person can go to another workspace before and during the reload.
              const left = () => identity !== paneIdentityRef.current;
              if (left()) return null;
              const fresh = await todayOpen(
                workPath,
                new Date().toISOString(),
                timezone,
                todaySettings.dayStart,
                todaySettings.sleepStart,
              );
              if (left()) return null;
              // The reload can end after the rollover: the edit still goes to its own day.
              if (fresh.logicalDay >= (snapshotRef.current?.logicalDay ?? "")) applySnapshot(fresh);
              return execute(fresh, false);
            }
          };

          try {
            const next = await execute(current, true);
            if (identity === paneIdentityRef.current) {
              // A write that ends after the rollover belongs to the day before.
              if (next && next.logicalDay === snapshotRef.current?.logicalDay) applySnapshot(next);
              if (typeof source !== "function" && source.type === "setCalendarSync") {
                setSelectionError(null);
              }
            }
            resolve(next);
          } catch (err) {
            if (!isTodayConflict(err)) console.warn("today mutate failed", err);
            const unreadable = insertsUnreadable(err);
            if (unreadable && identity === paneIdentityRef.current) setSelectionError(unreadable);
            resolve(null);
          }
        };

        mutationQueueRef.current = mutationQueueRef.current.then(run, run);
      });
    },
    [workPath, timezone, todaySettings, applySnapshot],
  );

  const finalizeSetup = useCallback(
    async (request: TodayFinalizeSetupRequest) => {
      const identity = paneIdentityRef.current;
      if (!workPath || workPathRef.current !== workPath) return null;
      try {
        const outcome = await todayFinalizeSetup(workPath, request);
        // The setup of a day, workspace or Today that was left must not lead to Execute.
        if (
          closedRef.current ||
          identity !== paneIdentityRef.current ||
          outcome.snapshot.logicalDay !== snapshotRef.current?.logicalDay
        ) {
          return null;
        }
        applySnapshot(outcome.snapshot);
        setRefreshError(null);
        return outcome;
      } catch (err) {
        if (!isTodayConflict(err)) console.warn("today finalize setup failed", err);
        else if (!closedRef.current) await reload();
        if (
          identity === paneIdentityRef.current &&
          request.logicalDay === snapshotRef.current?.logicalDay
        ) {
          setRefreshError(err instanceof Error ? err.message : String(err));
        }
        return null;
      }
    },
    [workPath, applySnapshot, reload],
  );

  // Navigation stays immediate, while persistence joins the same serialized
  // mutation queue as autosave and plan edits.
  const handleRouteChange = useCallback(
    (next: TodayRoute) => {
      const available = availableTodayRoute(next, snapshotRef.current?.dayState ?? null);
      onRouteChange(available);
      void mutate({ type: "setRoute", route: available });
    },
    [onRouteChange, mutate],
  );

  // Retired placeholder routes redirect immediately — even in degraded mode
  // (no snapshot), where the pane would otherwise render an empty main area.
  useEffect(() => {
    if (route !== availableRoute) {
      handleRouteChange(availableRoute);
    }
  }, [availableRoute, handleRouteChange, route]);

  const contextValue = useMemo<TodayContextValue>(
    () => ({
      workPath,
      settings: todaySettings,
      timezone,
      defaultCalendar: effectiveSettings.defaultCalendar,
      gwsBinary: effectiveSettings.gwsBinary,
      defaultTaskList: effectiveSettings.defaultTaskList,
      taskListFromWorkspace: effectiveSettings.taskListFromWorkspace,
      snapshot,
      loading,
      refreshing,
      refreshError,
      refreshEpoch,
      mutate,
      selectionError,
      finalizeSetup,
      reload,
    }),
    [
      workPath,
      todaySettings,
      timezone,
      effectiveSettings,
      snapshot,
      loading,
      refreshing,
      refreshError,
      refreshEpoch,
      mutate,
      selectionError,
      finalizeSetup,
      reload,
    ],
  );

  // The execute and calendar screens keep results of runs: a new instance per
  // workspace, so that a result or a late answer never shows beside another one.
  const content = (() => {
    switch (availableRoute) {
      case "prepare":
        return <TodayPrepare onNavigate={handleRouteChange} />;
      case "execute":
        return <TodayExecute key={workPath ?? ""} onNavigate={handleRouteChange} />;
      case "review":
        return <TodayReview onNavigate={handleRouteChange} />;
      case "calendar":
        return <TodayCalendarSyncPanel key={workPath ?? ""} />;
      default:
        // Unreachable: availableTodayRoute only yields planner routes.
        return null;
    }
  })();

  return (
    <TodayContext.Provider value={contextValue}>
      <div
        className="today-pane"
        style={
          {
            "--today-sidebar-width": `${todaySidebarWidth}px`,
          } as CSSProperties
        }
      >
        <TodaySidebar
          route={availableRoute}
          onRouteChange={handleRouteChange}
          onOpenTasksMode={onOpenTasksMode}
          calendarCount={calendarCount}
          inboxCount={inboxCount}
          upcomingCount={upcomingCount}
        />
        <PaneResizeHandle
          label={t("today.layout.resizeSidebar")}
          value={todaySidebarWidth}
          min={TODAY_LAYOUT_LIMITS.todaySidebarWidth.min}
          max={TODAY_LAYOUT_LIMITS.todaySidebarWidth.max}
          defaultValue={TODAY_LAYOUT_LIMITS.todaySidebarWidth.defaultValue}
          onChange={setTodaySidebarWidth}
          onCommit={(value) => onLayoutChange?.({ todaySidebarWidth: value })}
        />
        <div className="today-main">
          {summary ? (
            <TodaySummaryHeader
              key={JSON.stringify([workPath, effectiveSettings.root, effectiveSettings.enabled])}
              workPath={workPath}
              taskRoot={effectiveSettings.root}
              tasksEnabled={effectiveSettings.enabled}
              logicalDay={logicalDay ?? snapshot?.logicalDay}
              refreshRequestEpoch={refreshRequestEpoch}
              {...summary}
            />
          ) : null}
          {content}
        </div>
      </div>
    </TodayContext.Provider>
  );
});
