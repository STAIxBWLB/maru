import { join } from "node:path";
import { expect, test } from "@playwright/test";
import type {} from "../src/lib/e2eInvoke";
import { workspaceButton, workspaceTab } from "./helpers/workspace";

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(colorScheme, () => {
    test.use({ colorScheme, timezoneId: "Asia/Seoul" });

    for (const [width, height] of [[1440, 900], [1024, 700]] as const) {
      for (const populated of [false, true]) {
        const state = populated ? "populated" : "empty";
        test(`shows the ${state} review queue at ${width}x${height}`, async ({ page }) => {
          await page.setViewportSize({ width, height });
          await page.clock.setFixedTime(new Date("2026-12-05T06:00:00Z"));
          await page.addInitScript((hasItems) => {
            const inbox = [
              { id: "budget", title: "공유대학 예산안 검토 요청", receivedAt: "2026-12-05T00:30:00Z" },
              { id: "brief", title: "교육과정 개편 회의 후속 자료와 초안", receivedAt: "2026-12-05T01:30:00Z" },
            ];
            window.__MARU_E2E_INVOKE__ = {
              scan_inbox_entries: () => hasItems ? inbox.map((item) => ({
                ...item, kind: "pendingItem", path: `/work/inbox/${item.id}`,
                relPath: `inbox/${item.id}`, channel: "email", status: "pending", intakeMode: "manual",
              })) : [],
              drafts_list: () => [],
              list_meeting_source_sessions: () => [],
              list_ai_missions: () => ({ records: [], issues: [] }),
              jobs_list: () => hasItems ? [{
                id: "daily-index", title: "일일 색인 갱신", description: "",
                installed: false, loaded: false, enabled: false, plistPath: "", label: "",
                schedule: { hour: 9, minute: 0, recoveryIntervalSeconds: 0, recoveryMode: "repeat", runAtLoad: false },
                lastExitCode: 1, lastRunAt: "2026-12-05T03:00:00Z",
              }] : [],
              vmem_proposal_list: () => hasItems ? [{
                id: "b10b4658-088b-4f6b-b41e-d38941077e70", vault: "fixture",
                path: "notes/education-program-retrospective.md", createdAt: "2026-12-05T04:00:00Z",
              }] : [],
            };
          }, populated);
          await page.goto("/");
          await workspaceButton(page, "today").click();
          await workspaceTab(page, "review").click();

          const queue = page.locator(".review-queue");
          await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
          await expect(queue.getByRole("heading", { name: "검토 대기", exact: true })).toBeVisible();
          await expect(queue.locator(".mode-header-subtitle")).toHaveText(`검토 대기 ${populated ? 4 : 0}건`);
          const rows = queue.locator("[data-review-item]");
          await expect(rows).toHaveCount(populated ? 4 : 0);
          if (!populated) {
            await expect(queue.locator(".empty-state")).toContainText("수신 대기 항목, 초안, 회의 원본");
          }
          expect(await queue.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);

          const directory = process.env.MARU_REVIEW_SCREENSHOTS_DIR;
          if (directory) await page.screenshot({ path: join(directory, `${state}-${colorScheme}-${width}x${height}.png`), animations: "disabled" });
        });
      }
    }
  });
}

test("stacks two source failures inside one review banner", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  await page.addInitScript(() => {
    window.__MARU_E2E_INVOKE__ = {
      scan_inbox_entries: () => { throw new Error("Inbox source is unavailable. Check its intake folder and try again."); },
      jobs_list: () => { throw new Error("Jobs source is unavailable. Check its workspace configuration and try again."); },
    };
  });
  await page.goto("/");
  await workspaceButton(page, "today").click();
  await workspaceTab(page, "review").click();

  const banner = page.locator(".review-queue").getByRole("alert");
  await expect(banner).toHaveCount(1);
  const messages = banner.locator("p");
  await expect(messages).toHaveCount(2);
  const [first, second] = await messages.evaluateAll((paragraphs) =>
    paragraphs.map((paragraph) => {
      const { x, top, bottom } = paragraph.getBoundingClientRect();
      return { x, top, bottom };
    }),
  );
  expect(second.x).toBe(first.x);
  expect(second.top).toBeGreaterThanOrEqual(first.bottom);
});
