// Maru Today — Prepare panel: the suggested Top 3. Pointer drag reorder AND
// keyboard reorder (buttons + Alt+Arrow keys) with polite live rank
// announcements; reorders are persisted via setPlan and protected from
// auto-planning through the manualOrder set.

import {
  ArrowDown,
  ArrowUp,
  Check,
  GripVertical,
  Pencil,
  Plus,
  TriangleAlert,
  X,
} from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import type { TaskEntry } from "../../lib/tasks";
import type {
  CaptureCandidate,
  DailyPlanItem,
  PlanItemRef,
  TodayNotes,
} from "../../lib/today";
import { canNameTask, itemsByTask } from "../../lib/todayPlan";
import { useToday } from "./todayContext";
import { usePointerReorder } from "../ui/usePointerReorder";
import { planEdit, resolveRefTitle, taskKeyOf } from "./todayPrepareUtils";
import { couldBeItem, entryOfItem, notePath, noteTitle, sameNote } from "./useTodayNotes";

interface TodayTop3Props {
  /** What the picker offers. */
  tasks: TaskEntry[];
  /** Which note each row means. */
  notes: TodayNotes | null;
  captures: CaptureCandidate[];
  /** Mark refs as manually ordered (auto-plan keeps their position). */
  markManualOrder: (refs: PlanItemRef[]) => void;
  /** Auto-plan trigger after a structural change (e.g. outcome add). */
  onChanged: (kind: string) => void;
  /** Open the task sheet for a task-backed row (falls back to inline
   *  outcome editing when absent or the row has no note). */
  onOpenTaskSheet?: (taskId: string) => void;
}

function planItemKey(item: DailyPlanItem): string {
  return `${item.itemRef.kind}:${
    item.itemRef.kind === "task" ? item.itemRef.taskId : item.itemRef.captureId
  }`;
}

