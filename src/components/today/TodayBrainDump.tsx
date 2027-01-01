// Maru Today — Prepare panel: brain dump editor. Autosaves (debounced) into
// the day snapshot, hard-caps at 2000 chars, runs the planner on demand, and
// hosts the Undo affordance with its availability state.

import { Info, RotateCcw, Sparkles } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createDebouncedSaver } from "../../lib/debouncedSave";
import { reportTeardownSaveFailure, useTeardownFlush } from "../../lib/teardownSave";
import { useTranslation } from "../../lib/i18n";
import { useToday } from "./todayContext";

const MAX_BRAIN_DUMP_CHARS = 2000;
const AUTOSAVE_DEBOUNCE_MS = 800;

type SaveStatus = "idle" | "saving" | "saved" | "planning" | "planned";

/** A scheduled brain-dump edit paired with the workPath active when it was
 *  scheduled (review finding #5) — a schedule-time snapshot, not the live
 *  render's workPath, so a workspace switch mid-debounce can be told apart
 *  from a genuine save failure at drain time. */
interface BrainDumpSaveValue {
  text: string;
  workPath: string;
  /** The logical day at schedule time, for the recovery file name; the live
   *  snapshot can belong to another workspace by the time this drains. */
  logicalDay: string;
}

const dayKey = (workPath: string | null, logicalDay = "") => `${workPath ?? ""}\n${logicalDay}`;

function brainDumpRecoveryTarget(value: BrainDumpSaveValue) {
  return {
    workPath: value.workPath,
    filePath: `today-brain-dump-${value.logicalDay}.txt`,
    content: value.text,
  };
}

interface TodayBrainDumpProps {
  /** True while a plan run (manual or auto) is in flight. */
  planning: boolean;
  /** Item count adjusted by the last auto-applied plan (transient). */
  lastDiffCount: number | null;
  /** Manual "자동 계획 만들기" run. */
  onAutoPlan: () => void;
  /** Called after a brain-dump autosave lands (auto-plan trigger). */
  onSaved: () => void;
  /** Register a flush hook so Finish/Quick skip can persist the typed tail
   *  before the atomic finalize command reads the snapshot revision. */
  onRegisterFlush?: (flush: () => Promise<void>) => () => void;
}

