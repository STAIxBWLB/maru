// Shared task detail form: title/status/project/priority/due/calendar range/
// estimate fields + markdown body editor, with pristine-draft dirty tracking
// and save/reset actions. Extracted from TaskDetailDrawer so the Today task
// sheet can render the exact same controls without forking the form.

import "./taskFormFields.css";
import { RotateCcw, Save } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import { setError } from "../../lib/errorStore";
import { isTaskConflict } from "../../lib/today";
import type { TaskEntry, TaskPriority } from "../../lib/tasks";
import type { TaskDetailsPatch, TaskMetadata, TaskStatus } from "../../lib/types";
import { Button } from "../ui/Button";
import { MarkdownSourceEditor } from "../studio/MarkdownSourceEditor";

interface TaskFormFieldsProps {
  entry: TaskEntry;
  metadata: TaskMetadata | null;
  loading: boolean;
  onSaveDetails: (entry: TaskEntry, fields: TaskDetailsPatch) => Promise<void>;
  onDirtyChange: (dirty: boolean) => void;
  onRefresh: () => void;
  /** Hide done/cancelled in the status picker. The Today sheet sets this:
   *  completion/cancellation must flow through `task_transition` (hash guard,
   *  outbox, events), never through this generic details save. */
  lifecycleStatusLocked?: boolean;
}

interface TaskDetailDraft {
  // The original scan holds both the note hash and the destination names.
  // Another writer can occupy a destination without changing the source bytes.
  source: TaskEntry;
  title: string;
  status: TaskStatus;
  project: string;
  priority: TaskPriority;
  due: string;
  calendarStart: string;
  calendarEnd: string;
  estimateMinutes: string;
  body: string;
}

