import { useSyncExternalStore } from "react";
import type { InboxEntry } from "./types";
import type { ReviewTarget } from "./reviewQueue";

interface ReviewRequest {
  workPath: string;
  target: ReviewTarget;
  inboxScanEntries?: InboxEntry[];
}

let current: ReviewRequest | null = null;
const listeners = new Set<() => void>();

function publish(request: ReviewRequest | null) {
  current = request;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function vaultProposalRoute(vaultId: string, proposalId: string): string {
  const params = new URLSearchParams({ vault: vaultId, id: proposalId });
  return `/#/local/vmem/proposals?${params}`;
}

export function ajobJobRoute(jobId: string, workspaceId: string): string {
  return `/#/local/ajob/jobs?${new URLSearchParams({ id: jobId, workspaceId })}`;
}

export function requestReviewTarget(workPath: string, target: ReviewTarget) {
  publish({ workPath, target });
}

export function useReviewTarget<K extends ReviewTarget["mode"]>(
  workPath: string | null | undefined,
  mode: K,
): (ReviewRequest & { target: Extract<ReviewTarget, { mode: K }> }) | null {
  const request = useSyncExternalStore(subscribe, () => current);
  if (!request || request.target.mode !== mode || (workPath !== undefined && request.workPath !== workPath)) return null;
  return request as ReviewRequest & { target: Extract<ReviewTarget, { mode: K }> };
}

export function consumeReviewTarget(request: ReviewRequest) {
  if (request === current) publish(null);
}


export function pendingInboxReviewTarget(workPath: string): ReviewRequest | null {
  return current?.workPath === workPath && current.target.mode === "inbox"
    ? current : null;
}

export function completeInboxReviewScan(request: ReviewRequest | null, entries: InboxEntry[]) {
  if (request && request === current) publish({ ...request, inboxScanEntries: entries });
}
