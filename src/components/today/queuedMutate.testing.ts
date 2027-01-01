// Test stand-in for the write queue of TodayPane: one write at a time, and a
// builder gets the newest snapshot. The backend mock sees only finished
// mutations; a builder that returns null never reaches it.

import type { TodayMutation, TodaySnapshot } from "../../lib/today";
import type { TodayContextValue } from "./todayContext";

export type BackendMutate = (mutation: TodayMutation) => Promise<TodaySnapshot | null>;

export function queuedMutate(
  start: TodaySnapshot | null,
  backend: BackendMutate,
): { mutate: TodayContextValue["mutate"]; shown: (next: TodaySnapshot | null, otherWorkspace?: boolean) => void } {
  let current = start;
  let tail: Promise<unknown> = Promise.resolve();
  return {
    shown: (next, otherWorkspace) => {
      current = next;
      if (otherWorkspace) tail = Promise.resolve();
    },
    mutate: (source) => {
      const run = tail.then(async () => {
        const mutation = typeof source === "function" ? current && source(current) : source;
        if (!mutation) return null;
        const next = await backend(mutation);
        if (next) current = next;
        return next;
      });
      tail = run.catch(() => undefined);
      return run;
    },
  };
}
