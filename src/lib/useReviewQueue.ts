import { clearedSkillRunsKey, subscribeClearedSkillRuns } from "./clearedSkillRuns";
import { useEffect, useSyncExternalStore } from "react";
import { isTauri } from "./api";
import { listen } from "@tauri-apps/api/event";
import type { MissionRecord } from "./types";
import { loadReviewSources, reviewSources, type ReviewSource, type ReviewSourceResult } from "./reviewQueue";

type Results = Partial<Record<ReviewSource, ReviewSourceResult>>;

const EMPTY: Results = {};
const listeners = new Set<() => void>();
let snapshot: { workPath: string; results: Results } | null = null;
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export function useReviewQueueResults(workPath: string | null): Results {
  return useSyncExternalStore(subscribe, () => snapshot?.workPath === workPath ? snapshot.results : EMPTY);
}

export function ReviewQueueLifecycle({ workPath, mode, draftsWorkPath }: {
  workPath: string | null; mode: string; draftsWorkPath: string | null;
}) {
  const visible = mode === "review";
  useEffect(() => {
    if (!workPath) return;
    let stopped = false;
    const generations = new Map<ReviewSource, number>();
    const timers = new Map<ReviewSource, ReturnType<typeof setTimeout>>();
    const statuses = new Map<string, MissionRecord["status"]>();
    const load = (source: ReviewSource) => {
      const request = (generations.get(source) ?? 0) + 1;
      generations.set(source, request);
      void loadReviewSources(workPath, (source, result) => {
        if (stopped || request !== generations.get(source)) return;
        snapshot = { workPath, results: { ...(snapshot?.workPath === workPath ? snapshot.results : {}), [source]: result } };
        for (const listener of listeners) listener();
      }, [source], draftsWorkPath);
    };
    const schedule = (source: ReviewSource) => {
      if (stopped) return;
      clearTimeout(timers.get(source));
      timers.set(source, setTimeout(() => load(source), 200));
    };
    const refresh = () => reviewSources.forEach(schedule);
    reviewSources.forEach(load);
    // Jobs and meetings have no change event; the Inbox watcher runs in Inbox mode.
    const interval = visible ? setInterval(() => {
      load("inbox");
      load("jobs");
      load("meetings");
      load("vaultProposal");
    }, 30_000) : undefined;
    window.addEventListener("focus", refresh);
    const unlistenClears = subscribeClearedSkillRuns((key) => {
      if (key === clearedSkillRunsKey(workPath)) load("runs");
    });
    const subscriptions = isTauri() ? [
      listen("inbox://file_events", () => schedule("inbox")),
      listen("drafts://changed", () => schedule("drafts")),
      listen<MissionRecord>("ai://mission_update", ({ payload }) => {
        if (statuses.get(payload.id) === payload.status) return;
        statuses.set(payload.id, payload.status);
        schedule("runs");
      }),
    ].map((subscription) => subscription.catch(() => null)) : [];
    return () => {
      stopped = true;
      for (const timer of timers.values()) clearTimeout(timer);
      clearInterval(interval);
      window.removeEventListener("focus", refresh);
      unlistenClears();
      for (const subscription of subscriptions) void subscription.then((unlisten) => unlisten?.());
    };
  }, [workPath, visible, draftsWorkPath]);
  return null;
}
