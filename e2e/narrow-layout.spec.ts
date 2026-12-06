import { expect, test } from "@playwright/test";
import { openMode } from "./helpers/workspace";

// #730: layout at the 1024 px minimum window width (tauri.conf.json minWidth).
test.use({ viewport: { width: 1024, height: 700 } });

const sites = [
  { id: "alpha", label: "Alpha Docs", url: "http://127.0.0.1:9/alpha" },
  { id: "bravo", label: "Bravo Board", url: "http://127.0.0.1:9/bravo" },
  { id: "charlie", label: "차트 대시보드", url: "http://127.0.0.1:9/charlie" },
  { id: "kakao", label: "Kakao Relay", url: "http://127.0.0.1:9/kakao" },
  { id: "kanban", label: "Kanban", url: "http://127.0.0.1:9/kanban" },
];

test("each narrow Sites entry has a distinct mark and accessible name", async ({ page }) => {
  await page.addInitScript((entries) => {
    localStorage.setItem("maru:locale:v1", "ko");
    localStorage.setItem("maru:sites:fallback:v1", JSON.stringify({ version: 1, sites: entries }));
  }, sites);
  // Fail favicon loads at once so every entry settles on its fallback mark.
  await page.route("http://127.0.0.1:9/**", (route) => route.abort());
  await page.goto("/");
  await openMode(page, "사이트");
  const sidebar = page.locator(".sites-sidebar");
  const items = sidebar.locator(".sites-item");
  await expect(items).toHaveCount(sites.length);
  await expect(sidebar.locator(".sites-item-initial")).toHaveCount(sites.length);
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
    return {
      text: initial?.textContent ?? null,
      background: initial ? getComputedStyle(initial).backgroundColor : null,
      width: box.width,
    };
  }));
  expect(marks.map((mark) => mark.text)).toEqual(["A", "B", "차", "K", "K"]);
  for (const mark of marks) expect(mark.width).toBeLessThanOrEqual(40);
  // Favicon-less sites sharing an initial must still look different at rest.
  const [kakao, kanban] = marks.slice(3);
  expect(kakao.background).not.toBe(kanban.background);
});

const gwsPath = "/Users/example/workspace/.local/share/dotfiles/tools/google-workspace-cli/versions/current/bin/gws";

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

  const field = settings.locator("#comms-gmail-gws-path");
  for (const tab of await settings.locator(".settings-sidebar").getByRole("tab").all()) {
    await tab.click();
    if (await field.count()) break;
  }
  await expect(field).toBeVisible();
  await field.fill(gwsPath);
  // Leave the caret at the start, as after clicking into the field, then blur.
  await field.evaluate((input: HTMLInputElement) => {
    input.setSelectionRange(0, 0);
    input.scrollLeft = 0;
  });
  await field.blur();
  const geometry = await field.evaluate((input: HTMLInputElement) => ({
    rowFill: input.getBoundingClientRect().width / input.closest(".settings-row")!.getBoundingClientRect().width,
    overflow: input.scrollWidth - input.clientWidth,
    scrollLeft: input.scrollLeft,
    tailGap: input.scrollWidth - (input.scrollLeft + input.clientWidth),
  }));
  expect(geometry.rowFill).toBeGreaterThan(0.85);
  expect(geometry.overflow).toBeGreaterThan(0);
  expect(geometry.scrollLeft).toBeGreaterThan(0);
  expect(geometry.tailGap).toBeLessThanOrEqual(1);

});

