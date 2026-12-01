// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { agentRuntimeController } from "../../../lib/agentRuntimeModeStore";
import type { AgentRecord } from "../../../lib/agents";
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
    const inbox: AgentRecord = {
      id: "inbox-triage",
      skillName: "inbox-process",
      permissionMode: "inherit",
      prompt: "",
      kind: "background",
      runtime: "inherit",
      enabled: true,
      builtin: true,
      customized: false,
    };
    agents = [
      inbox,
      { ...inbox, id: "task-extract", skillName: "task-management", prompt: "   " },
      { ...inbox, id: "ideation-draft", skillName: "ideation-drafts", prompt: "Draft a weekly ideas roundup.", customized: true },
    ];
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

  it("offers approval only for a standalone automation with a nonblank prompt", async () => {
    const buttons = [...container.querySelectorAll("button")].filter((button) => button.textContent === "agents.schedule.add");
    expect(buttons).toHaveLength(1);
    expect(buttons[0].closest(".office-ai-automation")?.textContent).toContain("ideation-draft");
    expect(approve).not.toHaveBeenCalled();
    await act(async () => buttons[0].click());
    expect(approve).toHaveBeenCalledOnce();
    expect(mocks.addSchedule).toHaveBeenCalledWith(
      "/workspace",
      expect.objectContaining({ agentId: "ideation-draft", prompt: "Draft a weekly ideas roundup." }),
      "approval-id",
    );
  });
});
