import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Capture invoke calls so wrapper argument shaping can be asserted without Rust.
const invoke = vi.fn(async (_cmd: string, _args?: unknown) => undefined as unknown);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
}));

import { IpcError } from "./ipcError";

import { agentRunStructuredLoop, skillsListSkills } from "./skills";

function enterTauri() {
  (globalThis as { window?: unknown }).window = { __TAURI_INTERNALS__: {} };
}

describe("skills invoke wrappers", () => {
  beforeEach(() => {
    invoke.mockClear();
    invoke.mockResolvedValue(undefined as unknown);
  });
  afterEach(() => {
    delete (globalThis as { window?: unknown }).window;
  });

  it("passes explicit adaptive provider selection through structured invocation metadata", async () => {
    enterTauri();
    await agentRunStructuredLoop({ provider: "codex", directive: "review", cwd: "/w", metadata: { origin: "skillCompose", adaptivePolicy: { enabled: true, workload: "auto", agent: "codex" } } });
    expect(invoke).toHaveBeenCalledWith("agent_run_structured_loop", expect.objectContaining({ provider: "codex", metadata: { origin: "skillCompose", adaptivePolicy: { enabled: true, workload: "auto", agent: "codex" } } }));
  });

  it("keeps the Agent Skills resolution error structured without retry", async () => {
    enterTauri();
    invoke.mockRejectedValueOnce({ code: "skill_resolution_failed", message: "original reason" });
    await expect(skillsListSkills("/work")).rejects.toBeInstanceOf(IpcError);
    expect(invoke).toHaveBeenCalledTimes(1);
  });

  it("lists skills from the cached registry by default", async () => {
    enterTauri();
    invoke.mockResolvedValue([]);
    await skillsListSkills("/work");
    expect(invoke).toHaveBeenCalledWith("skills_list_skills", {
      workPath: "/work",
      refresh: false,
    });
  });

  it("can request a full skills refresh explicitly", async () => {
    enterTauri();
    invoke.mockResolvedValue([]);
    await skillsListSkills("/work", { refresh: true });
    expect(invoke).toHaveBeenCalledWith("skills_list_skills", {
      workPath: "/work",
      refresh: true,
    });
  });

});
