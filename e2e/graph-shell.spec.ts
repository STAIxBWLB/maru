import { openMode } from "./helpers/workspace";
import { expect, test, type Page } from "@playwright/test";

// Graph shell geometry regression (V5). The original bug: with a RIGHT-DOCKED
// terminal open, entering graph mode collapsed the shell grid (implicit
// column) and the sigma canvas mounted at zero size. These specs pin the
// geometry at several viewports and across terminal dock/resize/maximize.

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (window.sessionStorage.getItem("maru:graph-shell-e2e:cleared") === "true") return;
    window.localStorage.clear();
    window.sessionStorage.setItem("maru:graph-shell-e2e:cleared", "true");
  });
});

async function enterGraph(page: Page) {
  await page.goto("/");
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();
}

async function expectShellGeometry(page: Page) {
  const view = page.locator(".graph-view");
  const viewBox = await view.boundingBox();
  expect(viewBox).not.toBeNull();
  if (!viewBox) return;
  expect(viewBox.width).toBeGreaterThan(420);
  expect(viewBox.height).toBeGreaterThan(0);

  // The sigma container (or the static fallback svg) fills the view.
  const canvasBox = await page.locator(".vmem-graph-canvas").boundingBox();
  expect(canvasBox).not.toBeNull();
  if (canvasBox) {
    expect(canvasBox.width).toBeGreaterThan(0);
    expect(canvasBox.height).toBeGreaterThan(0);
  }

  // No horizontal page overflow.
  const overflow = await page.evaluate(
    () => (document.scrollingElement?.scrollWidth ?? 0) > window.innerWidth,
  );
  expect(overflow).toBe(false);

  // Toolbar stays contained within .graph-view.
  const toolbarBox = await page.getByTestId("graph-toolbar").boundingBox();
  expect(toolbarBox).not.toBeNull();
  if (toolbarBox) {
    expect(toolbarBox.x).toBeGreaterThanOrEqual(viewBox.x - 1);
    expect(toolbarBox.x + toolbarBox.width).toBeLessThanOrEqual(viewBox.x + viewBox.width + 1);
  }
  const toolbarOverflow = await page.getByTestId("graph-toolbar").evaluate(
    (toolbar) => toolbar.scrollWidth > toolbar.clientWidth + 1,
  );
  expect(toolbarOverflow).toBe(false);

  // The side-by-side inspector stays inside the graph. Compact panels stack.
  const legend = page.locator(".vmem-graph-sidebar");
  if (viewBox.width > 780 && viewBox.height > 460) {
    const legendBox = await legend.boundingBox();
    if (legendBox) {
      expect(legendBox.x).toBeGreaterThanOrEqual(viewBox.x - 1);
      expect(legendBox.x + legendBox.width).toBeLessThanOrEqual(viewBox.x + viewBox.width + 1);
      expect(legendBox.y + legendBox.height).toBeLessThanOrEqual(viewBox.y + viewBox.height + 1);
    }
  }
}

const VIEWPORTS = [
  { width: 1920, height: 1200 },
  { width: 1440, height: 920 },
  { width: 1280, height: 720 },
  { width: 1024, height: 720 },
];

