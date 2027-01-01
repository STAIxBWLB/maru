// Asks before "Refresh all" or the applied web changes send anything: lists the
// requests and what happens to each one (#782).

import { useTranslation } from "../../lib/i18n";
import type { OutboxRecord } from "../../lib/today";
import { isExternalReconciliation, isInsertUnconfirmed } from "../../lib/today";
import { Button } from "../ui/Button";
import {
  DialogSurface,
  DialogSurfaceDescription,
  DialogSurfaceTitle,
} from "../ui/DialogSurface";

type RefreshEffect = "send" | "saved" | "held" | "verify" | "check" | "apply";

/** What a confirmed send does with one request. Rust decides again. */
function refreshEffect(record: OutboxRecord): RefreshEffect {
  if (record.status === "syncing") return "check";
  // Apply finishes this one; a drain leaves it alone.
  if (record.status === "prepared" && record.webActionId) return "apply";
  // The recovery drops it when its note does not have the change.
  if (record.status === "prepared") return "saved";
  if (isInsertUnconfirmed(record)) return "held";
  if (isExternalReconciliation(record) && !record.googleTaskId.trim()) return "verify";
  return "send";
}

/** The requests that a confirmed send passes on. A held insert is one of
 *  them: Rust sends the next change once the note has its Google ID. */
export function refreshIds(records: OutboxRecord[]): string[] {
  return records
    .filter((record) => ["send", "saved", "held"].includes(refreshEffect(record)))
    .map((record) => record.id);
}

export function TodaySyncRefreshDialog({
  records,
  applied,
  listProblem,
  onCancel,
  onConfirm,
}: {
  records: OutboxRecord[];
  /** The requests come from web changes that are in the notes already. */
  applied: boolean;
  /** Why requests of the apply are missing in this list. */
  listProblem: string | null;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  return (
    <DialogSurface
      open
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
      className="dialog-content today-sync-refresh-dialog"
      hasDescription
    >
      <div className="dialog-header">
        <div>
          <DialogSurfaceTitle>{t("today.sync.refreshTitle")}</DialogSurfaceTitle>
          <DialogSurfaceDescription>
            {t(applied ? "today.sync.web.sendDescription" : "today.sync.refreshDescription")}
          </DialogSurfaceDescription>
        </div>
      </div>
      {listProblem !== null ? (
        <p className="today-sync-web-result" role="alert">
          {t("today.sync.web.notListed", { reason: listProblem })}
        </p>
      ) : null}
      <ul className="today-sync-refresh-list" aria-label={t("today.sync.refreshTitle")}>
        {records.map((record) => (
          <li key={record.id} className="today-sync-status-row">
            <span className="today-sync-status-task" title={record.taskPath}>
              {record.taskPath}
            </span>
            <span className="today-sync-status-op">{t(`today.sync.op.${record.op}`)}</span>
            <p className="today-sync-refresh-effect">
              {t(`today.sync.refreshEffect.${refreshEffect(record)}`)}
            </p>
          </li>
        ))}
      </ul>
      <div className="dialog-actions">
        <Button type="button" variant="ghost" onClick={onCancel}>
          {t("dialog.cancel")}
        </Button>
        <Button type="button" variant="primary" onClick={onConfirm}>
          {t("today.sync.refreshConfirm")}
        </Button>
      </div>
    </DialogSurface>
  );
}