export function TodayBrainDump({
  planning,
  lastDiffCount,
  onAutoPlan,
  onSaved,
  onRegisterFlush,
}: TodayBrainDumpProps) {
  const { t } = useTranslation();
  const { workPath, snapshot, mutate } = useToday();

  const [text, setText] = useState(snapshot?.brainDump ?? "");
  const [status, setStatus] = useState<SaveStatus>("idle");
  // Nothing to undo until a mutation lands in this session.
  const [undoAvailable, setUndoAvailable] = useState(false);
  const lastSavedRef = useRef(snapshot?.brainDump ?? "");

  // External snapshot changes (undo, conflict reload, planner) resync the
  // editor — but not our own in-flight saves, which would clobber typing.
  // Another workspace or day always brings its own text, also when both saved
  // texts are the same: unsaved typing belongs to the one it was typed in.
  const snapshotBrainDump = snapshot?.brainDump ?? "";
  const shownDay = dayKey(workPath, snapshot?.logicalDay);
  const shownDayRef = useRef(shownDay);
  useEffect(() => {
    const otherDay = shownDay !== shownDayRef.current;
    if (otherDay) {
      shownDayRef.current = shownDay;
      setStatus("idle");
      setUndoAvailable(false);
    }
    if (otherDay || snapshotBrainDump !== lastSavedRef.current) {
      lastSavedRef.current = snapshotBrainDump;
      setText(snapshotBrainDump);
    }
  }, [snapshotBrainDump, shownDay]);

  // A freshly auto-applied plan is itself undoable.
  useEffect(() => {
    if (lastDiffCount !== null) setUndoAvailable(true);
  }, [lastDiffCount]);

  // Manual plan run finished → transient "planned" status.
  const wasPlanningRef = useRef(false);
  useEffect(() => {
    if (wasPlanningRef.current && !planning) {
      setStatus("planned");
    }
    wasPlanningRef.current = planning;
  }, [planning]);

  const save = useCallback(
    async (value: BrainDumpSaveValue) => {
      // An edit is written only into the workspace and the day it was typed
      // in (review finding #5). `mutate` can write only to the workspace on
      // the screen, and its retry after a conflict can meet the next day.
      // Any other end keeps the text as a recovery copy in its own workspace,
      // with the usual notice (#369, #381). Awaited so that a quit flush does
      // not report clean before the copy is written.
      let reason = "today.prepare.braindump.workspaceChanged";
      if (value.workPath === workPath) {
        reason = "today.prepare.braindump.saveFailed";
        setStatus("saving");
        const next = await mutate((day) => {
          if (day.logicalDay === value.logicalDay) {
            return { type: "setBrainDump", brainDump: value.text };
          }
          reason = "today.prepare.braindump.dayChanged";
          return null;
        });
        if (next) {
          // Saved, but the editor shows another workspace or day by now.
          if (dayKey(value.workPath, value.logicalDay) !== shownDayRef.current) return;
          lastSavedRef.current = value.text;
          setStatus("saved");
          setUndoAvailable(true);
          onSaved();
          return;
        }
      }
      setStatus("idle");
      // mutate() logs the underlying error and resolves null, so the notice
      // can only say that Today did not take the edit (#373).
      const failure = new Error(t(reason));
      const recovered = await reportTeardownSaveFailure(
        brainDumpRecoveryTarget(value),
        failure,
        t,
      );
      // If the copy itself failed (disk full, .maru/recovery unwritable), the
      // saver's pending slot is the last copy of the text, so rethrow to keep
      // the value pending: a later flush or the teardown settle tries again,
      // and the quit flush reports failed instead of clean over lost text.
      if (!recovered) throw failure;
    },
    [mutate, onSaved, workPath, t],
  );

  // ref-indirection so the saver's stable save callback always calls the
  // latest `save` without recreating the saver every render.
  const saveRef = useRef(save);
  useEffect(() => {
    saveRef.current = save;
  }, [save]);
  // One saver per mount, workspace and day, so that new typing cannot replace
  // an edit of another day that still waits. Leaving either performs the
  // pending save instead of only cancelling it (D-01, REL-02). Each scheduled
  // value carries its own workPath (review finding #5): a schedule-time
  // snapshot, not the live render's workPath, so both the save-vs-skip check
  // above and the teardown describe() below stay bound to the workspace this
  // edit actually belongs to.
  const saver = useMemo(
    () =>
      createDebouncedSaver<BrainDumpSaveValue>(
        (value) => saveRef.current(value),
        AUTOSAVE_DEBOUNCE_MS,
      ),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- a new day gets its own saver
    [shownDay],
  );
  useTeardownFlush(saver, brainDumpRecoveryTarget, t);

  const handleChange = (value: string) => {
    // Code-point cap: String.slice counts UTF-16 units and can split a
    // surrogate pair on paste-truncate.
    const capped =
      value.length > MAX_BRAIN_DUMP_CHARS
        ? [...value].slice(0, MAX_BRAIN_DUMP_CHARS).join("")
        : value;
    setText(capped);
    setStatus("idle");
    if (workPath && snapshot) {
      saver.schedule({ text: capped, workPath, logicalDay: snapshot.logicalDay });
    }
  };

  useEffect(() => onRegisterFlush?.(() => saver.flush()), [onRegisterFlush, saver]);

  const handleUndo = async () => {
    saver.cancel(); // undo supersedes any unsaved typing
    const next = await mutate({ type: "undo" });
    // The backend returns today_undo_unavailable for a second undo in a row;
    // a null result here means the undo stack was empty.
    setUndoAvailable(false);
    if (next) setStatus("idle");
  };

  const statusText = (() => {
    if (planning) return t("today.prepare.braindump.planning");
    switch (status) {
      case "saving":
        return t("today.prepare.braindump.saving");
      case "saved":
        return t("today.prepare.braindump.saved");
      case "planned":
        return t("today.prepare.braindump.planned");
      default:
        return "";
    }
  })();

  const undoDisabled = !undoAvailable || !snapshot;

  return (
    <section className="today-panel today-panel-braindump" data-today-section="braindump">
      <header className="today-panel-header">
        <h3 className="today-panel-title">{t("today.panel.braindump.title")}</h3>
        <Info size={14} strokeWidth={1.9} className="today-panel-info" aria-hidden="true" />
      </header>
      <p className="today-panel-hint">{t("today.panel.braindump.hint")}</p>
      <div className="today-panel-body">
        <textarea
          className="today-braindump-textarea"
          value={text}
          onChange={(event) => handleChange(event.target.value)}
          placeholder={t("today.prepare.braindump.placeholder")}
          aria-label={t("today.panel.braindump.title")}
          maxLength={MAX_BRAIN_DUMP_CHARS}
          disabled={!snapshot}
        />
        <div className="today-braindump-meta">
          <span className="today-braindump-status" role="status">
            {statusText}
          </span>
          <span className="today-braindump-counter">
            {t("today.prepare.braindump.counter", {
              count: text.length,
              max: MAX_BRAIN_DUMP_CHARS,
            })}
          </span>
        </div>
        <div className="today-braindump-actions">
          <button
            type="button"
            className="today-button-primary"
            onClick={onAutoPlan}
            disabled={!snapshot || planning}
          >
            <Sparkles size={14} strokeWidth={1.9} aria-hidden="true" />
            {t("today.prepare.braindump.autoPlan")}
          </button>
        </div>
        <footer className="today-braindump-footer">
          <span className="today-braindump-hint">{t("today.prepare.braindump.undoHint")}</span>
          {lastDiffCount !== null ? (
            <span className="today-diff-summary" role="status">
              {t("today.prepare.diffSummary", { count: lastDiffCount })}
            </span>
          ) : null}
          <button
            type="button"
            className="today-button-ghost"
            onClick={() => void handleUndo()}
            disabled={undoDisabled}
            title={undoDisabled ? t("today.prepare.braindump.undoUnavailable") : undefined}
          >
            <RotateCcw size={13} strokeWidth={1.9} aria-hidden="true" />
            {t("today.prepare.braindump.undo")}
          </button>
        </footer>
      </div>
    </section>
  );
}
