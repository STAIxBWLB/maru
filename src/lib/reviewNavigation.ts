import { useSyncExternalStore } from "react";
import type { ReviewTarget } from "./reviewQueue";

interface ReviewRequest {
  workPath: string;
  target: ReviewTarget;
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