export function TodayTop3({ tasks, notes, captures, markManualOrder, onChanged, onOpenTaskSheet }: TodayTop3Props) {
  const { t } = useTranslation();
  const { snapshot, mutate, settings } = useToday();
  const topLaneSize = settings.topLaneSize;

  const [announcement, setAnnouncement] = useState("");
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [editValue, setEditValue] = useState("");
  const [adding, setAdding] = useState(false);
  const [addOutcome, setAddOutcome] = useState("");
  const [addTaskId, setAddTaskId] = useState("");
  const [showMaxWarning, setShowMaxWarning] = useState(false);
  const [optimisticTop, setOptimisticTop] = useState<DailyPlanItem[] | null>(null);
  const orderMutationRef = useRef(0);

  const snapshotTop = useMemo(() => {
    const items = [...(snapshot?.plan?.top ?? [])];
    items.sort((a, b) => a.order - b.order);
    return items;
  }, [snapshot]);
  const top = optimisticTop ?? snapshotTop;

  const displayTitle = (item: DailyPlanItem) =>
    item.outcome ||
    (item.itemRef.kind === "task"
      ? noteTitle(item.itemRef, notes, t("today.task.untitled"))
      : resolveRefTitle(item.itemRef, captures));

  const pickerTasks = useMemo(() => {
    // Already-planned tasks (any lane) are excluded — adding one again would
    // duplicate its plan ref (React key collision, double-counted capacity).
    // Only the answer says which tasks these are.
    if (!notes) return [];
    const plan = snapshot?.plan;
    const notePathOf = (id: string) => notePath(id, notes);
    const planned = itemsByTask(
      [...(plan?.top ?? []), ...(plan?.flexible ?? []), ...(plan?.overflow ?? [])]
        .map((item) => item.itemRef)
        .filter((ref): ref is Extract<PlanItemRef, { kind: "task" }> => ref.kind === "task")
        .map((ref) => ref.taskId),
      (id) => id,
      notePathOf,
    );
    // A plan item for an id that two notes share would name neither of them.
    const seen = new Set<string>();
    const shared = new Set<string>();
    for (const { taskId } of tasks) {
      if (!taskId) continue;
      if (seen.has(taskId)) shared.add(taskId);
      seen.add(taskId);
    }
    return tasks.filter(
      (task) =>
        task.bucket !== "archive" &&
        task.bucket !== "backlog" &&
        task.status !== "done" &&
        task.status !== "cancelled" &&
        task.status !== "backlog" &&
        !shared.has(taskKeyOf(task)) &&
        canNameTask(task, notePathOf) &&
        !couldBeItem(task, notes) &&
        planned(task) === undefined,
    );
  }, [tasks, snapshot, notes]);

  const persistOrder = (
    ordered: DailyPlanItem[],
    moved: DailyPlanItem,
    to: number,
  ) => {
    if (!snapshot) return;
    const reindexed = ordered.map((item, index) => ({ ...item, order: index }));
    setOptimisticTop(reindexed);
    markManualOrder(reindexed.map((item) => item.itemRef));
    setAnnouncement(t("today.top3.moved", { title: displayTitle(moved), rank: to + 1 }));
    const rank = new Map(reindexed.map((item) => [planItemKey(item), item.order]));
    const rankOf = (item: DailyPlanItem) => rank.get(planItemKey(item)) ?? rank.size + item.order;
    const mutationId = ++orderMutationRef.current;
    void mutate(
      planEdit(snapshot.logicalDay, (plan) => ({
        ...plan,
        top: [...plan.top]
          .sort((a, b) => rankOf(a) - rankOf(b))
          .map((item, order) => ({ ...item, order })),
      })),
    ).finally(() => {
      if (orderMutationRef.current === mutationId) setOptimisticTop(null);
    });
  };

  const move = (from: number, to: number) => {
    if (!snapshot) return;
    if (to < 0 || to >= top.length || from === to) return;
    const next = [...top];
    const [moved] = next.splice(from, 1);
    next.splice(to, 0, moved);
    persistOrder(next, moved, to);
  };

  const pointerReorder = usePointerReorder({
    items: top,
    getId: planItemKey,
    onCommit: ({ items, draggedId, toIndex }) => {
      const moved = items.find((item) => planItemKey(item) === draggedId);
      if (moved) persistOrder(items, moved, toIndex);
    },
  });

  const handleRowKeyDown = (event: React.KeyboardEvent, index: number) => {
    if (!event.altKey) return;
    if (event.key === "ArrowUp") {
      event.preventDefault();
      move(index, index - 1);
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      move(index, index + 1);
    }
  };

  const startEdit = (index: number) => {
    const item = top[index];
    if (
      item?.itemRef.kind === "task" &&
      onOpenTaskSheet &&
      entryOfItem(notes?.items[item.itemRef.taskId])
    ) {
      onOpenTaskSheet(item.itemRef.taskId);
      return;
    }
    if (!item) return;
    setEditingKey(planItemKey(item));
    setEditValue(item.outcome ?? "");
  };

  const commitEdit = () => {
    if (editingKey === null || !snapshot) return;
    const edited = (items: DailyPlanItem[]) =>
      items.map((item) =>
        planItemKey(item) === editingKey ? { ...item, outcome: editValue.trim() || null } : item,
      );
    void mutate(
      planEdit(snapshot.logicalDay, (plan) => ({
        ...plan,
        top: edited(plan.top),
        flexible: edited(plan.flexible),
        overflow: edited(plan.overflow),
      })),
    );
    setEditingKey(null);
  };

  const openAdd = () => {
    if (top.length >= topLaneSize) {
      // Top 3 max enforced: warn instead of adding.
      setShowMaxWarning(true);
      return;
    }
    setAdding(true);
    setAddOutcome("");
    setAddTaskId(pickerTasks[0] ? taskKeyOf(pickerTasks[0]) : "");
  };

  const confirmAdd = () => {
    if (!snapshot || !addTaskId || top.length >= topLaneSize) return;
    // Stale picker selection guard: never add a ref already in the plan.
    const picked = pickerTasks.find((task) => taskKeyOf(task) === addTaskId);
    if (!picked) return;
    const estimateMinutes = picked.estimateMinutes ?? null;
    const item: DailyPlanItem = {
      itemRef: { kind: "task", taskId: addTaskId },
      lane: "top",
      order: top.length,
      outcome: addOutcome.trim() || null,
      estimateMinutes,
      estimateProvisional: estimateMinutes === null,
      pinned: false,
      proposedBlock: null,
      calendarSync: { status: "none" },
    };
    markManualOrder([...top, item].map((entry) => entry.itemRef));
    let full = false;
    void mutate(
      planEdit(snapshot.logicalDay, (plan) => {
        full = plan.top.length >= topLaneSize;
        const planned = [...plan.top, ...plan.flexible, ...plan.overflow].some(
          ({ itemRef }) =>
            itemRef.kind === "task" && sameNote(itemRef.taskId, addTaskId, notes),
        );
        if (planned || full) return null;
        return { ...plan, top: [...plan.top, { ...item, order: plan.top.length }] };
      }),
    ).then((next) => {
      if (!next && full) setShowMaxWarning(true);
      onChanged("tasks");
    });
    setAdding(false);
  };

  return (
    <section className="today-panel today-panel-top3" data-today-section="confirm">
      <header className="today-panel-header">
        <h3 className="today-panel-title">{t("today.panel.top3.title")}</h3>
      </header>
      <div className="today-panel-body">
        <div aria-live="polite" className="today-sr-only">
          {announcement}
        </div>
        {top.length === 0 ? (
          <p className="today-panel-empty">{t("today.top3.empty")}</p>
        ) : (
          <ol className="today-top3-list">
            {top.map((item, index) => {
              const id = planItemKey(item);
              const reorderState = pointerReorder.rowState(id);
              return (
                <li
                  key={id}
                  data-reorder-id={id}
                  className={[
                    "today-top3-row",
                    reorderState.dragging ? "is-dragging" : "",
                    reorderState.indicator ?? "",
                  ].filter(Boolean).join(" ")}
                  style={reorderState.style}
                  tabIndex={0}
                  onKeyDown={(event) => handleRowKeyDown(event, index)}
                >
                <button
                  type="button"
                  className="today-top3-grip"
                  aria-label={t("today.top3.reorder")}
                  title={t("today.top3.reorder")}
                  onPointerDown={(event) => pointerReorder.begin(event, id)}
                >
                  <GripVertical
                    size={14}
                    strokeWidth={1.9}
                    aria-hidden="true"
                  />
                </button>
                <span className="today-top3-rank">{index + 1}</span>
                {editingKey === id ? (
                  <input
                    className="today-top3-edit-input"
                    value={editValue}
                    onChange={(event) => setEditValue(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") commitEdit();
                      if (event.key === "Escape") setEditingKey(null);
                    }}
                    placeholder={t("today.top3.outcomePlaceholder")}
                    aria-label={t("today.top3.editOutcome")}
                  />
                ) : (
                  <span className="today-top3-title">{displayTitle(item)}</span>
                )}
                <span className="today-top3-actions">
                  <button
                    type="button"
                    className="today-icon-button today-icon-button-sm"
                    aria-label={t("today.top3.moveUp")}
                    title={t("today.top3.moveUp")}
                    onClick={() => move(index, index - 1)}
                    disabled={index === 0}
                  >
                    <ArrowUp size={14} strokeWidth={1.9} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="today-icon-button today-icon-button-sm"
                    aria-label={t("today.top3.moveDown")}
                    title={t("today.top3.moveDown")}
                    onClick={() => move(index, index + 1)}
                    disabled={index === top.length - 1}
                  >
                    <ArrowDown size={14} strokeWidth={1.9} aria-hidden="true" />
                  </button>
                  {editingKey === id ? (
                    <button
                      type="button"
                      className="today-icon-button today-icon-button-sm"
                      aria-label={t("today.top3.saveEdit")}
                      title={t("today.top3.saveEdit")}
                      onClick={commitEdit}
                    >
                      <Check size={14} strokeWidth={1.9} aria-hidden="true" />
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="today-icon-button today-icon-button-sm"
                      aria-label={t("today.top3.editOutcome")}
                      title={t("today.top3.editOutcome")}
                      onClick={() => startEdit(index)}
                    >
                      <Pencil size={14} strokeWidth={1.9} aria-hidden="true" />
                    </button>
                  )}
                </span>
                </li>
              );
            })}
          </ol>
        )}
        {showMaxWarning && top.length >= topLaneSize ? (
          <p className="today-top3-warning" role="alert">
            <TriangleAlert size={13} strokeWidth={1.9} aria-hidden="true" />
            {t("today.top3.maxWarning", { count: topLaneSize })}
          </p>
        ) : null}
        {adding ? (
          <div className="today-top3-addform">
            <input
              className="today-top3-edit-input"
              value={addOutcome}
              onChange={(event) => setAddOutcome(event.target.value)}
              placeholder={t("today.top3.outcomePlaceholder")}
              aria-label={t("today.top3.addOutcome")}
            />
            <select
              className="today-top3-select"
              value={addTaskId}
              onChange={(event) => setAddTaskId(event.target.value)}
              aria-label={t("today.top3.pickTask")}
            >
              {pickerTasks.map((task) => (
                <option key={taskKeyOf(task)} value={taskKeyOf(task)}>
                  {task.title}
                </option>
              ))}
            </select>
            <button
              type="button"
              className="today-icon-button today-icon-button-sm"
              aria-label={t("today.top3.confirmAdd")}
              title={t("today.top3.confirmAdd")}
              onClick={confirmAdd}
              disabled={!addTaskId}
            >
              <Check size={14} strokeWidth={1.9} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="today-icon-button today-icon-button-sm"
              aria-label={t("today.top3.cancelAdd")}
              title={t("today.top3.cancelAdd")}
              onClick={() => setAdding(false)}
            >
              <X size={14} strokeWidth={1.9} aria-hidden="true" />
            </button>
          </div>
        ) : (
          <button type="button" className="today-top3-add" onClick={openAdd} disabled={!snapshot || !notes}>
            <Plus size={14} strokeWidth={1.9} aria-hidden="true" />
            {t("today.top3.addOutcome")}
          </button>
        )}
      </div>
    </section>
  );
}
