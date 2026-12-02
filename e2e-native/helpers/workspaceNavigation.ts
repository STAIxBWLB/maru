import type {} from "webdriverio";
import type { MaruAppMode } from "../../src/lib/settings";
import { getWorkspaceForMode, type WorkspaceId } from "../../src/lib/workspaceRegistry";

export const workspaceRailSelector = ".activity-rail button[data-workspace-id]";

export async function openNativeWorkspace(id: WorkspaceId): Promise<void> {
  const button = await browser.$(`${workspaceRailSelector}[data-workspace-id="${id}"]`);
  await button.waitForDisplayed({ timeout: 30_000 });
  await button.click();
}

export async function openNativeMode(mode: MaruAppMode): Promise<void> {
  const workspace = getWorkspaceForMode(mode);
  if (!workspace) throw new Error(`No workspace contains native E2E mode ${mode}`);
  if (workspace.modes.length === 1) {
    await openNativeWorkspace(workspace.id);
    return;
  }

  const selector = `button[data-mode-id="${mode}"]`;
  if (!(await (await browser.$(selector)).isDisplayed())) {
    await openNativeWorkspace(workspace.id);
  }
  const tab = await browser.$(selector);
  await tab.waitForDisplayed({ timeout: 30_000 });
  await tab.click();
}
