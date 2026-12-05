import { expect, test } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.clear();
  });
});

test("keeps the full terminal renderer out of the collapsed startup path", async ({
  page,
}) => {
  await page.goto("/?startupProfile=1");

  await expect(page.getByRole("button", { name: "Sample Workspace", exact: true })).toBeVisible();
  await expect(page.locator(".terminal-panel.collapsed")).toBeVisible();
  await expect(page.locator(".native-terminal-view")).toHaveCount(0);

  const marks = await page.evaluate(() =>
    (
      (window as Window & {
        __MARU_STARTUP_PROFILE__?: { marks?: Array<{ name: string }> };
      }).__MARU_STARTUP_PROFILE__?.marks ?? []
    ).map((mark) => mark.name),
  );
  expect(marks).toContain("workspace:first-usable");
  expect(marks).not.toContain("terminal:full-mount-request");
});

for (const [legacyMode, expectedMode] of [
  ["agents", "today"],
  ["dashboard", "today"],
  ["gap", "drafts"],
] as const) {
  test(`restores legacy ${legacyMode} state on the supported surface`, async ({ page }) => {
    await page.addInitScript((mode) => {
      window.localStorage.setItem(
        "maru:settings:fallback:v1:mock://maru-sample-workspace",
        JSON.stringify({ ui: { activeAppMode: mode } }),
      );
    }, legacyMode);
    await page.goto("/");

    const surface = expectedMode === "today" ? ".today-pane" : ".drafts-pane";
    await expect(page.locator(surface)).toBeVisible();
    if (legacyMode === "gap") {
      await expect(
        page
          .locator(".drafts-pane")
          .getByRole("group", { name: "초안 보기" })
          .getByRole("button", { name: "승격 갭 분석" }),
      ).toHaveAttribute(
        "aria-pressed",
        "true",
      );
    }
  });
}