export function TaskFormFields({
  entry,
  metadata,
  loading,
  onSaveDetails,
  onDirtyChange,
  onRefresh,
  lifecycleStatusLocked = false,
}: TaskFormFieldsProps) {
  const { t } = useTranslation();
  const [title, setTitle] = useState("");
  const [status, setStatus] = useState<TaskStatus>("active");
  const [project, setProject] = useState("");
  const [priority, setPriority] = useState<TaskPriority>("medium");
  const [due, setDue] = useState("");
  const [calendarStart, setCalendarStart] = useState("");
  const [calendarEnd, setCalendarEnd] = useState("");
  const [estimateMinutes, setEstimateMinutes] = useState("");
  const [body, setBody] = useState("");
  const [pristine, setPristine] = useState<TaskDetailDraft | null>(null);
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState(false);
  // The row supplies schedule fields and the detail read supplies the body.
  // Never combine them into an editable draft across different revisions.
  const detail = metadata?.relPath === entry.relPath ? metadata : null;
  const ready = !loading && !!detail?.revision && detail.revision === entry.revision;

  useEffect(() => {
    setConflict(false);
    const next = draftFromEntry(entry, ready ? detail : null);
    applyDraft(next);
    setPristine(next);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the form should only reset when the user switches to a different entry (relPath change), not on every re-render of the same entry/metadata object identity
  }, [entry?.relPath]);

  const currentDraft = useMemo<TaskDetailDraft>(() => ({
    source: entry,
    title,
    status,
    project,
    priority,
    due,
    calendarStart,
    calendarEnd,
    estimateMinutes,
    body,
  }), [body, calendarEnd, calendarStart, due, entry, estimateMinutes, priority, project, status, title]);

  const dirty = pristine ? !draftsEqual(currentDraft, pristine) : false;
  const stale = conflict || (dirty && pristine?.source.revision !== entry.revision)
    || (!loading && detail !== null && !ready);
  const editable = ready && !stale && !busy && pristine?.source.relPath === entry.relPath
    && pristine.source.revision === entry.revision;

  useEffect(() => {
    onDirtyChange(dirty);
  }, [dirty, onDirtyChange]);

  useEffect(() => {
    if (!ready || dirty || conflict) return;
    const next = draftFromEntry(entry, detail);
    applyDraft(next);
    setPristine(next);
  }, [ready, dirty, conflict, entry, detail]);

  const saveDetails = async () => {
    if (!editable || !dirty || !pristine) return;
    setBusy(true);
    try {
      const next = normalizeDraft(currentDraft);
      await onSaveDetails(pristine.source, {
        title: next.title,
        status: next.status,
        project: next.project || null,
        priority: next.priority,
        due: next.due || null,
        calendarStart: next.calendarStart || null,
        calendarEnd: next.calendarEnd || null,
        estimateMinutes: parseEstimateMinutes(next.estimateMinutes),
        body: next.body,
      });
      applyDraft(next);
      setPristine(next);
    } catch (err) {
      if (isTaskConflict(err)) {
        setConflict(true);
        onRefresh();
        // A moved or removed note may close the form during the refresh.
        setError(t("today.execute.conflict"));
      } else {
        setError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      setBusy(false);
    }
  };

  const resetDetails = () => {
    if (!ready) {
      onRefresh();
      return;
    }
    const next = draftFromEntry(entry, detail);
    applyDraft(next);
    setPristine(next);
    setConflict(false);
  };

  return (
    <>
      <section className="task-schedule-editor">
        <header>
          <h3>{t("tasks.detail.edit")}</h3>
          <div className="task-detail-save-actions">
            <Button
              size="sm"
              variant="ghost"
              icon={<RotateCcw size={14} />}
              disabled={busy || loading || (!dirty && !stale)}
              onClick={resetDetails}
            >
              {t("tasks.actions.resetDetails")}
            </Button>
            <Button
              size="sm"
              variant="primary"
              icon={<Save size={14} />}
              disabled={!editable || !dirty || !title.trim()}
              onClick={() => void saveDetails()}
            >
              {t("tasks.actions.saveDetails")}
            </Button>
          </div>
        </header>
        {stale && <p role="alert">{t("tasks.detail.conflict")}</p>}
        <label className="field">
          <span>{t("tasks.field.title")}</span>
          <input readOnly={!editable} value={title} onChange={(event) => setTitle(event.target.value)} />
        </label>
        <div className="settings-grid two">
          <label className="field">
            <span>{t("tasks.field.status")}</span>
            <select disabled={!editable} value={status} onChange={(event) => setStatus(event.target.value as TaskStatus)}>
              <option value="active">{t("tasks.status.active")}</option>
              <option value="in-progress">{t("tasks.status.inProgress")}</option>
              {!lifecycleStatusLocked || status === "done" ? (
                <option value="done" disabled={lifecycleStatusLocked}>
                  {t("tasks.status.done")}
                </option>
              ) : null}
              {!lifecycleStatusLocked || status === "cancelled" ? (
                <option value="cancelled" disabled={lifecycleStatusLocked}>
                  {t("tasks.status.cancelled")}
                </option>
              ) : null}
              <option value="backlog">{t("tasks.status.backlog")}</option>
            </select>
          </label>
          <label className="field">
            <span>{t("tasks.field.project")}</span>
            <input readOnly={!editable} value={project} onChange={(event) => setProject(event.target.value)} />
          </label>
        </div>
        <div className="settings-grid two">
          <label className="field">
            <span>{t("tasks.field.priority")}</span>
            <select disabled={!editable} value={priority} onChange={(event) => setPriority(event.target.value as TaskPriority)}>
              <option value="highest">{t("tasks.priority.highest")}</option>
              <option value="high">{t("tasks.priority.high")}</option>
              <option value="medium">{t("tasks.priority.medium")}</option>
              <option value="low">{t("tasks.priority.low")}</option>
              <option value="none">{t("tasks.priority.none")}</option>
            </select>
          </label>
        </div>
        <div className="settings-grid two">
          <label className="field">
            <span>{t("tasks.field.due")}</span>
            <input disabled={!editable} type="date" value={due} onChange={(event) => setDue(event.target.value)} />
          </label>
          <label className="field">
            <span>{t("tasks.field.estimate")}</span>
            <input
              disabled={!editable}
              type="number"
              min="1"
              step="1"
              value={estimateMinutes}
              onChange={(event) => setEstimateMinutes(event.target.value)}
            />
          </label>
        </div>
        <label className="field">
          <span>{t("tasks.field.start")}</span>
          <input
            disabled={!editable}
            type="datetime-local"
            value={calendarStart}
            onChange={(event) => setCalendarStart(event.target.value)}
          />
        </label>
        <label className="field">
          <span>{t("tasks.field.end")}</span>
          <input
            disabled={!editable}
            type="datetime-local"
            value={calendarEnd}
            onChange={(event) => setCalendarEnd(event.target.value)}
          />
        </label>
      </section>
      <section className="task-detail-section task-body-section">
        <h3>{t("tasks.detail.body")}</h3>
        {loading ? (
          <p className="muted">{t("tasks.loading")}</p>
        ) : (
          <div className="task-body-editor">
            <MarkdownSourceEditor value={body} onChange={setBody} readOnly={!editable} />
          </div>
        )}
      </section>
    </>
  );

  function applyDraft(draft: TaskDetailDraft) {
    setTitle(draft.title);
    setStatus(draft.status);
    setProject(draft.project);
    setPriority(draft.priority);
    setDue(draft.due);
    setCalendarStart(draft.calendarStart);
    setCalendarEnd(draft.calendarEnd);
    setEstimateMinutes(draft.estimateMinutes);
    setBody(draft.body);
  }
}

function draftFromEntry(entry: TaskEntry, metadata: TaskMetadata | null): TaskDetailDraft {
  return {
    source: entry,
    title: scalarString(metadata?.frontmatter.title) ?? entry.title,
    status: entry.status,
    project: entry.project ?? "",
    priority: entry.priority,
    due: entry.due ?? "",
    calendarStart: toDateTimeInput(entry.calendarStart),
    calendarEnd: toDateTimeInput(entry.calendarEnd),
    estimateMinutes: String(readEstimateMinutes(entry.frontmatter) ?? ""),
    body: metadata?.body ?? "",
  };
}

function normalizeDraft(draft: TaskDetailDraft): TaskDetailDraft {
  return {
    ...draft,
    title: draft.title.trim(),
    project: draft.project.trim(),
    due: draft.due.trim(),
    calendarStart: draft.calendarStart.trim(),
    calendarEnd: draft.calendarEnd.trim(),
    estimateMinutes: draft.estimateMinutes.trim(),
  };
}

function draftsEqual(left: TaskDetailDraft, right: TaskDetailDraft): boolean {
  return (
    left.source.relPath === right.source.relPath
    && left.title.trim() === right.title.trim()
    && left.status === right.status
    && left.project.trim() === right.project.trim()
    && left.priority === right.priority
    && left.due.trim() === right.due.trim()
    && left.calendarStart.trim() === right.calendarStart.trim()
    && left.calendarEnd.trim() === right.calendarEnd.trim()
    && left.estimateMinutes.trim() === right.estimateMinutes.trim()
    && left.body === right.body
  );
}

function parseEstimateMinutes(value: string): number | null {
  const trimmed = value.trim();
  if (!trimmed) return null;
  const parsed = Number(trimmed);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : null;
}

function toDateTimeInput(value: string | null | undefined): string {
  if (!value) return "";
  return value.slice(0, 16);
}

function readEstimateMinutes(frontmatter: Record<string, unknown> | undefined): number | null {
  const value = frontmatter?.estimateMinutes ?? frontmatter?.estimate_minutes;
  if (typeof value === "number" && Number.isFinite(value) && value > 0) return value;
  if (typeof value === "string" && value.trim() && Number.isFinite(Number(value))) {
    const parsed = Number(value);
    return parsed > 0 ? parsed : null;
  }
  return null;
}

function scalarString(value: unknown): string | null {
  if (typeof value === "string") {
    const trimmed = value.trim();
    return trimmed || null;
  }
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return null;
}
