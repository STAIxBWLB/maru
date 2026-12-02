import type {} from "webdriverio";
import type { MaruAppMode } from "../../src/lib/settings";
import { getWorkspaceForMode, type WorkspaceId } from "../../src/lib/workspaceRegistry";

export const workspaceRailSelector = ".activity-rail button[data-workspace-id]";

async function clickShellButton(selector: string): Promise<void> {
  // Locate and activate in one WebKit command so a shell render cannot
  // invalidate a native element reference between lookup and click.
  await browser.waitUntil(
    () => browser.execute((selector: string) => {
      const button = document.querySelector<HTMLButtonElement>(selector);
      if (!button?.getClientRects().length || button.disabled) return false;
      button.click();
      return true;
    }, selector),
    { timeout: 30_000, interval: 250, timeoutMsg: `Missing shell navigation control: ${selector}` },
  );
}

export async function openNativeWorkspace(id: WorkspaceId): Promise<void> {
  await clickShellButton(`${workspaceRailSelector}[data-workspace-id="${id}"]`);
}

export async function openNativeMode(mode: MaruAppMode): Promise<void> {
  const workspace = getWorkspaceForMode(mode);
  if (!workspace) throw new Error(`No workspace contains native E2E mode ${mode}`);
  if (workspace.modes.length === 1) {
    await openNativeWorkspace(workspace.id);
    return;
  }

  const selector = `.workspace-host-tabs button[data-mode-id="${mode}"]`;
  const shown = await browser.execute(
    (selector: string) => Boolean(document.querySelector(selector)?.getClientRects().length),
    selector,
  );
  if (!shown) await openNativeWorkspace(workspace.id);
  await clickShellButton(selector);
}
