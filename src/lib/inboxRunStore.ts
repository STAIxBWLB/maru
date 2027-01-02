import { useSyncExternalStore } from "react";
import type { InboxItemDecision } from "./inboxReview";
import type { InboxDecisionOutcome } from "./types";

/** The review of one run: what the person decided and what was done. The output of
 *  the run has only its proposals, still lists every item, and the panel unmounts
 *  when the person opens another tab (#814). */
export interface InboxRunResult {
  /** Items that the person decided or edited, by `keyOf`. */
  decisions: ReadonlyMap<string, InboxItemDecision>;
  /** Items that have left the pending folder, by `itemDir`. */
  gone: ReadonlyMap<string, InboxDecisionOutcome["decision"] | "missing">;
  applying: boolean;
  finished: boolean;
}

/** A run can name two items the same. */
const keyOf = (item: InboxItemDecision) => `${item.id}\n${item.itemDir}`;

const NOTHING: InboxRunResult = { decisions: new Map(), gone: new Map(), applying: false, finished: false };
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

/** The items of a review as the person left them. A finished run shows all of them
 *  until its review is opened again with items left. */
export function inboxRunDecisions(
  result: InboxRunResult,
  proposals: readonly InboxItemDecision[],
): InboxItemDecision[] {
  return proposals
    .filter((item) => result.finished || !result.gone.has(item.itemDir))
    .map((item) => result.decisions.get(keyOf(item)) ?? item);
}

export function editInboxRunDecisions(
  runId: string,
  items: readonly InboxItemDecision[],
  patch: Partial<InboxItemDecision>,
): void {
  const decisions = new Map(getInboxRunResult(runId).decisions);
  for (const item of items) decisions.set(keyOf(item), { ...item, ...patch });
  updateInboxRunResult(runId, { decisions });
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
