import { useSyncExternalStore } from "react";
import type { VaultEntry } from "./types";

export type ProjectTarget =
  | { mode: "tasks" | "meetings"; relPath: string }
  | { mode: "pkm"; entry: VaultEntry }
  | { mode: "files"; relPath: string };

interface ProjectLocation {
  mode: "tasks" | "meetings";
  workPath: string;
  relPath: string;
}

let current: ProjectLocation | null = null;
const listeners = new Set<() => void>();
function publish(location: ProjectLocation | null) {
  current = location;
  for (const listener of listeners) listener();
}
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export function requestProjectLocation(location: ProjectLocation) {
  publish(location);
}
export function useProjectLocation(workPath: string | null, mode: ProjectLocation["mode"]): ProjectLocation | null {
  const location = useSyncExternalStore(subscribe, () => current);
  return location?.workPath === workPath && location?.mode === mode ? location : null;
}
export function consumeProjectLocation(location: ProjectLocation) {
  if (location === current) publish(null);
}
