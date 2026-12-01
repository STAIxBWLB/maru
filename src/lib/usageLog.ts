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

/** Record committed activations, including a workspace change. The ref also
 * keeps development Strict Mode's effect replay from counting twice. */
export function useSurfaceOpen(workPath: string | null | undefined, surface: string | null) {
  const previous = useRef<{ workPath: string; surface: string } | null>(null);
  useEffect(() => {
    if (!workPath || !surface) {
      previous.current = null;
      return;
    }
    if (previous.current?.workPath === workPath && previous.current.surface === surface) return;
    previous.current = { workPath, surface };
    recordSurfaceOpen(workPath, surface);
  }, [workPath, surface]);
}
