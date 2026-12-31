import { expect, test } from "@playwright/test";
import { workspaceButton, workspaceTab } from "./helpers/workspace";

const labels = {
  ko: { settings: "설정", appearance: "외관", general: "일반", close: "닫기", palette: "명령 팔레트", tasks: "태스크 열기" },
  en: { settings: "Settings", appearance: "Appearance", general: "General", close: "Close", palette: "Command palette", tasks: "Open tasks" },
};

for (const locale of ["ko", "en"] as const) {
  for (const colorScheme of ["light", "dark"] as const) {
    test(`desktop navigation and settings fit both widths in ${locale} / ${colorScheme}`, async ({ page }) => {
      const text = labels[locale];
      await page.emulateMedia({ colorScheme });
      await page.addInitScript((lang) => localStorage.setItem("maru:locale:v1", lang), locale);
      await page.goto("/");
      const rail = page.locator(".activity-rail");
      await rail.getByRole("button", { name: text.palette, exact: true }).click();
      await page.locator(".cmdk-input input").fill(text.tasks);
      await page.locator(".cmdk-section").getByText(text.tasks, { exact: true }).click();
      await expect(workspaceTab(page, "tasks")).toHaveAttribute("aria-selected", "true");
      await workspaceButton(page, "documents").click();
      await workspaceTab(page, "pkm").focus();
      await page.keyboard.press("ArrowRight");
      await expect(workspaceTab(page, "files")).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(workspaceTab(page, "files")).toHaveAttribute("aria-selected", "true");
      const launch = rail.getByRole("button", { name: text.settings, exact: true });
      const settings = page.locator(".settings-overlay");
      const search = settings.locator(".settings-search input");
      for (const viewport of [{ width: 1440, height: 900 }, { width: 1024, height: 700 }]) {
        await page.setViewportSize(viewport);
        await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
        await expect(rail.locator('[aria-current="page"]')).toHaveCount(1);
        const tabs = page.locator(".workspace-host-tabs");
        await expect(tabs.getByRole("tab", { selected: true })).toHaveCount(1);
        expect(await tabs.evaluate((el) => el.scrollWidth <= el.clientWidth && el.clientHeight <= 36)).toBe(true);
        const status = page.locator(".agent-usage-bar");
        await expect(status.locator(".agent-usage-stat-value").first()).toBeVisible();
        const bar = await status.boundingBox();
        expect(bar!.y + bar!.height).toBeCloseTo(viewport.height, 0);
        expect(bar!.height).toBeLessThanOrEqual(30);

        await launch.focus();
        await page.keyboard.press("Enter");
        await expect(search).toBeFocused();
        const placeholderFits = await search.evaluate((input: HTMLInputElement) => {
          const context = document.createElement("canvas").getContext("2d")!;
          const style = getComputedStyle(input);
          context.font = `${style.fontSize} ${style.fontFamily}`;
          return context.measureText(input.placeholder).width <= input.clientWidth;
        });
        expect(placeholderFits).toBe(true);
        await expect(settings.locator(".settings-nav-label")).not.toHaveCount(0);
        const clipped = await settings.locator(".settings-nav-label").evaluateAll((items) =>
          items.filter((item) => item.scrollWidth > item.clientWidth + 1).map((item) => item.textContent));
        expect(clipped).toEqual([]);
        await search.fill(text.appearance);
        const tab = settings.getByRole("tab", { name: text.appearance, exact: true });
        await tab.click();
        const crumb = settings.locator(".settings-breadcrumb");
        await expect(crumb).toContainText(text.general);
        await expect(crumb).toContainText(text.appearance);
        await expect(settings.locator("#appearance-accent-color")).toBeVisible();
        const layout = await settings.locator(".system-body").evaluate((body) => {
          const column = body.querySelector(".settings-tab")!.getBoundingClientRect();
          const outer = body.getBoundingClientRect();
          const rows = [...body.querySelectorAll(".settings-row-control")].map((row) =>
            row.firstElementChild!.getBoundingClientRect().right);
          return {
            center: (column.left + column.right - outer.left - outer.right) / 2,
            spread: Math.max(...rows) - Math.min(...rows),
            overflow: body.scrollWidth - body.clientWidth,
          };
        });
        expect(Math.abs(layout.center)).toBeLessThanOrEqual(10);
        expect(layout.spread).toBeLessThanOrEqual(1);
        expect(layout.overflow).toBeLessThanOrEqual(1);
        await settings.getByRole("button", { name: text.close, exact: true }).click();
        await expect(settings).toBeHidden();
        await expect(launch).toBeFocused();
        await expect(workspaceTab(page, "files")).toHaveAttribute("aria-selected", "true");
      }
    });
  }
}

test("Ctrl+F in Settings leaves the document behind it alone", async ({ page }) => {
  await page.goto("/?window=settings&tab=appearance");
  const overlay = page.locator(".settings-overlay");
  const search = overlay.locator(".settings-search input");
  // The find bar only opens over a loaded document, so wait for one.
  await expect(page.locator(".document-tab-title").first()).toBeVisible();
  await expect(search).toBeFocused();
  await page.keyboard.press("Control+f");
  await expect(page.locator(".editor-find-bar")).toHaveCount(0);
  await expect(search).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(overlay).toBeHidden();
});

