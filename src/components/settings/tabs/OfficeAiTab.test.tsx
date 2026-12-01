// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { agentRuntimeController } from "../../../lib/agentRuntimeModeStore";
import { MOCK_BUILTIN_AGENTS, type AgentRecord } from "../../../lib/agents";
import { LocaleContext } from "../../../lib/i18n";
import { DEFAULT_MARU_SETTINGS } from "../../../lib/settings";
import { unmountReactRoot } from "../../../lib/testing/unmountReactRoot";
import { OfficeAiTab } from "./OfficeAiTab";

const mocks = vi.hoisted(() => ({
  listAgents: vi.fn(),
  upsertAgent: vi.fn(),
  listSchedules: vi.fn(),
  addSchedule: vi.fn(),
}));
vi.mock("../../../lib/agents", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../../lib/agents")>(),
  listAgents: mocks.listAgents,
  upsertAgent: mocks.upsertAgent,
}));
vi.mock("../../../lib/api", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../../lib/api")>(),
  listSchedules: mocks.listSchedules,
  addSchedule: mocks.addSchedule,
}));
vi.mock("./AiSettingsTab", () => ({ AiSettingsTab: () => null }));
vi.mock("../../agents/AgentsSettingsTab", () => ({ AgentsSettingsTab: () => null }));

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe("Office AI automations", () => {
  let agents: AgentRecord[];
  let container: HTMLDivElement;
  let root: Root;
  const approve = vi.fn(async () => "approval-id");

  beforeEach(async () => {
    vi.clearAllMocks();
    agents = MOCK_BUILTIN_AGENTS.map((agent) => ({ ...agent })).reverse();
    mocks.listAgents.mockImplementation(async () => agents);
    mocks.upsertAgent.mockImplementation(async (next: AgentRecord) => {
      agents = agents.map((agent) => agent.id === next.id ? next : agent);
      return next;
    });
    mocks.listSchedules.mockResolvedValue([]);
    await agentRuntimeController.refreshAgents();

    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () => root.render(
      <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key) => key }}>
        <OfficeAiTab workPath="/workspace" settings={DEFAULT_MARU_SETTINGS}
          onSettingsChange={() => {}} onConfirmApproval={approve} />
      </LocaleContext.Provider>,
    ));
  });

  afterEach(async () => {
    await unmountReactRoot(root);
    container.remove();
  });

  it("publishes an Office AI edit to the shared registry used by inbox features", async () => {
    const toggle = container.querySelector<HTMLButtonElement>('[role="switch"]')!;
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    await act(async () => toggle.click());
    expect(mocks.upsertAgent).toHaveBeenCalledWith(expect.objectContaining({ id: "inbox-triage", enabled: false }));
    expect(agentRuntimeController.getRegistrySlice().agents.find(({ id }) => id === "inbox-triage")?.enabled).toBe(false);
    expect(toggle.getAttribute("aria-checked")).toBe("false");
  });

  it("schedules a built-in only after its default blank prompt is edited and saved", async () => {
    const row = automationRow("ideationDraft");
    const scheduleButton = () => findScheduleButton(row);
    const input = row.querySelector("textarea")!;
    const save = [...row.querySelectorAll("button")]
      .find((button) => button.textContent === "system.officeAi.savePrompt")!;
    const prompt = "Draft a weekly ideas roundup.";

    expect(input.value).toBe("");
    expect(save.disabled).toBe(true);
    expect(scheduleButton()).toBeUndefined();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, prompt);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(scheduleButton()).toBeUndefined();
    expect(approve).not.toHaveBeenCalled();
    await act(async () => save.click());

    const button = scheduleButton();
    expect(button).toBeDefined();
    expect(mocks.upsertAgent).toHaveBeenCalledWith(expect.objectContaining({ id: "ideation-draft", prompt }));
    expect(mocks.addSchedule).not.toHaveBeenCalled();
    await act(async () => button!.click());
    expect(approve).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      kind: "scheduler.add",
      payloadPreview: expect.stringContaining(prompt),
    }));
    expect(mocks.addSchedule).toHaveBeenCalledWith(
      "/workspace",
      expect.objectContaining({ agentId: "ideation-draft", prompt }),
      "approval-id",
    );
  });

  function automationRow(label: string) {
    return [...container.querySelectorAll(".office-ai-automation")]
      .find((row) => row.textContent?.includes(`agents.builtin.${label}`))!;
  }

  function findScheduleButton(row: Element) {
    return [...row.querySelectorAll("button")]
      .find((button) => button.textContent === "agents.schedule.add");
  }

  it("lists every builtin and enables a disabled standalone agent without seeding schedules", async () => {
    expect(container.querySelectorAll(".office-ai-automation")).toHaveLength(MOCK_BUILTIN_AGENTS.length);
    const toggle = automationRow("gitSync").querySelector<HTMLButtonElement>('[role="switch"]')!;
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    await act(async () => toggle.click());
    expect(mocks.upsertAgent).toHaveBeenCalledWith(expect.objectContaining({ id: "git-sync", enabled: true }));
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(findScheduleButton(automationRow("vaultHygiene"))?.disabled).toBe(false);
    expect(approve).not.toHaveBeenCalled();
    expect(mocks.addSchedule).not.toHaveBeenCalled();
  });
});
