// The Google sync panel of Today, per workspace. A run outlives the panel: the
// person can leave Today or change the workspace while Google answers, so what
// a run did, and that it still runs, is kept here and not in the component.

import { useCallback, useSyncExternalStore } from "react";
import type { RefusedInsert, UnfinishedRequest, WebActionsOutcome } from "./today";

/** What the last run did. */
export interface SyncRun {
  control: "retry" | "refresh" | "apply";
  /** The time the run was started with, which its own writes carry. */
  at: string;
  /** The run stopped with this error. */
  error?: string;
  /** Where an apply stopped before it could ask; nothing was sent. "apply": some
   *  web changes may be applied already. "list": its requests could not be read. */
  stoppedAt?: "apply" | "list";
  /** New items Google refused for good: their rows are gone. */
  refused: RefusedInsert[];
  drained: number;
  /** Every chosen request the run did not finish. */
  unfinished: UnfinishedRequest[];
}

export interface SyncResult {
  run: SyncRun | null;
  webOutcome: WebActionsOutcome | null;
  /** The apply could not take over the Top lane of the web. */
  topProblem: "conflict" | { reason: string } | null;
  repairResult: "success" | "error" | null;
}

export interface SyncState extends SyncResult {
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
const IDLE: SyncState = { ...NO_RESULT, busy: false, changes: 0 };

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