test("Ctrl+F stays in Settings after a shortcut field gave up the focus", async ({ page }) => {
  await page.goto("/?window=settings&tab=terminal");
  const overlay = page.locator(".settings-overlay");
  await expect(page.locator(".document-tab-title").first()).toBeVisible();
  // Settings focuses its search on the next frame; let that happen first.
  await expect(overlay.locator(".settings-search input")).toBeFocused();
  await overlay.locator(".terminal-shortcut-row input").first().press("Enter");
  await expect(page.locator("body")).toBeFocused();
  await page.keyboard.press("Control+f");
  await expect(page.locator(".editor-find-bar")).toHaveCount(0);
  await expect(overlay.locator(".settings-search input")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(overlay).toBeHidden();
});

test("Ctrl+F returns to Settings from a control behind it", async ({ page }) => {
  await page.goto("/?window=settings&tab=appearance");
  const overlay = page.locator(".settings-overlay");
  const search = overlay.locator(".settings-search input");
  await expect(page.locator(".document-tab-title").first()).toBeVisible();
  await expect(search).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(overlay.locator(":focus")).toHaveCount(0);
  await page.keyboard.press("Control+f");
  await expect(page.locator(".editor-find-bar")).toHaveCount(0);
  await expect(search).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(overlay).toBeHidden();
});

test("Ctrl+F returns to Settings from the command palette it covers", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".document-tab-title").first()).toBeVisible();
  await page.keyboard.press("Control+k");
  await expect(page.locator(".cmdk-shell input")).toBeFocused();
  await page.keyboard.press("Control+,");
  const overlay = page.locator(".settings-overlay");
  const search = overlay.locator(".settings-search input");
  await expect(search).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(page.locator(".cmdk-shell :focus")).toHaveCount(1);
  await page.keyboard.press("Control+f");
  await expect(page.locator(".editor-find-bar")).toHaveCount(0);
  await expect(search).toBeFocused();
  // The palette opened from Settings is covered too.
  await page.keyboard.press("Control+k");
  await page.keyboard.press("Control+k");
  await expect(page.locator(".cmdk-shell input")).toBeFocused();
  await page.keyboard.press("Control+f");
  await expect(search).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(overlay).toBeHidden();
});

test("Ctrl+F in a dialog above Settings does nothing", async ({ page }) => {
  await page.goto("/?window=settings&workPath=mock%3A%2F%2Fmaru-sample-workspace&tab=secrets");
  await expect(page.locator(".document-tab-title").first()).toBeVisible();
  await page.getByRole("button", { name: "새 텍스트 시크릿", exact: true }).click();
  const input = page.locator(".secret-editor-dialog input").first();
  // A trial click proves the dialog is on top.
  await input.click({ trial: true });
  await input.focus();
  await page.keyboard.press("Control+f");
  await expect(page.locator(".editor-find-bar")).toHaveCount(0);
  await expect(input).toBeFocused();
});

test("Ctrl+F keeps the focus in the quit dialog above Settings", async ({ page }) => {
  await page.goto("/?window=settings&tab=appearance");
  await expect(page.locator(".document-tab-title").first()).toBeVisible();
  await expect(page.locator(".settings-search input")).toBeFocused();
  // Only the native window opens this dialog, so the test adds its markup. It has no focus trap.
  await page.evaluate(() => {
    document.querySelector(".settings-overlay")!.insertAdjacentHTML(
      "afterend",
      '<div class="dialog-backdrop app-exit-dialog-backdrop"><section class="task-new-dialog" role="alertdialog"><button>quit</button></section></div>',
    );
  });
  const button = page.locator(".app-exit-dialog-backdrop button");
  await button.focus();
  await page.keyboard.press("Control+f");
  await expect(page.locator(".editor-find-bar")).toHaveCount(0);
  await expect(button).toBeFocused();
});

test("accent survives Settings search, Escape and reload", async ({ page }) => {
  await page.goto("/?window=settings&tab=appearance");
  const overlay = page.locator(".settings-overlay");
  const preset = overlay.locator(".accent-preset-swatch").nth(2);
  await preset.click();
  await expect(preset).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => page.evaluate(() => {
    const saved = localStorage.getItem("maru:settings:fallback:v1:mock://maru-sample-workspace");
    return saved && JSON.parse(saved).ui.accentColor;
  })).toBe("#33565c");
  await page.keyboard.press("Control+f");
  await expect(overlay.locator(".settings-search input")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(overlay).toBeHidden();
  await page.reload();
  await expect(preset).toHaveAttribute("aria-pressed", "true");
  await expect(overlay.locator("#appearance-accent-color")).toHaveValue("#33565c");
  const colors = await overlay.evaluate((node) => {
    const style = getComputedStyle(node);
    return ["--accent", "--focus-ring", "--rail-indicator"].map((token) => style.getPropertyValue(token).trim());
  });
  expect(colors).toEqual(["#33565c", "#33565c", "#33565c"]);
  await overlay.locator(".settings-back").click();
  await expect(overlay).toBeHidden();
});
