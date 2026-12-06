import { join } from "node:path";
import { expect, test } from "@playwright/test";
import type {} from "../src/lib/e2eInvoke";
import { openModeRight, workspaceButton, workspaceTab } from "./helpers/workspace";

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(colorScheme, () => {
    test.use({ colorScheme });

    for (const [width, height] of [[1440, 900], [1280, 800], [1024, 700]] as const) {
      test(`keeps workspace chrome readable at ${width}x${height}`, async ({ page }) => {
        await page.setViewportSize({ width, height });
        await page.goto("/");
        await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);

        const directory = process.env.MARU_SHELL_SCREENSHOTS_DIR;
        const capture = async (workspace: string) => {
          if (directory) {
            await page.screenshot({
              path: join(directory, `${workspace}-${colorScheme}-${width}x${height}.png`),
              animations: "disabled",
            });
          }
        };

        await workspaceButton(page, "documents").click();
        await workspaceTab(page, "pkm").click();
        await openModeRight(page, "회의록");
        await expect(page.getByRole("tablist", { name: "문서", exact: true }).getByText("문서", { exact: true })).toHaveCount(1);
        await expect(page.locator(".workbench-secondary-surface .meetings-pane")).toBeVisible();
        await capture("documents");

        await workspaceButton(page, "today").click();
        await expect(page.getByRole("tablist", { name: "오늘", exact: true }).getByText("오늘", { exact: true })).toHaveCount(1);
        await expect(page.locator(".review-queue")).toBeVisible();
        await capture("today");

        await workspaceButton(page, "hub").click();
        const sidebar = page.locator(".sites-sidebar");
        await expect(sidebar).toBeVisible();
        const status = sidebar.getByRole("status");
        await expect(status).toBeVisible();
        await expect(status).toContainText("등록된 사이트가 없습니다.");
        if (width === 1024) {
          await expect(status).toHaveCSS("white-space", "nowrap");
          await expect(status).toHaveCSS("text-overflow", "ellipsis");
          await expect(status).toHaveAttribute("title", (await status.textContent()) ?? "");
        }
        await capture("sites");
      });
    }
  });
}
