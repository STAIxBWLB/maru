import { useCallback, useEffect, useMemo, useState } from "react";
import type { ApprovalInput } from "../../../approval/ApprovalDialog";
import {
  addSchedule,
  listSchedules,
  removeSchedule,
  setScheduleEnabled,
} from "../../../lib/api";
import { AGENT_RUNTIME_CHOICES, upsertAgent, type AgentRecord, type RecommendedSchedule } from "../../../lib/agents";
import { agentRuntimeController, useAgentRegistrySlice } from "../../../lib/agentRuntimeModeStore";
import { useTranslation } from "../../../lib/i18n";
import type { MaruSettings } from "../../../lib/settings";
import type { SchedulerSchedule } from "../../../lib/types";
import { confirmDialog } from "../../../lib/confirmDialog";
import { SettingsSection } from "../SettingsSection";
import { SettingsRow } from "../SettingsRow";
import { AgentsSettingsTab } from "../../agents/AgentsSettingsTab";
import { Button } from "../../ui/Button";
import { CompactSelect, ModeHeader } from "../../ui/ModeChrome";
import { Toggle } from "../../ui/Toggle";
import { AiSettingsTab } from "./AiSettingsTab";

const OFFICE_AUTOMATION_IDS: readonly string[] = [
  "inbox-triage",
  "inbox-classify",
  "meeting-notes",
  "task-extract",
  "ideation-draft",
  "commit-message",
];

const SCHEDULE_ADD_APPROVAL_KIND = "scheduler.add";

interface OfficeAiTabProps {
  workPath: string;
  settings: MaruSettings;
  onSettingsChange: (settings: MaruSettings) => void;
  onConfirmApproval: (input: ApprovalInput) => Promise<string | null>;
}

