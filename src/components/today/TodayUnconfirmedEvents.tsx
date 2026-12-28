/**
 * Events Google Calendar may already have (#788). Items of the plan carry
 * their own "I checked, clear this" button; an event whose item left the plan
 * is listed here with the same one.
 */

import { format } from "date-fns";
import { TriangleAlert, X } from "lucide-react";
import { useTranslation } from "../../lib/i18n";
import { isCalendarUnconfirmed } from "../../lib/today";
import { planItemRefKey } from "../../lib/todayPlan";
import { useToday } from "./todayContext";

export function TodayUnconfirmedEvents({ disabled }: { disabled: boolean }) {
  const { t } = useTranslation();
  const { snapshot, mutate, selectionError } = useToday();
  const plan = snapshot?.plan;
  const events = snapshot?.unconfirmedEvents ?? [];
  const held = [...(plan?.top ?? []), ...(plan?.flexible ?? []), ...(plan?.overflow ?? [])].some(
    (item) => isCalendarUnconfirmed(item.calendarSync),
  );
  const refused = selectionError ? (
    <p className="today-notice" role="alert">
      <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
      {t("today.calendar.selectionRefused", { error: selectionError })}
    </p>
  ) : null;
  if (!held && events.length === 0) return refused;

  const time = (iso: string, pattern: string) => {
    const date = new Date(iso);
    return Number.isNaN(date.getTime()) ? iso : format(date, pattern);
  };

  return (
    <>
      {refused}
      <div className="today-notice today-unconfirmed-events" role="alert">
        <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
        <div>
          {t("today.calendar.unconfirmed")}
          {events.length > 0 ? (
            <ul>
              {events.map((event) => (
                <li key={`${planItemRefKey(event.itemRef)}:${event.block.startIso}`}>
                  <strong>{event.title}</strong>
                  <span>
                    {time(event.block.startIso, "yyyy-MM-dd HH:mm")} -{" "}
                    {time(event.block.endIso, "HH:mm")}
                  </span>
                  <button
                    type="button"
                    className="today-panel-link"
                    disabled={disabled}
                    onClick={() =>
                      void mutate({
                        type: "setCalendarSync",
                        itemRef: event.itemRef,
                        selected: false,
                        destination: null,
                        confirmed: true,
                      })
                    }
                  >
                    <X size={12} aria-hidden="true" />
                    {t("today.calendar.clearUnconfirmed")}
                  </button>
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      </div>
    </>
  );
}
