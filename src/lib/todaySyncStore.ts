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
  /** Why it could not use the send lock; several reasons can contain this text. */
  lockProblem?: string;
  /** What became of an unfinished request since. The time of a send by another
   *  process: the answer of this run stays until that ends. `null`: the answer is out
   *  of date, also when the request is sent once more. */
  later?: Record<string, string | null>;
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
  // A list that was asked for before this end can show the requests as they were.
  lastRead.set(workPath, nextRead());
  updateSync(workPath, { ...result, busy: false });
  requestsChanged(workPath);
}

/** Reads of the list, in the order they were asked for, also those of a panel that
 *  was closed meanwhile. */
let reads = 0;
const lastRead = new Map<string, number>();
export const nextRead = (): number => ++reads;

/** Compare the last run with the list of this later read. Each request of a run says
 *  how the run left its row, so any other state is the work of something else. */
export function followRequests(workPath: string, listing: OutboxListing, read: number): void {
  const { run } = stateOf(workPath);
  if (!run || read < (lastRead.get(workPath) ?? 0)) return;
  lastRead.set(workPath, read);
  const later = { ...run.later };
  for (const entry of run.unfinished) {
    const { id } = entry;
    const sending = later[id];
    if (sending === null) continue;
    const record = listing.records.find((row) => row.id === id);
    if (!record) {
      // Something ended the request, unless its file is only damaged. One that the
      // run did not find either keeps the answer, which says so.
      const unread = listing.unreadable.some(({ file }) => file.endsWith(`${id}.json`));
      if (entry.updatedAt && !unread) later[id] = null;
      continue;
    }
    const at = record.updatedAt;
    const age = Date.parse(at) - Date.parse(run.at);
    const own = age === 0;
    // Without the state of the row only a later change is a sure one.
    const asLeft = own || (entry.updatedAt ? at === entry.updatedAt : age < 0);
    if (record.status !== "syncing") {
      if (sending || !asLeft || record.status === "synced") later[id] = null;
    } else if (sending ? sending !== at : record.attempts > (entry.attempts ?? record.attempts)) {
      // Another send: the one before it has ended.
      later[id] = null;
    } else if (!asLeft || entry.otherSync || (!own && !listing.unchecked)) {
      later[id] = at;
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
  lastRead.clear();
}
