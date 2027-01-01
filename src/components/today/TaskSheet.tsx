// Maru Today — right-side overlay sheet for editing a task without leaving
// the Today workflow. Reuses the exact TaskFormFields controls the Tasks
// drawer renders (same updateTaskDetails save path); closes on backdrop
// click / Escape and restores focus to the previously focused element.

import { X } from "lucide-react";
import * as Dialog from "@radix-ui/react-dialog";
import { useEffect, useState } from "react";
import { readTaskMetadata, updateTaskDetails } from "../../lib/api";
import { useTranslation } from "../../lib/i18n";
import { rowToTaskEntry, type TaskEntry } from "../../lib/tasks";
import type { TaskDetailsPatch, TaskMetadata } from "../../lib/types";
import { TaskFormFields } from "../tasks/TaskFormFields";
import { useToday } from "./todayContext";

interface TaskSheetProps {
  /** A scan may lose the selected row while a draft is open. */
  entry: TaskEntry | null;
  open: boolean;
  onClose: () => void;
  /** Called after a successful save so the parent can refresh its task list. */
  onSaved?: () => void;
}

export function TaskSheet({ entry, open, onClose, onSaved }: TaskSheetProps) {
  const { workPath } = useToday();
  const [dirty, setDirty] = useState(false);
  return (
    <Dialog.Root
      open={open && (entry !== null || dirty)}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) {
          setDirty(false);
          onClose();
        }
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay task-sheet-backdrop" />
        <Dialog.Content className="task-sheet" aria-describedby={undefined}>
          <TaskSheetEditor
            key={workPath}
            entry={entry}
            onSaved={onSaved}
            dirty={dirty}
            onDirtyChange={setDirty}
          />
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

// Keep the edit session inside the portal so closing the sheet discards its
// local row, even if a previous save resolves after another task opens.
interface TaskSheetEditorProps extends Pick<TaskSheetProps, "entry" | "onSaved"> {
  dirty: boolean;
  onDirtyChange: (dirty: boolean) => void;
}

function TaskSheetEditor({ entry, onSaved, dirty, onDirtyChange }: TaskSheetEditorProps) {
  const { t } = useTranslation();
  const { workPath, refreshEpoch, reload } = useToday();
  const [metadata, setMetadata] = useState<TaskMetadata | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadFailed, setLoadFailed] = useState(false);
  const [current, setCurrent] = useState(entry);
  // The sheet stays on one task while it is open. A note without a `taskId` gets
  // another path when it moves, which must not read as another task.
  const [formKey] = useState(entry?.taskId ?? entry?.relPath);
  const entryRelPath = entry ? current?.relPath : null;
  const entryRevision = current?.revision;

  useEffect(() => {
    if (entry) setCurrent(entry);
  }, [entry]);

  useEffect(() => {
    setMetadata(null);
    setLoadFailed(false);
    if (!entryRelPath || !workPath) {
      setLoading(false);
      return;
    }
    let cancelled = false;
    setLoading(true);
    readTaskMetadata(workPath, entryRelPath)
      .then((next) => {
        if (!cancelled) setMetadata(next);
      })
      .catch(() => {
        if (!cancelled) setLoadFailed(true);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [entryRelPath, entryRevision, workPath, refreshEpoch]);

  if (!current) return null;
  const unavailable = !entry || loadFailed;

  const saveDetails = async (target: TaskEntry, fields: TaskDetailsPatch) => {
    if (!workPath) return;
    const updated = await updateTaskDetails(
      workPath, target.relPath, fields, target.revision, null, target.bucketTargets,
    );
    // Use the committed row even when the background rescan fails.
    setCurrent(rowToTaskEntry(updated));
    onSaved?.();
  };

  return (
    <>
      <header className="task-sheet-header">
        <Dialog.Title className="task-sheet-title">{current.title}</Dialog.Title>
        <Dialog.Close asChild>
          <button
            type="button"
            className="today-icon-button today-icon-button-sm"
            aria-label={t("today.sheet.close")}
            title={t("today.sheet.close")}
          >
            <X size={15} strokeWidth={1.9} aria-hidden="true" />
          </button>
        </Dialog.Close>
      </header>
      <div className="task-sheet-body">
        {unavailable && (
          <p className="today-panel-empty">{t("today.sheet.loadError")}</p>
        )}
        {(!unavailable || dirty) && (
          <TaskFormFields
            entry={current}
            taskKey={formKey}
            metadata={unavailable ? null : metadata}
            loading={loading}
            onSaveDetails={saveDetails}
            onRefresh={() => void reload()}
            onDirtyChange={onDirtyChange}
            lifecycleStatusLocked
          />
        )}
      </div>
    </>
  );
}