test("a saved overflowing path shows its tail on the first unfocused render", async ({ page }) => {
  await page.addInitScript((path) => {
    window.__MARU_E2E_INVOKE__ = {
      read_inbox_runtime_config: ({ defaults }) => {
        const base = defaults as { gmail: Record<string, unknown> };
        return { ...base, root: `${path}/${"archive/".repeat(10)}inbox`, gmail: { ...base.gmail, gws_path: path } };
      },
    };
  }, gwsPath);
  await page.goto("/?window=settings&tab=appearance");
  const settings = page.locator(".settings-overlay");
  await expect(settings.locator(".settings-content .settings-tab")).toBeVisible();
  const field = settings.locator("#comms-gmail-gws-path");
  for (const tab of await settings.locator(".settings-sidebar").getByRole("tab").all()) {
    await tab.click();
    if (await field.count()) break;
  }
  await expect(field).toHaveValue(gwsPath);
  const geometry = await field.evaluate((input: HTMLInputElement) => ({
    focused: document.activeElement === input,
    overflow: input.scrollWidth - input.clientWidth,
    scrollLeft: input.scrollLeft,
    tailGap: input.scrollWidth - (input.scrollLeft + input.clientWidth),
  }));
  expect(geometry.focused).toBe(false);
  expect(geometry.overflow).toBeGreaterThan(0);
  expect(geometry.scrollLeft).toBeGreaterThan(0);
  expect(geometry.tailGap).toBeLessThanOrEqual(1);

  // The Inbox root path field uses the same full-row tail display.
  const root = settings.locator("#inbox-runtime-root");
  for (const tab of await settings.locator(".settings-sidebar").getByRole("tab").all()) {
    await tab.click();
    if (await root.count()) break;
  }
  await expect(root).toHaveValue(`${gwsPath}/${"archive/".repeat(10)}inbox`);
  const rootGeometry = await root.evaluate((input: HTMLInputElement) => ({
    rowFill: input.getBoundingClientRect().width / input.closest(".settings-row")!.getBoundingClientRect().width,
    overflow: input.scrollWidth - input.clientWidth,
    scrollLeft: input.scrollLeft,
    tailGap: input.scrollWidth - (input.scrollLeft + input.clientWidth),
  }));
  expect(rootGeometry.rowFill).toBeGreaterThan(0.85);
  expect(rootGeometry.overflow).toBeGreaterThan(0);
  expect(rootGeometry.scrollLeft).toBeGreaterThan(0);
  expect(rootGeometry.tailGap).toBeLessThanOrEqual(1);
});

test("an inherited Tasks root path shows its tail in the placeholder (#738)", async ({ page }) => {
  const root = `/Users/someone/workspace/${"archive/".repeat(12)}tasks-root`;
  await page.addInitScript((path) => {
    window.__MARU_E2E_INVOKE__ = {
      read_workspace_config: () => ({ task_management: { root: path } }),
    };
  }, root);
  await page.goto("/?window=settings&tab=appearance");
  const settings = page.locator(".settings-overlay");
  await expect(settings.locator(".settings-content .settings-tab")).toBeVisible();
  const field = settings.locator("#tasks-settings-root");
  for (const tab of await settings.locator(".settings-sidebar").getByRole("tab").all()) {
    await tab.click();
    if (await field.count()) break;
  }
  // Clearing the app-level value leaves the workspace path as the placeholder.
  await field.fill("");
  await field.blur();
  await expect(field).toHaveAttribute("title", root);
  const placeholder = (await field.getAttribute("placeholder")) ?? "";
  expect(placeholder.startsWith("...")).toBe(true);
  expect(placeholder.endsWith("archive/tasks-root")).toBe(true);
  // A typed value hides the placeholder, so its tooltip goes too.
  await field.fill("tasks");
  await expect(field).not.toHaveAttribute("title", root);
});

test("an inherited Tasks root tail is cut on grapheme boundaries (#741)", async ({ page }) => {
  const family = "\u{1F469}\u200D\u2764\uFE0F\u200D\u{1F48B}\u200D\u{1F468}";
  // Dense emoji with no separators: most code-point cuts fall inside a cluster.
  const root = `/Users/someone/${family.repeat(40)}/tasks-root`;
  await page.addInitScript((path) => {
    window.__MARU_E2E_INVOKE__ = {
      read_workspace_config: () => ({ task_management: { root: path } }),
    };
  }, root);
  await page.goto("/?window=settings&tab=appearance");
  const settings = page.locator(".settings-overlay");
  await expect(settings.locator(".settings-content .settings-tab")).toBeVisible();
  const field = settings.locator("#tasks-settings-root");
  for (const tab of await settings.locator(".settings-sidebar").getByRole("tab").all()) {
    await tab.click();
    if (await field.count()) break;
  }
  await field.fill("");
  await field.blur();
  const segments = [...new Intl.Segmenter().segment(root)].map((part) => part.segment);
  const suffixes = new Set(segments.map((_, index) => segments.slice(index).join("")));
  // Sweep widths so a code-point cut would land inside an emoji at least once.
  for (let width = 160; width <= 300; width += 7) {
    await field.evaluate((node, px) => {
      node.style.width = `${px}px`;
    }, width);
    // Wait for this width's result: the placeholder must fit the current width.
    await expect
      .poll(() =>
        field.evaluate((node: HTMLInputElement) => {
          const style = getComputedStyle(node);
          const context = document.createElement("canvas").getContext("2d")!;
          context.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
          const room =
            node.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
          return node.placeholder.startsWith("...") && context.measureText(node.placeholder).width <= room;
        }),
      )
      .toBe(true);
    const tail = ((await field.getAttribute("placeholder")) ?? "").slice(3);
    expect(root.endsWith(tail)).toBe(true);
    expect(suffixes.has(tail)).toBe(true);
  }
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