export function OfficeAiTab({ workPath, settings, onSettingsChange, onConfirmApproval }: OfficeAiTabProps) {
  const { t } = useTranslation();
  const { agents } = useAgentRegistrySlice();
  const [schedules, setSchedules] = useState<SchedulerSchedule[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [scheduleDrafts, setScheduleDrafts] = useState<Record<string, RecommendedSchedule>>({});
  const officeAgents = useMemo(
    () => agents.filter((agent) => agent.builtin).sort((a, b) =>
      officeAutomationOrder(a.id) - officeAutomationOrder(b.id) || a.id.localeCompare(b.id)),
    [agents],
  );

  const refresh = useCallback(async () => {
    try {
      setSchedules(await listSchedules(workPath));
      setError(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }, [workPath]);

  useEffect(() => { void refresh(); }, [refresh]);

  const updateAgent = async (agent: AgentRecord, patch: Partial<AgentRecord>) => {
    setBusyId(agent.id);
    try {
      await upsertAgent({ ...agent, ...patch });
      await agentRuntimeController.refreshAgents();
      setError(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusyId(null);
    }
  };

  const toggleSchedule = async (schedule: SchedulerSchedule) => {
    setBusyId(schedule.id);
    try {
      await setScheduleEnabled(workPath, schedule.id, !schedule.enabled);
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusyId(null);
    }
  };

  const deleteSchedule = async (schedule: SchedulerSchedule) => {
    if (!(await confirmDialog(t("drafts.automation.removeConfirm", { name: schedule.name })))) return;
    setBusyId(schedule.id);
    try {
      await removeSchedule(workPath, schedule.id);
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusyId(null);
    }
  };

  const addAutomationSchedule = async (agent: AgentRecord) => {
    if (!canSchedule(agent)) return;
    const when = scheduleDrafts[agent.id] ?? agent.recommendedSchedule ?? { hour: 9, minute: 0, daysOfWeek: [] };
    setBusyId(agent.id);
    try {
      const approvalId = await onConfirmApproval({
        kind: SCHEDULE_ADD_APPROVAL_KIND,
        summary: t("agents.schedule.approval", { name: t(agent.labelKey ?? "agents.builtin.inboxTriage") }),
        target: workPath,
        payloadPreview: `${formatScheduleTime(when.hour, when.minute)} · ${agent.skillName}\n\n${agent.prompt}`,
      });
      if (!approvalId) return;
      await addSchedule(workPath, {
        name: t(agent.labelKey ?? "agents.builtin.inboxTriage"),
        skillId: agent.skillName,
        runtime: agent.runtime === "inherit" ? settings.ai.defaultRuntime : agent.runtime,
        prompt: agent.prompt,
        hour: when.hour,
        minute: when.minute,
        daysOfWeek: when.daysOfWeek,
        enabled: true,
        agentId: agent.id,
      }, approvalId);
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusyId(null);
    }
  };

  const allSchedules = schedules;

  return (
    <div className="settings-tab wide">
      <ModeHeader title={t("system.tab.ai")} subtitle={t("system.officeAi.description")} />
      <AiSettingsTab settings={settings} onSettingsChange={onSettingsChange} showHeader={false} />
      <AgentsSettingsTab workPath={workPath} settings={settings} onSettingsChange={onSettingsChange} />

      <SettingsSection title={t("system.officeAi.automation")} description={t("system.officeAi.automationHelp")} padded>
        {error ? <p role="alert" className="settings-hint">{error}</p> : null}
        {officeAgents.map((agent) => (
          <div className="office-ai-automation" key={agent.id}>
            <SettingsRow
              label={t(agent.labelKey ?? agent.id)}
              description={agent.skillName || undefined}
              control={<div className="office-ai-controls">
                <Toggle aria-label={t("system.officeAi.enabled", { name: t(agent.labelKey ?? agent.id) })}
                  checked={agent.enabled} disabled={busyId !== null}
                  onChange={(enabled) => void updateAgent(agent, { enabled })} />
                <CompactSelect aria-label={t("system.officeAi.runtime", { name: t(agent.labelKey ?? agent.id) })}
                  value={agent.runtime} disabled={busyId !== null}
                  onChange={(event) => void updateAgent(agent, { runtime: event.target.value as AgentRecord["runtime"] })}>
                  {AGENT_RUNTIME_CHOICES.map((runtime) =>
                    <option key={runtime} value={runtime}>
                      {t(runtime === "inherit" ? "agents.runtime.inherit" : `system.ai.runtime.${runtime}`)}
                    </option>)}
                </CompactSelect>
              </div>}
            />
            <AutomationPrompt
              key={agent.prompt}
              name={t(agent.labelKey ?? agent.id)}
              savedPrompt={agent.prompt}
              disabled={busyId !== null}
              onSave={(prompt) => void updateAgent(agent, { prompt })}
            />
            {canSchedule(agent) ? <ScheduleEditor agent={agent} value={scheduleDrafts[agent.id] ?? agent.recommendedSchedule ?? { hour: 9, minute: 0, daysOfWeek: [] }}
              disabled={busyId !== null} onChange={(value) => setScheduleDrafts((current) => ({ ...current, [agent.id]: value }))}
              onAdd={() => void addAutomationSchedule(agent)} /> : null}
          </div>
        ))}
      </SettingsSection>

      <SettingsSection title={t("system.officeAi.schedules")} description={t("system.officeAi.schedulesHelp")} padded>
        {allSchedules.length === 0 ? <p className="settings-hint">{t("system.officeAi.noSchedules")}</p> : allSchedules.map((schedule) => (
          <SettingsRow key={schedule.id} label={schedule.name}
            description={`${formatScheduleTime(schedule.hour, schedule.minute)} · ${schedule.daysOfWeek.length ? schedule.daysOfWeek.map((day) => t(`drafts.weekday.${day}`)).join(" ") : t("agents.schedule.daily")} · ${schedule.skillId}`}
            control={<div className="office-ai-controls">
              <Toggle aria-label={t("system.officeAi.scheduleEnabled", { name: schedule.name })}
                checked={schedule.enabled} disabled={busyId !== null} onChange={() => void toggleSchedule(schedule)} />
              <Button size="sm" variant="ghost" disabled={busyId !== null} onClick={() => void deleteSchedule(schedule)}>{t("agents.schedule.remove")}</Button>
            </div>} />
        ))}
      </SettingsSection>
    </div>
  );
}

function officeAutomationOrder(id: string): number {
  const index = OFFICE_AUTOMATION_IDS.indexOf(id);
  return index < 0 ? OFFICE_AUTOMATION_IDS.length : index;
}

function AutomationPrompt({ name, savedPrompt, disabled, onSave }: {
  name: string;
  savedPrompt: string;
  disabled: boolean;
  onSave: (prompt: string) => void;
}) {
  const { t } = useTranslation();
  const [prompt, setPrompt] = useState(savedPrompt);
  return (
    <div className="field">
      <label className="field">
        <span>{t("system.officeAi.prompt", { name })}</span>
        <textarea value={prompt} rows={2} disabled={disabled} onChange={(event) => setPrompt(event.target.value)} />
      </label>
      <Button size="sm" variant="secondary" disabled={disabled || prompt === savedPrompt} onClick={() => onSave(prompt)}>
        {t("system.officeAi.savePrompt")}
      </Button>
    </div>
  );
}

function canSchedule(agent: AgentRecord): agent is AgentRecord & { skillName: string } {
  return Boolean(agent.skillName.trim() && agent.prompt.trim());
}

function ScheduleEditor({ agent, value, disabled, onChange, onAdd }: {
  agent: AgentRecord;
  value: RecommendedSchedule;
  disabled: boolean;
  onChange: (value: RecommendedSchedule) => void;
  onAdd: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="office-ai-schedule-editor">
      <label className="field">
        <span>{t("agents.schedule.time")}</span>
        <input aria-label={`${t("agents.schedule.time")} ${t(agent.labelKey ?? agent.id)}`} type="time"
          value={`${String(value.hour).padStart(2, "0")}:${String(value.minute).padStart(2, "0")}`}
          onChange={(event) => {
            if (!event.target.value) return;
            const [hour, minute] = event.target.value.split(":").map(Number);
            onChange({ ...value, hour, minute });
          }} />
      </label>
      <div className="office-ai-schedule-days" role="group" aria-label={t("agents.schedule.days")}>
        {[0, 1, 2, 3, 4, 5, 6].map((day) => (
          <label key={day}>
            <input type="checkbox" checked={value.daysOfWeek.includes(day)}
              onChange={(event) => onChange({ ...value, daysOfWeek: event.target.checked
                ? [...value.daysOfWeek, day].sort()
                : value.daysOfWeek.filter((candidate) => candidate !== day) })} />
            <span>{t(`drafts.weekday.${day}`)}</span>
          </label>
        ))}
      </div>
      <Button size="sm" variant="secondary" disabled={disabled} onClick={onAdd}>{t("agents.schedule.add")}</Button>
    </div>
  );
}

function formatScheduleTime(hour: number, minute: number): string {
  return `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}
