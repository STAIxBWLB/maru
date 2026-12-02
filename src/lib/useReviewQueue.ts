import { useEffect, useSyncExternalStore } from "react";
import { isTauri } from "./api";
import { listen } from "@tauri-apps/api/event";
import { loadReviewSources, type ReviewSource, type ReviewSourceResult } from "./reviewQueue";

type Results = Partial<Record<ReviewSource, ReviewSourceResult>>;
const events = ["inbox://file_events", "drafts://changed", "ai://mission_update"];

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

export function ReviewQueueLifecycle({ workPath, mode }: { workPath: string | null; mode: string }) {
  const visible = mode === "review";
  useEffect(() => {
    if (!workPath) return;
    let stopped = false;
    let generation = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const load = () => {
      const request = ++generation;
      void loadReviewSources(workPath, (source, result) => {
        if (stopped || request !== generation) return;
        snapshot = { workPath, results: { ...(snapshot?.workPath === workPath ? snapshot.results : {}), [source]: result } };
        for (const listener of listeners) listener();
      });
    };
    const refresh = () => {
      clearTimeout(timer);
      timer = setTimeout(load, 200);
    };
    load();
    // Jobs and meeting source sessions have no change event. While the queue
    // is visible, refresh their snapshots along with the watched sources.
    const interval = visible ? setInterval(load, 30_000) : undefined;
    window.addEventListener("focus", refresh);
    const subscriptions = isTauri() ? events.map((event) => listen(event, refresh).catch(() => null)) : [];
    return () => {
      stopped = true;
      clearTimeout(timer);
      clearInterval(interval);
      window.removeEventListener("focus", refresh);
      for (const subscription of subscriptions) void subscription.then((unlisten) => unlisten?.());
    };
  }, [workPath, visible]);
  return null;
}
