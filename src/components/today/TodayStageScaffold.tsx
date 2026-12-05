// Maru Today — shared stage scaffold: greeting header row + workflow
// stepper + scrollable content. Prepare/Execute/Review compose this so the
// header zone stays consistent across stages.

import { format, parseISO } from "date-fns";
import { enUS } from "date-fns/locale/en-US";
import { ko } from "date-fns/locale/ko";
import {
  CheckCheck,
  MoonStar,
  RefreshCcw,
  SkipForward,
  Sun,
  Sunrise,
} from "lucide-react";
import type { ReactNode } from "react";
import { useTranslation } from "../../lib/i18n";
import { useToday } from "./todayContext";
import { TodayStepper, type TodayStep } from "./TodayStepper";

interface TodayStageScaffoldProps {
  steps: TodayStep[];
  activeStepId: string;
  onSelectStep: (id: string) => void;
  /** Render the quick-skip affordance (Prepare stage only). */
  onQuickSkip?: () => void;
  /** Render the primary "Finish setup" action (Prepare stage only):
   *  materialize accepted captures, confirmSetup, land on Execute. */
  onFinishSetup?: () => void;
  finishSetupBusy?: boolean;
  children: ReactNode;
}

export function TodayStageScaffold({
  steps,
  activeStepId,
  onSelectStep,
  onQuickSkip,
  onFinishSetup,
  finishSetupBusy = false,
  children,
}: TodayStageScaffoldProps) {
  const { t, locale } = useTranslation();
  const { snapshot, settings, reload, refreshing, refreshError } = useToday();

  const now = new Date();
  const hour = now.getHours();
  const greetingKey =
    hour < 12
      ? "today.header.greeting.morning"
      : hour < 18
        ? "today.header.greeting.afternoon"
        : "today.header.greeting.evening";
  const GreetingIcon = hour < 12 ? Sunrise : hour < 18 ? Sun : MoonStar;
  const dateLocale = locale === "ko" ? ko : enUS;
  const logicalDate = snapshot?.logicalDay
    ? parseISO(`${snapshot.logicalDay}T12:00:00`)
    : now;
  const dateLabel =
    locale === "ko"
      ? format(logicalDate, "yyyy년 M월 d일 EEEE", { locale: dateLocale })
      : format(logicalDate, "EEEE, MMMM d, yyyy", { locale: dateLocale });
  const dayStart = snapshot?.dayStart ?? settings.dayStart;

  return (
    <div className="today-stage">
      <header className="today-stage-header">
        <div className="today-greeting-row">
          <p className="today-greeting">
            <GreetingIcon size={18} strokeWidth={1.9} aria-hidden="true" />
            <span>
              {t(greetingKey)} · {dateLabel} · {t("today.header.dayStart", { time: dayStart })}
            </span>
          </p>
          <div className="today-header-actions">
            {refreshError ? (
              <span className="today-refresh-error" role="alert">
                {refreshError}
              </span>
            ) : null}
            <button
              type="button"
              className="today-refresh-action"
              onClick={() => void reload()}
              disabled={Boolean(refreshing)}
              aria-label={t("today.header.refresh")}
              title={refreshError ?? t("today.header.refresh")}
            >
              <RefreshCcw
                size={14}
                className={refreshing ? "today-spin" : undefined}
                aria-hidden="true"
              />
              {t("today.header.refresh")}
            </button>
            {onQuickSkip ? (
              <button
                type="button"
                className="today-quick-skip"
                onClick={onQuickSkip}
                disabled={finishSetupBusy}
              >
                {t("today.header.quickSkip")}
                <SkipForward size={14} strokeWidth={1.9} aria-hidden="true" />
              </button>
            ) : null}
            {onFinishSetup ? (
              <button
                type="button"
                className="today-button-primary today-finish-setup"
                onClick={onFinishSetup}
                disabled={finishSetupBusy}
              >
                <CheckCheck size={14} strokeWidth={1.9} aria-hidden="true" />
                {t("today.header.finishSetup")}
              </button>
            ) : null}
          </div>
        </div>
        <TodayStepper steps={steps} activeId={activeStepId} onSelect={onSelectStep} />
      </header>
      <div className="today-stage-content">{children}</div>
    </div>
  );
}
