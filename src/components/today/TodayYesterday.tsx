// Maru Today — Prepare band: yesterday review. Groups yesterday's items into
// 완료 / 진척 / 이월 and exposes the four routing decisions (오늘 / 유연 /
// 날짜 미루기 / 취소) for items that still need one. Decisions persist via
// applyYesterdayDecision; rows update from the returned snapshot.

import { format, subDays } from "date-fns";
import { enUS } from "date-fns/locale/en-US";
import { ko } from "date-fns/locale/ko";
import {
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Info,
  MoreHorizontal,
  Search,
  Sun,
  Waves,
  X,
} from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import type {
  DailyPlanItem,
  PlanItemRef,
  TodayItemNote,
  TodayMutation,
  TodayNotes,
  YesterdayItem,
  YesterdayResolution,
} from "../../lib/today";
import { isTaskConflict, isTaskStateConflict, taskTransition } from "../../lib/today";
import { useToday } from "./todayContext";
import { addDaysIso, emptyPlanShell, humanizeTaskIdentifier } from "./todayPrepareUtils";
import { entryOfItem, isDoneItem, needsDecision, noteProblem, sameNote } from "./useTodayNotes";

const COLLAPSED_ROW_COUNT = 2;
const PAGE_SIZE = 25;

type YesterdayGroup = "done" | "progress" | "carryover";

interface TodayYesterdayProps {
  /** Auto-plan trigger after a decision lands. */
  onChanged: (kind: string) => void;
  /** Which note each item means (`useTodayNotes`). Null before the first
   *  answer: what is done is not known then, so no item is listed. */
  notes: TodayNotes | null;
  /** Reads the notes again and waits for the answer. */
  refreshNotes: () => Promise<unknown>;
  /** Keep the lane that the person chose when auto-planning. */
  markManualOrder: (refs: PlanItemRef[]) => void;
}

/** Whether a decision can be carried out. Defer and cancel change the note; the
 *  others write only the plan. An item whose note is gone can be cancelled,
 *  which is the way to take it off the list. */
function canDecide(item: TodayItemNote | undefined, resolution: YesterdayResolution): boolean {
  if (resolution === "cancel") return item?.state === "open" || item?.state === "missing";
  return resolution !== "defer" || item?.state === "open";
}

function groupOf(item: YesterdayItem, itemNote: TodayItemNote | undefined): YesterdayGroup | null {
  if (isDoneItem(itemNote)) return "done";
  if (itemNote?.state === "closed") return null;
  if (item.resolution === "defer" || item.resolution === "cancel") return null;
  const progress = item.progress ?? 0;
  if (item.status === "in-progress" || progress > 0) return "progress";
  return "carryover";
}

/** Small circular progress indicator (shape + % text, not color-only). */
function ProgressRing({ percent }: { percent: number }) {
  const clamped = Math.max(0, Math.min(100, Math.round(percent)));
  const radius = 7;
  const circumference = 2 * Math.PI * radius;
  const filled = (clamped / 100) * circumference;
  return (
    <span className="today-progress">
      <svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true">
        <circle cx="9" cy="9" r={radius} className="today-progress-track" />
        <circle
          cx="9"
          cy="9"
          r={radius}
          className="today-progress-fill"
          strokeDasharray={`${filled} ${circumference}`}
          transform="rotate(-90 9 9)"
        />
      </svg>
      <span className="today-progress-text">{clamped}%</span>
    </span>
  );
}

