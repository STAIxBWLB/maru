import { join } from "node:path";
import { expect, test } from "@playwright/test";

const overlay = ".settings-overlay";
const rowFields = '.settings-row-control :is(input:not([type]), input:is([type="text"], [type="search"], [type="number"], [type="password"], [type="email"], [type="url"], [type="tel"], [type="time"], [type="date"], [type="color"]), textarea)';

const screenshotTabs = [
  { id: "preferences", field: ".settings-row-control textarea" },
  { id: "appearance", field: '.settings-row-control input[type="number"]' },
  { id: "inbox-channels", field: "#inbox-runtime-root" },
] as const;

test("setting rows share field chrome across the settings tabs", async ({ page }) => {
  await page.goto("/?window=settings");
  const settings = page.locator(overlay);
  await expect(settings.locator(".settings-content .settings-tab")).toBeVisible();
  const tabs = settings.locator(".settings-sidebar").getByRole("tab");
  let fieldCount = 0;
  for (const tab of await tabs.all()) {
    await tab.click();
    await expect(tab).toHaveAttribute("aria-selected", "true");
    const metrics = await settings.locator(rowFields).evaluateAll((fields) => fields
      .filter((field) => field.getClientRects().length > 0)
      .map((field) => {
        const style = getComputedStyle(field);
        return {
          actual: style.borderTopLeftRadius,
          expected: style.getPropertyValue("--radius-md").trim(),
        };
      }));
    for (const { actual, expected } of metrics) expect(actual).toBe(expected);
    fieldCount += metrics.length;
  }
  expect(fieldCount).toBeGreaterThan(0);
});

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(colorScheme, () => {
    test.use({ colorScheme, viewport: { width: 1440, height: 900 } });

    for (const { id, field } of screenshotTabs) {
      test(`${id} uses the shared field style and one search focus ring`, async ({ page }) => {
        await page.goto(`/?window=settings&tab=${id}`);
        const settings = page.locator(overlay);
        await expect(settings.locator(field).first()).toBeVisible();
        await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
        const search = settings.locator(".settings-search");
        const input = search.locator("input");
        await input.focus();
        await expect(input).toHaveCSS("outline-style", "none");
        await expect(input).toHaveCSS("box-shadow", "none");
        await expect(search).not.toHaveCSS("box-shadow", "none");
        const directory = process.env.MARU_SETTINGS_SCREENSHOTS_DIR;
        if (directory) await page.screenshot({ path: join(directory, `${id}-${colorScheme}.png`), animations: "disabled" });

        const rowInput = settings.locator(field).first();
        await rowInput.focus();
        await expect(rowInput).toHaveCSS("outline-style", "none");
        await expect(rowInput).not.toHaveCSS("box-shadow", "none");
        await expect(search).toHaveCSS("box-shadow", "none");
      });
    }
  });
}
