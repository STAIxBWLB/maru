// Says that the notes of the Today items could not be read, or only in part.

import { TriangleAlert } from "lucide-react";
import { useTranslation } from "../../lib/i18n";
import type { TodayNotesState } from "./useTodayNotes";

export function TodayNotesNotice({ notes, error, refresh }: TodayNotesState) {
  const { t } = useTranslation();
  const reason = error ?? notes?.logError;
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
