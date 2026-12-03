const listeners = new Set<(key: string) => void>();

export function clearedSkillRunsKey(workPath: string | null): string {
  return `maru:skill-runs:cleared:${workPath ?? "no-workspace"}`;
}

export function subscribeClearedSkillRuns(listener: (key: string) => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function readClearedRunIds(key: string): Set<string> {
  if (typeof window === "undefined") return new Set();
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return new Set();
    const parsed = JSON.parse(raw);
    return new Set(Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === "string") : []);
  } catch {
    return new Set();
  }
}

export function writeClearedRunIds(key: string, ids: Set<string>) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(key, JSON.stringify([...ids].slice(-250)));
    for (const listener of listeners) listener(key);
  } catch {
    // Best-effort UI state only.
  }
}
