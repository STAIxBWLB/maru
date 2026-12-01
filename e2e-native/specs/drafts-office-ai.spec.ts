import assert from "node:assert/strict";
import type {} from "webdriverio";

async function waitFor(description: string, ready: () => Promise<boolean>): Promise<void> {
  await browser.waitUntil(ready, {
    timeout: 30_000,
    interval: 200,
    timeoutMsg: `native Drafts and Office AI flow stalled at ${description}`,
  });
}

async function clickRailMode(modeLabel: string): Promise<void> {
  await waitFor(`${modeLabel} rail button`, () => browser.execute((label: string) => {
    const button = [...document.querySelectorAll<HTMLButtonElement>(".activity-rail button")]
      .find((item) => item.getAttribute("aria-label") === label);
    if (!button) return false;
    button.click();
    return true;
  }, modeLabel));
}

describe("native Drafts gap and Office AI placement", () => {
  it("opens the Gap tab inside Drafts and reaches Office AI from its normal placement", async () => {
    await clickRailMode("아이디어");
    await waitFor("Drafts pane", () => browser.execute(() => Boolean(document.querySelector(".drafts-pane"))));

    await waitFor("Drafts Gap tab", () => browser.execute(() => {
      const tab = [...document.querySelectorAll<HTMLButtonElement>(".drafts-tabs button")]
        .find((item) => item.textContent?.trim() === "승격 갭 분석");
      if (!tab) return false;
      tab.click();
      return true;
    }));
    await waitFor("Gap pane in Drafts", () => browser.execute(() => Boolean(
      document.querySelector(".drafts-pane .gap-pane"),
    )));

    await waitFor("Ideas tab", () => browser.execute(() => {
      const tab = [...document.querySelectorAll<HTMLButtonElement>(".drafts-tabs button")]
        .find((item) => item.textContent?.trim() === "아이디어·초안");
      if (!tab) return false;
      tab.click();
      return true;
    }));
    await waitFor("Office AI settings", () => browser.execute(() => {
      const button = [...document.querySelectorAll<HTMLButtonElement>(".drafts-pane button")]
        .find((item) => item.textContent?.trim() === "업무 AI 및 자동화에서 일정 관리");
      if (!button) return false;
      button.click();
      return true;
    }));
    await waitFor("Office AI tab rendered in main settings", () => browser.execute(() => {
      const settings = document.querySelector(".settings-tab");
      return Boolean(settings?.textContent?.includes("업무 AI 및 자동화"));
    }));
  }).timeout(60_000);
});
