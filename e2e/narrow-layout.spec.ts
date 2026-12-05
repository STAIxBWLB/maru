import { expect, test } from "@playwright/test";
import { openMode } from "./helpers/workspace";

// #730: layout at the 1024 px minimum window width (tauri.conf.json minWidth).
test.use({ viewport: { width: 1024, height: 700 } });

const sites = [
  { id: "alpha", label: "Alpha Docs", url: "http://127.0.0.1:9/alpha" },
  { id: "bravo", label: "Bravo Board", url: "http://127.0.0.1:9/bravo" },
  { id: "charlie", label: "차트 대시보드", url: "http://127.0.0.1:9/charlie" },
];

test("each narrow Sites entry has a distinct mark and accessible name", async ({ page }) => {
  await page.addInitScript((entries) => {
    localStorage.setItem("maru:locale:v1", "ko");
    localStorage.setItem("maru:sites:fallback:v1", JSON.stringify({ version: 1, sites: entries }));
  }, sites);
  await page.goto("/");
  await openMode(page, "사이트");
  const sidebar = page.locator(".sites-sidebar");
  const items = sidebar.locator(".sites-item");
  await expect(items).toHaveCount(sites.length);
  // The rail is collapsed at this width: actions and visible labels are gone.
  await expect(sidebar.locator(".sites-item-actions").first()).toBeHidden();

  for (const site of sites) {
    const button = sidebar.getByRole("button", { name: site.label, exact: true });
    await expect(button).toBeVisible();
    await expect(button.locator("xpath=..")).toHaveAttribute("title", new RegExp(`^${site.label} - `));
  }
  const marks = await items.evaluateAll((nodes) => nodes.map((node) => {
    const initial = node.querySelector(".sites-item-initial");
    const box = node.getBoundingClientRect();
    return { text: initial?.textContent ?? null, width: box.width, visible: box.width > 0 };
  }));
  expect(marks.map((mark) => mark.text)).toEqual(["A", "B", "차"]);
  for (const mark of marks) expect(mark.width).toBeLessThanOrEqual(40);
});

test("settings numeric fields share one width and path fields fill their row", async ({ page }) => {
  await page.goto("/?window=settings&tab=appearance");
  const settings = page.locator(".settings-overlay");
  const appearanceNumber = settings.locator('.settings-row-control input[type="number"]').first();
  await expect(appearanceNumber).toBeVisible();
  const appearanceWidth = (await appearanceNumber.boundingBox())!.width;

  const widths = new Set<number>([Math.round(appearanceWidth)]);
  for (const tab of await settings.locator(".settings-sidebar").getByRole("tab").all()) {
    await tab.click();
    const found = await settings.locator('.settings-row-control input[type="number"]').evaluateAll((fields) =>
      fields.filter((field) => field.getClientRects().length > 0).map((field) => Math.round(field.getBoundingClientRect().width)));
    for (const width of found) widths.add(width);
  }
  expect([...widths]).toHaveLength(1);

  const gwsPath = "/Users/example/.local/share/dotfiles/tools/gws/current/bin/gws";
  const field = settings.locator("#comms-gmail-gws-path");
  for (const tab of await settings.locator(".settings-sidebar").getByRole("tab").all()) {
    await tab.click();
    if (await field.count()) break;
  }
  await expect(field).toBeVisible();
  await field.fill(gwsPath);
  await field.blur();
  const geometry = await field.evaluate((input: HTMLInputElement) => {
    const row = input.closest(".settings-row")!.getBoundingClientRect();
    const box = input.getBoundingClientRect();
    return {
      rowFill: box.width / row.width,
      tailShown: input.scrollWidth <= input.clientWidth || input.scrollLeft + input.clientWidth >= input.scrollWidth - 1,
    };
  });
  expect(geometry.rowFill).toBeGreaterThan(0.85);
  expect(geometry.tailShown).toBe(true);
});

test("Studio step headers and check rows share one spacing", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("maru:locale:v1", "ko"));
  await page.goto("/");
  await openMode(page, "스튜디오");
  const studio = page.locator(".studio-pane");
  const heads = [];
  for (let index = 0; index < 7; index += 1) {
    await studio.locator(".studio-step-button").nth(index).click();
    heads.push(await studio.locator(".studio-step-panel").evaluate((panel) => {
      const head = panel.querySelector(".studio-step-head")!;
      const next = head.nextElementSibling;
      const headBox = head.getBoundingClientRect();
      return {
        top: Math.round(headBox.top - panel.getBoundingClientRect().top),
        height: Math.round(headBox.height),
        after: next ? Math.round(next.getBoundingClientRect().top - headBox.bottom) : null,
      };
    }));
  }
  for (const head of heads) expect(head).toEqual(heads[0]);

  // Guideline rows and export format rows use the same label and helper spacing.
  const rows = await page.evaluate(() => {
    const build = (listClass: string) => {
      const list = document.createElement("div");
      list.className = listClass;
      list.innerHTML = '<div class="studio-check-row"><label class="field"><span class="field-label">작성지침</span><input type="checkbox"><span class="field-helper">global</span></label></div>';
      document.querySelector(".studio-step-panel")!.append(list);
      const label = list.querySelector(".field-label")!;
      const helper = list.querySelector(".field-helper")!;
      const result = {
        display: getComputedStyle(label).display,
        gap: Math.round(helper.getBoundingClientRect().top - label.getBoundingClientRect().bottom),
        height: Math.round(list.getBoundingClientRect().height),
      };
      list.remove();
      return result;
    };
    return [build("studio-guideline-list"), build("studio-format-list")];
  });
  expect(rows[0]).toEqual(rows[1]);
});
