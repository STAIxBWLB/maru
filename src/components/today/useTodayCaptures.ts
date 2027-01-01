// Maru Today — capture lane state for the Prepare stage. Loads capture
// candidates from local pending inbox items (read-only; no provider fan-out)
// and tracks optimistic session state. Defer/dismiss decisions persist in the
// day snapshot; accepted captures stay reversible plan items until the atomic
// Finish setup command materializes them.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  applyCaptureDecision,
  buildCaptureCandidates,
  partitionCandidates,
} from "../../lib/todayCapture";
import type { CaptureCandidate, CaptureDecision, TodayMutation } from "../../lib/today";
import { dayKey, useToday, type TodayMutationBuilder } from "./todayContext";
import { addDaysIso, planEdit } from "./todayPrepareUtils";

export interface CaptureSessionEntry {
  decision: CaptureDecision;
  deferDate: string | null;
}

const NO_DECISIONS: ReadonlyMap<string, CaptureSessionEntry> = new Map();

export interface TodayCaptures {
  /** All candidates minus session-dismissed ones. */
  visible: CaptureCandidate[];
  /** High-confidence rows (the main list). */
  capture: CaptureCandidate[];
  /** Medium/low-confidence rows (behind the "제안" toggle). */
  suggestions: CaptureCandidate[];
  loading: boolean;
  /** Decisions of the shown day per captureId (absent = keep, the default state). */
  session: ReadonlyMap<string, CaptureSessionEntry>;
  decide: (candidate: CaptureCandidate, decision: CaptureDecision) => Promise<void>;
}

interface UseTodayCapturesArgs {
  /** Called after a persisted decision lands (auto-plan trigger). */
  onChanged: (kind: string) => void;
}

export function useTodayCaptures({ onChanged }: UseTodayCapturesArgs): TodayCaptures {
  const { workPath, snapshot, mutate, refreshEpoch } = useToday();
  const [candidates, setCandidates] = useState<CaptureCandidate[]>([]);
  const [loading, setLoading] = useState(false);
  const shownDay = dayKey(workPath, snapshot?.logicalDay);
  const shownDayRef = useRef(shownDay);
  useEffect(() => {
    shownDayRef.current = shownDay;
  }, [shownDay]);
  const [decided, setDecided] = useState({ day: shownDay, entries: NO_DECISIONS });
  const session = decided.day === shownDay ? decided.entries : NO_DECISIONS;

  useEffect(() => {
    let cancelled = false;
    if (!workPath) {
      setCandidates([]);
      return;
    }
    setLoading(true);
    buildCaptureCandidates({ workPath })
      .then((list) => {
        if (!cancelled) setCandidates(list);
      })
      .catch(() => {
        if (!cancelled) setCandidates([]);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [workPath, refreshEpoch]);

  const visible = useMemo(() => {
    const decisions = snapshot?.captureDecisions ?? {};
    return candidates.filter((candidate) => {
      const local = session.get(candidate.captureId);
      if (local?.decision === "dismiss") return false;
      const persisted = decisions[candidate.captureId];
      if (!persisted) return true;
      if (persisted.decision === "dismissed" || persisted.decision === "materialized") {
        return false;
      }
      if (persisted.decision === "deferred") {
        return Boolean(
          persisted.deferDate &&
            snapshot?.logicalDay &&
            persisted.deferDate <= snapshot.logicalDay,
        );
      }
      return true;
    });
  }, [candidates, session, snapshot]);
  const { capture, suggestions } = useMemo(() => partitionCandidates(visible), [visible]);

  const decide = useCallback(
    async (candidate: CaptureCandidate, decision: CaptureDecision) => {
      if (!snapshot) return;
      const { logicalDay } = snapshot;
      const deferDate = decision === "defer" ? addDaysIso(logicalDay, 1) : null;
      let change: TodayMutation | TodayMutationBuilder;
      if (decision === "addToToday") {
        // Plan edit only — this must NOT create task notes or external
        // calendar events (those stay behind Finish setup / explicit opt-in).
        change = planEdit(
          logicalDay,
          (plan) => applyCaptureDecision({ plan, candidate, decision }).plan,
        );
      } else if (decision === "defer") {
        if (!deferDate) return;
        // Tomorrow is counted from this day, so the next day must not take it.
        change = (day) =>
          day.logicalDay === logicalDay
            ? {
                type: "setCaptureDecision",
                captureId: candidate.captureId,
                decision: "deferred",
                deferDate,
              }
            : null;
      } else if (decision === "dismiss") {
        change = {
          type: "setCaptureDecision",
          captureId: candidate.captureId,
          decision: "dismissed",
        };
      } else {
        // keep / edit: keep is the default state; edits happen after the task is
        // materialized, so no separate capture editor is advertised here.
        return;
      }
      const next = await mutate(change);
      // Another workspace or day can list the same capture.
      if (!next || shownDayRef.current !== shownDay) return;
      setDecided((prev) => ({
        day: shownDay,
        entries: new Map(prev.day === shownDay ? prev.entries : []).set(candidate.captureId, {
          decision,
          deferDate,
        }),
      }));
      onChanged("capture");
    },
    [snapshot, shownDay, mutate, onChanged],
  );

  return useMemo(
    () => ({ visible, capture, suggestions, loading, session, decide }),
    [visible, capture, suggestions, loading, session, decide],
  );
}
