// D-13 surface 1: the runner reads the real WKWebView DOM.
import assert from "node:assert/strict";
import type {} from "webdriverio";

import { FIXTURE_DOC_NAME } from "../helpers/fixtureWorkspace";
import { openNativeMode, openNativeWorkspace, workspaceRailSelector } from "../helpers/workspaceNavigation";

describe("native webview shell", () => {
  it("navigates the workspace rail and remembers the selected document tab", async () => {
    const activityRail = await browser.$(".activity-rail");
    await activityRail.waitForDisplayed({ timeout: 30_000 });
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
    const files = await browser.$(".files-workbench");
    await files.waitForDisplayed({ timeout: 30_000 });

    await openNativeWorkspace("today");
    await (await browser.$('button[data-mode-id="today"]')).waitForDisplayed({ timeout: 30_000 });
    await files.waitForDisplayed({ timeout: 30_000, reverse: true });
    await openNativeWorkspace("documents");
    await files.waitForDisplayed({ timeout: 30_000 });

    await openNativeMode("pkm");
    const documentList = await browser.$(".document-list");
    await documentList.waitForDisplayed({ timeout: 30_000 });
    await browser.waitUntil(async () => (await documentList.getText()).includes(FIXTURE_DOC_NAME), {
      timeout: 30_000,
      timeoutMsg: `expected the document list to show the seeded "${FIXTURE_DOC_NAME}" document`,
    });
  });
});
