import { useSyncExternalStore } from "react";
import type { InboxDecisionOutcome } from "./types";

/** What the review of one run has done. The output of the run still lists every
 *  item, and the panel unmounts when the person opens another tab (#814). */
export interface InboxRunResult {
  /** Items that have left the pending folder, by `itemDir`. */
  gone: ReadonlyMap<string, InboxDecisionOutcome["decision"] | "missing">;
  applying: boolean;
  finished: boolean;
}

const NOTHING: InboxRunResult = { gone: new Map(), applying: false, finished: false };
let results: ReadonlyMap<string, InboxRunResult> = new Map();
const subscribers = new Set<() => void>();

export function getInboxRunResult(runId: string): InboxRunResult {
  return results.get(runId) ?? NOTHING;
}

export function updateInboxRunResult(
  runId: string,
  patch: Partial<InboxRunResult>,
): void {
  const next = { ...getInboxRunResult(runId), ...patch };
  results = new Map(results).set(runId, next);
  for (const subscriber of subscribers) subscriber();
}

export function addInboxRunOutcomes(
  runId: string,
  outcomes: readonly InboxDecisionOutcome[],
): void {
  const gone = new Map(getInboxRunResult(runId).gone);
  for (const outcome of outcomes) {
    if (outcome.ok) gone.set(outcome.id, outcome.decision);
    // Another program has filed it, or Maru did before a restart.
    else if (outcome.error === "inbox_item_missing") gone.set(outcome.id, "missing");
  }
  updateInboxRunResult(runId, { gone });
}

function subscribe(subscriber: () => void): () => void {
  subscribers.add(subscriber);
  return () => {
    subscribers.delete(subscriber);
  };
}

/** Renders again when a result changes; read it with `getInboxRunResult`. */
export function useInboxRunResults(): ReadonlyMap<string, InboxRunResult> {
  return useSyncExternalStore(
    subscribe,
    () => results,
    () => results,
  );
}
