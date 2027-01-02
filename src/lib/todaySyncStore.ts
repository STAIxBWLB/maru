// The Google sync panel of Today, per workspace. A run outlives the panel: the
// person can leave Today or change the workspace while Google answers, so what
// a run did, and that it still runs, is kept here and not in the component.

import { useCallback, useSyncExternalStore } from "react";
import type {
  OutboxListing,
  RefusedInsert,
  UnfinishedRequest,
  WebActionsOutcome,
} from "./today";

/** What the last run did. */
export interface SyncRun {
  control: "retry" | "refresh" | "apply";
  /** The time the run was started with, which its own writes carry. */
  at: string;
  /** The run stopped with this error. */
  error?: string;
  /** The apply of web changes stopped here and sent nothing. Some of them may be
   *  applied already. */
  applyStopped?: boolean;
  /** New items Google refused for good: their rows are gone. */
  refused: RefusedInsert[];
  drained: number;
  /** Every chosen request the run did not finish. */
  unfinished: UnfinishedRequest[];
  /** What became of an unfinished request since. `sending`: another process sends
   *  it, and the answer of this run stays. `ended`: that answer is out of date, also
   *  when the request is sent once more. */
  later?: Record<string, "sending" | "ended">;
}

export interface SyncResult {
  run: SyncRun | null;
  webOutcome: WebActionsOutcome | null;
  /** The apply could not take over the Top lane of the web. */
  topProblem: "conflict" | { reason: string } | null;
  repairResult: "success" | { error: string } | null;
}

export interface SyncState extends SyncResult {
  /** Why an apply could not list all of its requests. Not a part of the last
   *  result: another run does not read them, so it stays until the next apply
   *  or until "Refresh all" has read the list. */
  listProblem: string | null;
  /** One run at a time, also after the panel was closed and opened again. */
  busy: boolean;
  /** Counts what may have changed the requests, as a finished run or a queued
   *  request does. Every open list of them reads again. */
  changes: number;
}

const NO_RESULT: SyncResult = {
  run: null,
  webOutcome: null,
  topProblem: null,
  repairResult: null,
};
const IDLE: SyncState = { ...NO_RESULT, listProblem: null, busy: false, changes: 0 };

const states = new Map<string, SyncState>();
const listeners = new Set<() => void>();

const stateOf = (workPath: string) => states.get(workPath) ?? IDLE;

export function updateSync(workPath: string, patch: Partial<SyncState>): void {
  states.set(workPath, { ...stateOf(workPath), ...patch });
  listeners.forEach((listener) => listener());
}

/** Take the workspace for one operation. The last result stays on the screen. */
export function claimSync(workPath: string): boolean {
  if (stateOf(workPath).busy) return false;
  updateSync(workPath, { busy: true });
  return true;
}

/** Take the workspace for a run, which clears the last result. */
export function startSyncRun(workPath: string): boolean {
  if (!claimSync(workPath)) return false;
  updateSync(workPath, NO_RESULT);
  return true;
}

export function releaseSync(workPath: string): void {
  updateSync(workPath, { busy: false });
}

export function finishSyncRun(workPath: string, result: Partial<SyncResult> = {}): void {
  updateSync(workPath, { ...result, busy: false });
  requestsChanged(workPath);
}

/** Compare the last run with a later list of the requests. The run's own writes
 *  carry its start time. */
export function followRequests(workPath: string, listing: OutboxListing): void {
  const { run } = stateOf(workPath);
  if (!run) return;
  const later = { ...run.later };
  for (const { id, otherSync } of run.unfinished) {
    if (later[id] === "ended") continue;
    const record = listing.records.find((row) => row.id === id);
    if (!record) {
      // A sent request can lose its file. One that cannot be read is no such case.
      const unread = listing.unreadable.some(({ file }) => file.endsWith(`${id}.json`));
      if (later[id] && !unread) later[id] = "ended";
      continue;
    }
    const age = Date.parse(record.updatedAt) - Date.parse(run.at);
    if (record.status !== "syncing") {
      if (later[id] || age > 0 || record.status === "synced") later[id] = "ended";
    } else if (age > 0 || otherSync || (age < 0 && !listing.unchecked)) {
      later[id] = "sending";
    }
  }
  if (run.unfinished.some(({ id }) => later[id] !== run.later?.[id])) {
    updateSync(workPath, { run: { ...run, later } });
  }
}

/** Call this after anything that can queue, send or end a request. */
export function requestsChanged(workPath: string): void {
  updateSync(workPath, { changes: stateOf(workPath).changes + 1 });
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useSyncState(workPath: string | null): SyncState {
  return useSyncExternalStore(
    subscribe,
    useCallback(() => (workPath ? stateOf(workPath) : IDLE), [workPath]),
  );
}

export function resetSyncStateForTests(): void {
  states.clear();
}
