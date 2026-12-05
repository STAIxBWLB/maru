import { TasksPane } from "../../components/tasks/TasksPane";
import { planningModeController, useTasksModeSlice, useTodayModeSlice } from "../planningModeStore";
import type { ModeAdapterProps } from "../modeRegistry";

/** Dedicated lazy Tasks surface sharing the planning store's logical-day owner. */
export function TasksModeAdapter(_props: ModeAdapterProps) {
  const tasks = useTasksModeSlice();
  const today = useTodayModeSlice();
  if (!tasks.host) return null;
  const request = tasks.attentionRequest;
  const attention = request?.workPath === tasks.host.workPath ? request : null;
  return (
    <TasksPane
      {...tasks.host}
      logicalDay={today.logicalDay}
      attentionRequest={attention}
      onAttentionConsumed={attention ? () => planningModeController.consumeTaskAttention(attention) : undefined}
    />
  );
}
