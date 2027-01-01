// Says that the notes of the Today items could not be read, or only in part.

import { TriangleAlert } from "lucide-react";
import { useTranslation } from "../../lib/i18n";
import type { TodayNotesState } from "./useTodayNotes";

interface TodayNotesNoticeProps extends TodayNotesState {
  /** Why the screen's own read of the event log failed. */
  eventsError?: string | null;
}

export function TodayNotesNotice({ notes, error, refresh, eventsError }: TodayNotesNoticeProps) {
  const { t } = useTranslation();
  const reason = error ?? notes?.logError ?? eventsError;
  if (!reason) return null;
  return (
    <p className="today-notice" role="alert">
      <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
      {t(error ? "today.notes.unreadable" : "today.notes.logUnreadable", { reason })}
      <button type="button" className="today-panel-link" onClick={() => void refresh()}>
        {t("today.notes.readAgain")}
      </button>
    </p>
  );
}
