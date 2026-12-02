import { describe, expect, it } from "vitest";

import { getRegisteredModeIds } from "./modeRegistry";
import { getWorkspaceForMode, getWorkspaceModes, WORKSPACES } from "./workspaceRegistry";

describe("workspace grouping", () => {
  it("assigns every registered office mode exactly once and leaves E2E separate", () => {
    const assigned = WORKSPACES.flatMap(({ modes }) => modes);
    expect(assigned.sort()).toEqual(getRegisteredModeIds().filter((mode) => mode !== "e2e").sort());
    expect(getWorkspaceForMode("e2e")).toBeNull();
    for (const workspace of WORKSPACES) {
      expect(getWorkspaceModes(workspace.id)).toEqual(workspace.modes);
      expect(workspace.defaultMode).toBe(workspace.modes[0]);
      for (const mode of workspace.modes) {
        expect(getWorkspaceForMode(mode)).toBe(workspace);
      }
    }
  });
});
