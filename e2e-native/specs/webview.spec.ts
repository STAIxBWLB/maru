// D-13 surface 1: the runner reads the real WKWebView DOM.
import assert from "node:assert/strict";
import type {} from "webdriverio";

import { FIXTURE_DOC_NAME } from "../helpers/fixtureWorkspace";
import { openNativeMode, openNativeWorkspace, workspaceRailSelector } from "../helpers/workspaceNavigation";

describe("native webview shell", () => {
  it("navigates the workspace rail and remembers the selected document tab", async () => {
    await waitForShellSurface(".activity-rail");
    const workspaceIds = await browser.execute(
      (selector: string) => Array.from(
        document.querySelectorAll<HTMLElement>(selector),
        (entry) => entry.dataset.workspaceId,
      ),
      workspaceRailSelector,
    );
    assert.deepEqual(workspaceIds, [
      "today", "intake", "work", "documents", "official", "knowledge", "hub",
    ]);

    await openNativeMode("files");
    await waitForShellSurface(".files-workbench");

    await openNativeWorkspace("today");
    await waitForShellSurface('.workspace-host-tabs [data-mode-id="review"][aria-selected="true"]');
    await waitForShellSurface(".files-workbench", false);
    await openNativeWorkspace("documents");
    await waitForShellSurface(".files-workbench");

    await openNativeMode("pkm");
    await waitForShellSurface(".document-list");
    await browser.waitUntil(() => browser.execute(
      (name: string) => document.querySelector(".document-list")?.textContent?.includes(name) ?? false,
      FIXTURE_DOC_NAME,
    ), {
      timeout: 30_000,
      timeoutMsg: `expected the document list to show the seeded "${FIXTURE_DOC_NAME}" document`,
    });
  });
});


async function waitForShellSurface(selector: string, visible = true): Promise<void> {
  await browser.waitUntil(
    () => browser.execute(
      (selector: string, visible: boolean) =>
        Boolean(document.querySelector(selector)?.getClientRects().length) === visible,
      selector,
      visible,
    ),
    { timeout: 30_000, interval: 250, timeoutMsg: `Expected ${selector} to be ${visible ? "visible" : "hidden"}` },
  );
}