export function TodayYesterday({
  onChanged,
  notes,
  refreshNotes,
  markManualOrder,
}: TodayYesterdayProps) {
  const { t, locale } = useTranslation();
  const { workPath, snapshot, mutate, settings, reload } = useToday();
  const topLaneSize = settings.topLaneSize;
  const [expanded, setExpanded] = useState<Record<YesterdayGroup, boolean>>({
    done: false,
    progress: false,
    carryover: false,
  });
  const [query, setQuery] = useState("");
  const [resolutionFilter, setResolutionFilter] = useState<
    "all" | "unresolved" | "resolved"
  >("unresolved");
  const [page, setPage] = useState(1);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [menuTaskId, setMenuTaskId] = useState<string | null>(null);
  // One decision at a time, for one item or for all selected ones: a batch must
  // not write over what the person chose while it ran.
  const running = useRef(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const mounted = useRef(false);
  /** The newest snapshot, also between two writes of one run. A plan is stored as
   *  a whole, so one that is built on an older snapshot undoes later changes. */
  const newest = useRef(snapshot);
  useLayoutEffect(() => {
    newest.current = snapshot;
  }, [snapshot]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (!menuTaskId) return;
    const close = () => setMenuTaskId(null);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("pointerdown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [menuTaskId]);

  const resolveItemTitle = useCallback(
    (item: YesterdayItem): string => {
      const title = entryOfItem(notes?.items[item.taskId])?.title ?? item.title;
      return title.trim() ? title : humanizeTaskIdentifier(item.taskId, t("today.task.untitled"));
    },
    [notes, t],
  );

  const filteredItems = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return [...(snapshot?.yesterday ?? [])]
      .filter((item) => {
        if (resolutionFilter === "unresolved" && item.resolution != null) return false;
        if (resolutionFilter === "resolved" && item.resolution == null) return false;
        return !needle || resolveItemTitle(item).toLowerCase().includes(needle);
      })
      .sort(
        (a, b) =>
          Number(a.resolution != null) - Number(b.resolution != null) ||
          resolveItemTitle(a).localeCompare(resolveItemTitle(b)),
      );
  }, [query, resolutionFilter, snapshot, resolveItemTitle]);

  const pagedIds = useMemo(
    () => new Set(filteredItems.slice(0, page * PAGE_SIZE).map((item) => item.taskId)),
    [filteredItems, page],
  );

  const groups = useMemo(() => {
    const result: Record<YesterdayGroup, YesterdayItem[]> = {
      done: [],
      progress: [],
      carryover: [],
    };
    for (const item of notes ? filteredItems : []) {
      if (!pagedIds.has(item.taskId)) continue;
      const group = groupOf(item, notes?.items[item.taskId]);
      if (group) result[group].push(item);
    }
    return result;
  }, [filteredItems, pagedIds, notes]);

  const dateLabel = useMemo(() => {
    if (!snapshot) return "";
    const dateLocale = locale === "ko" ? ko : enUS;
    const day = subDays(new Date(`${snapshot.logicalDay}T00:00:00`), 1);
    return locale === "ko"
      ? format(day, "M월 d일 (EEE)", { locale: dateLocale })
      : format(day, "MMM d (EEE)", { locale: dateLocale });
  }, [snapshot, locale]);

  /** The plan can name the note of the item by another key. */
  const isPlanned = (item: YesterdayItem) => (planItem: DailyPlanItem) =>
    planItem.itemRef.kind === "task" && sameNote(planItem.itemRef.taskId, item.taskId, notes);

  const write = async (mutation: TodayMutation): Promise<boolean> => {
    const next = await mutate(mutation);
    if (next) newest.current = next;
    return next !== null;
  };

  /** Returns false when the plan was not stored. */
  const routePlan = async (
    item: YesterdayItem,
    resolution: YesterdayResolution,
  ): Promise<boolean> => {
    const latest = newest.current;
    if (!latest) return false;
    const toLane = resolution === "today" || resolution === "flexible";
    if (!latest.plan && !toLane) return true;
    const current = latest.plan ?? emptyPlanShell(latest);
    const isTarget = isPlanned(item);
    const existing = [...current.top, ...current.flexible, ...current.overflow].find(
      isTarget,
    );
    const top = current.top.filter((entry) => !isTarget(entry));
    const flexible = current.flexible.filter((entry) => !isTarget(entry));
    const overflow = current.overflow.filter((entry) => !isTarget(entry));
    const routedTitle = resolveItemTitle(item);
    const routed: DailyPlanItem =
      existing ?? {
        itemRef: { kind: "task", taskId: item.taskId },
        lane: resolution === "today" ? "top" : "flexible",
        order: 0,
        outcome: routedTitle === t("today.task.untitled") ? null : routedTitle,
        estimateMinutes: 30,
        estimateProvisional: true,
        pinned: false,
        proposedBlock: null,
        calendarSync: { status: "none" },
      };
    if (toLane) markManualOrder([routed.itemRef]);
    if (resolution === "today" && top.length < topLaneSize) {
      top.push({ ...routed, lane: "top", order: top.length });
    } else if (resolution === "flexible") {
      flexible.push({ ...routed, lane: "flexible", order: flexible.length });
    }
    return write({
      type: "setPlan",
      plan: {
        ...current,
        top: top.map((entry, order) => ({ ...entry, order, lane: "top" })),
        flexible: flexible.map((entry, order) => ({
          ...entry,
          order,
          lane: "flexible",
        })),
        overflow: overflow.map((entry, order) => ({
          ...entry,
          order,
          lane: "overflow",
        })),
      },
    });
  };

  const decide = async (item: YesterdayItem, resolution: YesterdayResolution) => {
    const latest = newest.current;
    const itemNote = notes?.items[item.taskId];
    if (!latest || !canDecide(itemNote, resolution)) return;
    if (
      resolution === "today" &&
      !latest.plan?.top.some(isPlanned(item)) &&
      (latest.plan?.top.length ?? 0) >= topLaneSize
    ) {
      setNotice(t("today.yesterday.topFull"));
      return;
    }
    try {
      const deferDate =
        resolution === "defer" ? addDaysIso(latest.logicalDay, 1) : null;
      if ((resolution === "defer" || resolution === "cancel") && workPath) {
        const entry = entryOfItem(itemNote);
        if (entry) {
          await taskTransition(workPath, {
            taskId: entry.taskId ?? item.taskId,
            taskPath: entry.relPath,
            kind: resolution,
            expectedTaskHash: entry.revision,
            ...(resolution === "cancel" && { bucketTargets: entry.bucketTargets }),
            deferDate,
            date: latest.logicalDay,
            nowIso: new Date().toISOString(),
            payload: deferDate ? { due: deferDate } : {},
          });
        }
      }
      // The decision comes last: an item that has one is off the list, so a plan
      // that was not written could not be asked for again.
      const stored =
        (await routePlan(item, resolution)) &&
        (await write({
          type: "applyYesterdayDecision",
          taskId: item.taskId,
          resolution,
          ...(deferDate ? { deferDate } : {}),
        }));
      if (!stored) {
        setNotice(t("today.yesterday.saveFailed"));
        setMenuTaskId(null);
        return;
      }
      setSelected((current) => {
        const nextSelected = new Set(current);
        nextSelected.delete(item.taskId);
        return nextSelected;
      });
      setMenuTaskId(null);
      onChanged("carryover");
    } catch (err) {
      if (isTaskConflict(err)) {
        setNotice(t("today.execute.conflict"));
        setMenuTaskId(null);
        void reload();
      } else if (isTaskStateConflict(err)) {
        setNotice(t("today.yesterday.closed"));
        setMenuTaskId(null);
        void reload();
      } else {
        setNotice(err instanceof Error ? err.message : String(err));
      }
    }
  };

  const run = async (items: YesterdayItem[], resolution: YesterdayResolution) => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    // Clear only once. A later success must not dismiss a conflict on an earlier row.
    setNotice(null);
    try {
      for (const item of items) {
        // Prepare can be open again by now, with decisions of its own.
        if (!mounted.current) break;
        await decide(item, resolution);
      }
      await refreshNotes();
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  const decisionButtons = (item: YesterdayItem) => {
    const topContainsItem = snapshot?.plan?.top.some(isPlanned(item));
    const itemNote = notes?.items[item.taskId];
    const topFull = !topContainsItem && (snapshot?.plan?.top.length ?? 0) >= topLaneSize;
    return (
      <div
        className="today-yesterday-menu-wrap"
        onPointerDown={(event) => event.stopPropagation()}
      >
        <button
          type="button"
          className="today-icon-button today-icon-button-sm"
          aria-label={t("today.yesterday.actions")}
          aria-expanded={menuTaskId === item.taskId}
          onClick={() =>
            setMenuTaskId((current) => (current === item.taskId ? null : item.taskId))
          }
        >
          <MoreHorizontal size={15} aria-hidden="true" />
        </button>
        {menuTaskId === item.taskId ? (
          <div className="today-yesterday-decisions" role="menu">
            <button
              type="button"
              role="menuitem"
              disabled={busy || topFull}
              onClick={() => void run([item], "today")}
            >
              <Sun size={12} aria-hidden="true" />
              {t("today.yesterday.decision.today")}
            </button>
            <button type="button" role="menuitem" disabled={busy} onClick={() => void run([item], "flexible")}>
              <Waves size={12} aria-hidden="true" />
              {t("today.yesterday.decision.flexible")}
            </button>
            <button type="button" role="menuitem" disabled={busy} onClick={() => void run([item], "keepLater")}>
              <Clock size={12} aria-hidden="true" />
              {t("today.yesterday.decision.keepLater")}
            </button>
            <button
              type="button"
              role="menuitem"
              disabled={busy || !canDecide(itemNote, "defer")}
              onClick={() => void run([item], "defer")}
            >
              <Clock size={12} aria-hidden="true" />
              {t("today.yesterday.decision.defer")}
            </button>
            <button
              type="button"
              role="menuitem"
              disabled={busy || !canDecide(itemNote, "cancel")}
              onClick={() => void run([item], "cancel")}
            >
              <X size={12} aria-hidden="true" />
              {t("today.yesterday.decision.cancel")}
            </button>
          </div>
        ) : null}
      </div>
    );
  };

  const selectedItems = filteredItems.filter(
    (item) => notes && selected.has(item.taskId) && needsDecision(item, notes),
  );
  const availableTopSlots = Math.max(0, topLaneSize - (snapshot?.plan?.top.length ?? 0));

  const renderRow = (group: YesterdayGroup, item: YesterdayItem) => {
    const undecided = needsDecision(item, notes);
    const problem = undecided ? noteProblem(notes?.items[item.taskId]) : null;
    const title = resolveItemTitle(item);
    return (
      <li key={item.taskId} className="today-yesterday-row">
        <div className="today-yesterday-row-main">
          {undecided ? (
            <input
              type="checkbox"
              checked={selected.has(item.taskId)}
              disabled={busy}
              aria-label={t("today.yesterday.select", { title })}
              onChange={(event) =>
                setSelected((current) => {
                  const next = new Set(current);
                  if (event.target.checked) next.add(item.taskId);
                  else next.delete(item.taskId);
                  return next;
                })
              }
            />
          ) : null}
          {group === "done" ? (
            <CheckCircle2 size={15} strokeWidth={1.9} className="today-yesterday-done-icon" aria-hidden="true" />
          ) : null}
          {group === "progress" ? <ProgressRing percent={item.progress ?? 0} /> : null}
          {group === "carryover" ? (
            <span className="today-yesterday-warn-dot" aria-hidden="true" />
          ) : null}
          <span className="today-yesterday-title">
            {title}
          </span>
          {problem ? (
            <span className="today-exec-subtitle">{t(`today.notes.reason.${problem}`)}</span>
          ) : null}
          {group === "carryover" && undecided ? (
            <span className="today-yesterday-flag">{t("today.yesterday.needsDecision")}</span>
          ) : null}
          {group !== "done" && item.resolution ? (
            <span className="today-yesterday-flag">
              {t(`today.yesterday.decision.${item.resolution}`)}
            </span>
          ) : null}
        </div>
        {undecided ? decisionButtons(item) : null}
      </li>
    );
  };

  const renderGroup = (
    group: YesterdayGroup,
    titleKey: string,
    subtitleKey: string,
  ) => {
    const items = groups[group];
    const shown = expanded[group] ? items : items.slice(0, COLLAPSED_ROW_COUNT);
    const hidden = items.length - shown.length;
    return (
      <div className="today-yesterday-group" key={group}>
        <header className="today-yesterday-group-header">
          <h4 className="today-yesterday-group-title">
            {t(titleKey)} {items.length}
          </h4>
          <button
            type="button"
            className="today-panel-link"
            onClick={() =>
              setExpanded((prev) => ({ ...prev, [group]: true }))
            }
          >
            {t("today.yesterday.viewAll")}
          </button>
        </header>
        <p className="today-yesterday-group-subtitle">{t(subtitleKey)}</p>
        {items.length > 0 ? (
          <ul className="today-yesterday-list">
            {shown.map((item) => renderRow(group, item))}
          </ul>
        ) : null}
        {hidden > 0 ? (
          <button
            type="button"
            className="today-panel-link today-yesterday-more"
            onClick={() => setExpanded((prev) => ({ ...prev, [group]: true }))}
          >
            {t("today.yesterday.more", { count: hidden })}
            <ChevronDown size={12} strokeWidth={1.9} aria-hidden="true" />
          </button>
        ) : null}
        {expanded[group] && items.length > COLLAPSED_ROW_COUNT ? (
          <button
            type="button"
            className="today-panel-link today-yesterday-more"
            onClick={() => setExpanded((prev) => ({ ...prev, [group]: false }))}
          >
            <ChevronUp size={12} strokeWidth={1.9} aria-hidden="true" />
          </button>
        ) : null}
      </div>
    );
  };

  const total = groups.done.length + groups.progress.length + groups.carryover.length;

  return (
    <section className="today-panel today-panel-yesterday" data-today-section="yesterday">
      <header className="today-panel-header">
        <h3 className="today-panel-title">
          {snapshot
            ? t("today.yesterday.heading", { date: dateLabel })
            : t("today.panel.yesterday.title")}
        </h3>
        <Info size={14} strokeWidth={1.9} className="today-panel-info" aria-hidden="true" />
      </header>
      <div className="today-panel-body">
        <div className="today-yesterday-toolbar">
          <label className="today-yesterday-search">
            <Search size={13} aria-hidden="true" />
            <input
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setPage(1);
              }}
              placeholder={t("today.yesterday.search")}
            />
          </label>
          <div className="today-capture-chips" role="group" aria-label={t("today.yesterday.filter")}>
            {(["unresolved", "resolved", "all"] as const).map((filter) => (
              <button
                key={filter}
                type="button"
                className={
                  resolutionFilter === filter
                    ? "today-chip today-chip-active"
                    : "today-chip"
                }
                onClick={() => {
                  setResolutionFilter(filter);
                  setPage(1);
                }}
              >
                {t(`today.yesterday.filter.${filter}`)}
              </button>
            ))}
          </div>
        </div>
        {selectedItems.length > 0 ? (
          <div className="today-yesterday-bulk" role="toolbar" aria-label={t("today.yesterday.bulk")}>
            <strong>{t("today.yesterday.selected", { count: selectedItems.length })}</strong>
            <button
              type="button"
              disabled={busy || selectedItems.length > availableTopSlots}
              onClick={() => void run(selectedItems, "today")}
            >
              {t("today.yesterday.decision.today")}
            </button>
            <button type="button" disabled={busy} onClick={() => void run(selectedItems, "flexible")}>
              {t("today.yesterday.decision.flexible")}
            </button>
            <button type="button" disabled={busy} onClick={() => void run(selectedItems, "keepLater")}>
              {t("today.yesterday.decision.keepLater")}
            </button>
            <button
              type="button"
              disabled={busy || !selectedItems.every((item) => canDecide(notes?.items[item.taskId], "defer"))}
              onClick={() => void run(selectedItems, "defer")}
            >
              {t("today.yesterday.decision.defer")}
            </button>
            <button
              type="button"
              disabled={busy || !selectedItems.every((item) => canDecide(notes?.items[item.taskId], "cancel"))}
              onClick={() => void run(selectedItems, "cancel")}
            >
              {t("today.yesterday.decision.cancel")}
            </button>
          </div>
        ) : null}
        {notice ? (
          <p className="today-notice" role="alert">{notice}</p>
        ) : null}
        {total === 0 ? (
          <p className="today-panel-empty">
            {t(notes ? "today.yesterday.empty" : "today.notes.unread")}
          </p>
        ) : (
          <div className="today-yesterday-groups">
            {renderGroup("done", "today.yesterday.done.title", "today.yesterday.done.subtitle")}
            {renderGroup(
              "progress",
              "today.yesterday.progress.title",
              "today.yesterday.progress.subtitle",
            )}
            {renderGroup(
              "carryover",
              "today.yesterday.carryover.title",
              "today.yesterday.carryover.subtitle",
            )}
          </div>
        )}
        {notes && filteredItems.length > page * PAGE_SIZE ? (
          <button
            type="button"
            className="today-panel-link today-yesterday-load-more"
            onClick={() => setPage((current) => current + 1)}
          >
            {t("today.yesterday.loadMore", {
              count: Math.min(PAGE_SIZE, filteredItems.length - page * PAGE_SIZE),
            })}
          </button>
        ) : null}
      </div>
    </section>
  );
}
