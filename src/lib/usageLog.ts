import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";
import { invokeE2EOverride } from "./e2eInvoke";

interface UsageIncrement {
  day: string;
  surface: string;
  count: number;
}

const DEBOUNCE_MS = 400;

function localDay(date: Date): string {
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${date.getFullYear()}-${month}-${day}`;
}

async function writeUsage(workPath: string, increments: UsageIncrement[]): Promise<void> {
  if (typeof window === "undefined") return;
  if (window.__TAURI_INTERNALS__) {
    await invoke("usage_record", { workPath, increments });
  } else {
    await invokeE2EOverride("usage_record", { workPath, increments });
  }
}

export function createUsageLog(write = writeUsage, now = () => new Date()) {
  const pending = new Map<string, Map<string, Map<string, UsageIncrement>>>();
  let timer: ReturnType<typeof setTimeout> | undefined;

  function flush() {
    timer = undefined;
    const workspaces = [...pending];
    pending.clear();
    for (const [workPath, months] of workspaces) {
      for (const increments of months.values()) {
        // This best-effort count does not block the surface or retry a write
        // with an unknown outcome.
        void write(workPath, [...increments.values()]).catch(() => {});
      }
    }
  }

  return (workPath: string | null | undefined, surface: string) => {
    if (!workPath) return;
    const day = localDay(now());
    const month = day.slice(0, 7);
    const months = pending.get(workPath) ?? new Map<string, Map<string, UsageIncrement>>();
    pending.set(workPath, months);
    const increments = months.get(month) ?? new Map<string, UsageIncrement>();
    months.set(month, increments);
    const key = `${day}:${surface}`;
    const count = Math.min((increments.get(key)?.count ?? 0) + 1, 0xffffffff);
    increments.set(key, { day, surface, count });
    if (timer !== undefined) clearTimeout(timer);
    timer = setTimeout(flush, DEBOUNCE_MS);
  };
}

export const recordSurfaceOpen = createUsageLog();

/** Record a surface transition or remount once. Workspace or tab changes
 * cannot reopen an already active surface. */
export function useSurfaceOpen(workPath: string | null | undefined, surface: string | null) {
  const active = useRef<{ surface: string | null; recorded: boolean }>({ surface: null, recorded: false });
  useEffect(() => {
    if (active.current.surface !== surface) {
      active.current = { surface, recorded: false };
    }
    if (!workPath || !surface || active.current.recorded) return;
    active.current.recorded = true;
    recordSurfaceOpen(workPath, surface);
  }, [workPath, surface]);
}