for (const viewport of VIEWPORTS) {
  test(`graph shell holds geometry at ${viewport.width}x${viewport.height}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await enterGraph(page);
    await expectShellGeometry(page);
  });
}

async function runCommandPaletteAction(page: Page, label: string) {
  await page.locator(".topbar-command-action").click();
  const input = page.locator(".cmdk-input input");
  await expect(input).toBeVisible();
  await input.fill(label);
  await page.locator(".cmdk-item", { hasText: label }).click();
}

test("bottom-docked terminal keeps graph geometry", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 920 });
  await page.goto("/");
  await page.locator(".terminal-title").click();
  await expect(page.locator(".terminal-panel")).not.toHaveClass(/collapsed/);
  await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-bottom/);
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await expectShellGeometry(page);
});

test("right-docked terminal keeps the graph canvas alive (original bug)", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 920 });
  await page.goto("/");
  await runCommandPaletteAction(page, "패널을 오른쪽에 배치");
  await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-right/);

  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();

  const viewBox = await page.locator(".graph-view").boundingBox();
  expect(viewBox).not.toBeNull();
  if (!viewBox) return;
  // No implicit-column collapse: the graph view sits immediately after the
  // 48px activity rail and keeps the >= 420px canvas guarantee.
  expect(viewBox.x).toBeLessThan(60);
  expect(viewBox.width).toBeGreaterThanOrEqual(420);
  await expectShellGeometry(page);

  const canvas = page.locator(".vmem-graph-canvas canvas").first();
  await expect(canvas).toBeVisible();
  const size = await canvas.boundingBox();
  expect(size?.width).toBeGreaterThan(0);
  expect(size?.height).toBeGreaterThan(0);
});

test("right-docked terminal resize keeps the graph canvas minimum", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await runCommandPaletteAction(page, "패널을 오른쪽에 배치");
  await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-right/);
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();

  // Drag the terminal resize handle 200px wider (to the left).
  const handle = page.locator(".terminal-resize-handle").first();
  const handleBox = await handle.boundingBox();
  expect(handleBox).not.toBeNull();
  if (!handleBox) return;
  const cx = handleBox.x + handleBox.width / 2;
  const cy = handleBox.y + handleBox.height / 2;
  await page.mouse.move(cx, cy);
  await page.mouse.down();
  await page.mouse.move(cx - 200, cy, { steps: 8 });
  await page.mouse.up();

  // The shell clamps: graph view never drops below the 420px canvas minimum.
  const viewBox = await page.locator(".graph-view").boundingBox();
  expect(viewBox).not.toBeNull();
  if (viewBox) expect(viewBox.width).toBeGreaterThanOrEqual(420);
  await expectShellGeometry(page);
});

test("terminal maximize hides and restore revives the graph canvas", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 920 });
  await page.goto("/");
  await runCommandPaletteAction(page, "패널을 오른쪽에 배치");
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();

  await page.getByRole("button", { name: "터미널 최대화" }).click();
  await expect(page.locator(".app-shell")).toHaveClass(/terminal-maximized/);

  await page.getByRole("button", { name: "터미널 원래 크기로" }).click();
  await expect(page.locator(".app-shell")).not.toHaveClass(/terminal-maximized/);
  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await expectShellGeometry(page);
});

// --- #327: panel graph lifecycle ------------------------------------------
// Closing the panel while Graph is the selected surface must release the
// graph node (renderer, WebGL contexts, FA2 worker); hiding it behind the
// terminal surface stops layout at once and releases the canvas after the
// grace period while GraphView state stays mounted.

async function canvasMounted(page: Page): Promise<boolean> {
  return (await page.locator(".vmem-graph-canvas canvas").count()) > 0;
}

test("closing the panel while Graph is selected releases the graph node and reopening revives it", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await page.getByLabel("패널에서 그래프 열기").click();
  const surface = page.getByTestId("panel-graph-surface");
  await expect(surface).toBeVisible();
  await expect(page.getByTestId("panel-graph-tab")).toHaveAttribute("aria-selected", "true");
  await expect(surface.locator(".graph-view")).toHaveCount(1);
  await expect.poll(() => canvasMounted(page)).toBe(true);

  // Close while Graph stays the selected tab (the exact transition that leaked).
  await page.locator(".terminal-panel").getByRole("button", { name: "패널 접기" }).click();
  await expect(page.locator(".terminal-panel")).toHaveClass(/collapsed/);
  await expect(page.locator(".tool-panel-graph .graph-view")).toHaveCount(0);
  await expect.poll(() => canvasMounted(page)).toBe(false);

  // Reopen: the graph reconstructs from authoritative data.
  await page.locator(".terminal-panel").getByRole("button", { name: "패널 열기" }).click();
  await expect(surface).toBeVisible();
  await expect(surface.locator(".graph-view")).toHaveCount(1);
  await expect.poll(() => canvasMounted(page)).toBe(true);
});

test("hidden graph pauses the live layout in place and preserves a manual pause", async ({ page }) => {
  // The small sample settles in a single batch. Publish one iteration per
  // batch and keep it moving long enough to toggle the panel. Both the
  // client and the worker still run the actual graph package.
  await page.addInitScript(() => {
    const messages: string[] = [];
    Object.assign(window, { __MARU_LAYOUT_MESSAGES__: messages });
    const layouts = new WeakSet<Worker>();
    Worker.prototype.postMessage = new Proxy(Worker.prototype.postMessage, {
      apply(send, worker, args) {
        const message = args[0];
        if (message?.type === "init" && message.graph?.positions instanceof Float32Array) {
          layouts.add(worker);
          args[0] = { ...message, batchMs: 0, convergedMovement: -1, maxIterations: 30_000 };
        }
        if (layouts.has(worker)) messages.push(message.type);
        return Reflect.apply(send, worker, args);
      },
    });
  });
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await page.getByLabel("패널에서 그래프 열기").click();
  const surface = page.getByTestId("panel-graph-surface");
  const terminal = page.locator(".terminal-panel").getByRole("tab", { name: "터미널" });
  const graph = page.getByTestId("panel-graph-tab");
  const status = surface.locator(".vmem-graph-status");
  await expect(status).toContainText("Laying out");
  // Check the installed client's markup and literal labels independently of
  // the host adapter, so a package upgrade points directly to a broken control.
  const controls = surface.locator(".vmem-graph-bar > button");
  await expect(controls.filter({ hasText: /^Pause layout$/ }), "Expected the live layout pause control").toHaveCount(1);
  const canvas = await surface.locator(".vmem-graph-canvas canvas").first().evaluateHandle(node => node);
  const messages = () => page.evaluate(() =>
    (window as unknown as { __MARU_LAYOUT_MESSAGES__: string[] }).__MARU_LAYOUT_MESSAGES__);
  const beforeHide = (await messages()).length;

  await terminal.click();
  await expect(surface).toBeHidden();
  await expect(controls.filter({ hasText: /^Resume layout$/ }), "Expected the hidden layout resume control").toHaveCount(1);
  await expect(status).toContainText("Layout paused");
  await graph.click();
  await expect(status).toContainText("Laying out");
  expect(await canvas.evaluate(node => node.isConnected)).toBe(true);

  await surface.getByRole("button", { name: "Pause layout" }).click();
  await expect(status).toContainText("Layout paused");
  await terminal.click();
  await graph.click();
  await expect(surface.getByRole("button", { name: "Resume layout" })).toBeVisible();
  await expect(status).toContainText("Layout paused");
  expect((await messages()).slice(beforeHide)).toEqual(["pause", "resume", "pause"]);
});

test("hidden graph surface suspends its canvas after the grace period and restores on reveal", async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem("maru:graph-suspend-grace-ms", "200");
  });
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await page.getByLabel("패널에서 그래프 열기").click();
  const surface = page.getByTestId("panel-graph-surface");
  await expect(surface).toBeVisible();
  await expect.poll(() => canvasMounted(page)).toBe(true);

  await page.locator(".terminal-panel").getByRole("tab", { name: "터미널" }).click();
  await expect(surface).toBeHidden();
  // GraphView stays mounted (selection/filters/positions survive)...
  await expect(surface.locator(".graph-view")).toHaveCount(1);
  // ...while the canvas is released after the (overridden) grace period.
  await expect(surface.getByTestId("graph-canvas-suspended")).toHaveCount(1);
  await expect.poll(() => canvasMounted(page)).toBe(false);

  await page.getByTestId("panel-graph-tab").click();
  await expect(surface).toBeVisible();
  await expect(surface.getByTestId("graph-canvas-suspended")).toHaveCount(0);
  await expect(surface.locator(".vmem-graph-canvas")).toBeVisible();
  await expect.poll(() => canvasMounted(page)).toBe(true);
});
