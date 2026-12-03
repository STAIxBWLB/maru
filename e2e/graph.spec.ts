import { openMode, workspaceButton, workspaceTab } from "./helpers/workspace";
import { expect, test, type Page } from "@playwright/test";

// Graph mode e2e (V5) — real-Sigma edition. Interactions are driven against
// the actual WebGL renderer via the dev-only window.__maruGraph bridge
// (localStorage "maru:e2e:graph-bridge" = "1", see graphBridge.ts): viewport
// points for mouse interactions, screen state for visual assertions, and
// freezeLayout() for determinism. Runs in web mode (isTauri=false →
// mockEntries fixture: 2 markdown notes + 1 unresolved frontmatter wikilink).

// The real WebGL renderer retains a residual flake after the camera-settle and
// GPU-overlay fixes: 5 failures before and 4 after over 102 local runs, at one
// worker as well as two. Retry only this spec on CI so unrelated E2E regressions
// remain hard failures; Playwright still reports a retried Graph pass as flaky.
//
// The drag test had its own cause on top of that residual — it was the one
// pointer interaction here that skipped the picking-buffer warm-up — and that
// is fixed. A drag failure is now a real signal rather than the known residual.
test.describe.configure({ retries: process.env.CI ? 2 : 0 });

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (window.sessionStorage.getItem("maru:graph-e2e:storage-cleared") === "true") return;
    window.localStorage.clear();
    window.localStorage.setItem("maru:e2e:graph-bridge", "1");
    // readMaruSettings namespaces the web-mode fallback key by workPath
    // (mock://maru-sample-workspace in web mode — see fixtures.MOCK_WORKSPACE_PATH).
    window.localStorage.setItem(
      "maru:settings:fallback:v1:mock://maru-sample-workspace",
      // minVisibleNeighbors 0: the mock glossary note has no links, and the
      // default threshold of 1 would hide it, shifting every count below.
      JSON.stringify({
        graph: {
          schemaVersion: 2,
          source: "workspace",
          profiles: { workspace: { minVisibleNeighbors: 0 } },
        },
      }),
    );
    window.sessionStorage.setItem("maru:graph-e2e:storage-cleared", "true");
  });
});

function watchForbiddenRequests(page: Page): string[] {
  const forbidden: string[] = [];
  page.on("request", (request) => {
    const url = request.url();
    if (
      url.includes("localhost:5500")
      || url.includes("fonts.googleapis.com")
      || url.includes("fonts.gstatic.com")
    ) {
      forbidden.push(url);
    }
  });
  return forbidden;
}

interface Bridge {
  state(): string;
  containerSize(): { width: number; height: number };
  containerRect(): { x: number; y: number; width: number; height: number };
  frames(): number;
  camera(): { x: number; y: number; ratio: number };
  cameraAnimating(): boolean;
  nodeViewportPoint(id: string): { x: number; y: number } | null;
  nodeScreenState(id: string): {
    visible: boolean;
    size: number | null;
    color: string | null;
    borderColor: string | null;
    favorite: boolean;
  };
  hoveredId(): string | null;
  nodePinned(id: string): boolean;
  nodeClickReady(id: string): boolean;
  layoutRunning(): boolean;
  freezeLayout(): void;
  resumeLayout(): void;
  fitView(): void;
  simulateContextLost(): void;
  requestRender(): void;
  graphStats(): { nodes: number; edges: number; visibleNodes: number; visibleEdges: number };
}

// NOTE: page.evaluate serializes its return value — the bridge's methods do
// not survive the trip. Every helper must invoke bridge methods INSIDE
// evaluate; never return the bridge object itself.
const stats = (page: Page) =>
  page.evaluate(() => (window as unknown as { __maruGraph: Bridge }).__maruGraph.graphStats());
const cameraState = (page: Page) =>
  page.evaluate(() => (window as unknown as { __maruGraph: Bridge }).__maruGraph.camera());
const containerRect = (page: Page) =>
  page.evaluate(() => (window as unknown as { __maruGraph: Bridge }).__maruGraph.containerRect());
const hoveredId = (page: Page) =>
  page.evaluate(() => (window as unknown as { __maruGraph: Bridge }).__maruGraph.hoveredId());
const nodePinned = (page: Page, id: string) =>
  page.evaluate((nodeId) => (window as unknown as { __maruGraph: Bridge }).__maruGraph.nodePinned(nodeId), id);
const nodeClickReady = (page: Page, id: string) =>
  page.evaluate((nodeId) => (window as unknown as { __maruGraph: Bridge }).__maruGraph.nodeClickReady(nodeId), id);

/** Enter graph mode at the wide tier, wait for the real renderer's first
 * frame, then freeze FA2 for determinism. Panels are canvas-first and open
 * only when a test needs them. */
async function enterGraph(page: Page) {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await page.waitForFunction(
    () => {
      const bridge = (window as unknown as { __maruGraph?: Bridge }).__maruGraph;
      return bridge != null && bridge.frames() > 0;
    },
    undefined,
    { timeout: 15_000 },
  );
  await page.evaluate(() => {
    const bridge = (window as unknown as { __maruGraph: Bridge }).__maruGraph;
    // Freeze before FA2 scatters the seed positions, then re-fit the camera
    // to the now-static graph so viewport points are onscreen and stable.
    bridge.freezeLayout();
    bridge.fitView();
  });
}

async function openFilters(page: Page) {
  const panel = page.getByTestId("graph-filter-panel");
  if (!(await panel.isVisible())) {
    await page.getByTestId("graph-toggle-filters").click();
  }
  await expect(panel).toBeVisible();
  return panel;
}

async function openSearch(page: Page) {
  const input = page.getByTestId("graph-search");
  if (!(await input.isVisible())) {
    await page.getByTestId("graph-search-toggle").click();
  }
  await expect(input).toBeVisible();
  return input;
}

async function openMore(page: Page) {
  const toggle = page.getByTestId("graph-more-menu");
  if ((await toggle.getAttribute("aria-expanded")) !== "true") {
    await toggle.click();
  }
}

async function openViewMenu(page: Page) {
  const toggle = page.getByTestId("graph-view-menu");
  if ((await toggle.getAttribute("aria-expanded")) !== "true") {
    await toggle.click();
  }
}

async function openSelectionDetails(page: Page) {
  const shelf = page.getByTestId("graph-selection-shelf");
  await expect(shelf).toBeVisible();
  await shelf.getByRole("button", { name: "선택", exact: true }).click();
  await expect(activeInspector(page)).toBeVisible();
}

async function openSelectedNode(page: Page, id: string) {
  await clickNode(page, id);
  const shelf = page.getByTestId("graph-selection-shelf");
  await expect(shelf).toBeVisible();
  await shelf.getByRole("button", { name: /열기/ }).click();
}

async function nodePoint(page: Page, id: string): Promise<{ x: number; y: number }> {
  // A viewport point is only usable while the graph is still. enterGraph()
  // freezes the layout, but that freeze does not stick: switching to the chain
  // view and back, toggling a filter, or unpinning all restart FA2 through
  // GraphCanvas's layoutEpoch/unpin effects. A running layout was measured
  // moving maru-project 11px (974.4,80.0 -> 965.0,86.0) between two reads in
  // one helper call — far enough for the click that follows to miss the node.
  // Re-freeze and read in the same evaluate so nothing can drift in between.
  const point = await page.evaluate((nodeId) => {
    const bridge = (window as unknown as { __maruGraph: Bridge }).__maruGraph;
    if (bridge.layoutRunning()) {
      bridge.freezeLayout();
      bridge.requestRender();
    }
    return bridge.nodeViewportPoint(nodeId);
  }, id);
  if (!point) throw new Error(`node "${id}" has no viewport point (missing or hidden)`);
  return point;
}

async function nodeCenterDistance(page: Page, id: string): Promise<number> {
  const [point, rect] = await Promise.all([nodePoint(page, id), containerRect(page)]);
  return Math.max(
    Math.abs(point.x - (rect.x + rect.width / 2)) / rect.width,
    Math.abs(point.y - (rect.y + rect.height / 2)) / rect.height,
  );
}

async function ensureNodeInViewport(page: Page, id: string) {
  const inset = 8;
  const readPosition = async () => {
    const [point, rect] = await Promise.all([nodePoint(page, id), containerRect(page)]);
    if (rect.width <= 0 || rect.height <= 0) {
      throw new Error(`graph canvas has no hittable bounds (${rect.width}x${rect.height})`);
    }
    return { point, rect };
  };
  const inside = (point: { x: number; y: number }, rect: { x: number; y: number; width: number; height: number }) =>
    point.x >= rect.x + inset
    && point.x <= rect.x + rect.width - inset
    && point.y >= rect.y + inset
    && point.y <= rect.y + rect.height - inset;

  let position = await readPosition();
  if (inside(position.point, position.rect)) return;

  await page.evaluate(() => {
    (window as unknown as { __maruGraph: Bridge }).__maruGraph.fitView();
  });
  await waitForCameraSettled(page);
  const frame = await page.evaluate(() => {
    const bridge = (window as unknown as { __maruGraph: Bridge }).__maruGraph;
    const current = bridge.frames();
    bridge.requestRender();
    return current;
  });
  await page.waitForFunction(
    (previousFrame) => (window as unknown as { __maruGraph: Bridge }).__maruGraph.frames() > previousFrame,
    frame,
  );
  position = await readPosition();
  if (!inside(position.point, position.rect)) {
    throw new Error(`node "${id}" remains outside the graph canvas after fit`);
  }
}

async function clickNode(page: Page, id: string, options?: { button?: "left" | "right"; modifiers?: ("Alt" | "Shift")[] }) {
  // Warm Sigma's GPU picking buffer through the same real pointer path users
  // take before clicking. Resolve the coordinate again after hover so the
  // click uses a fresh point even when a render updated the viewport.
  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  await hoverNode(page, id);
  const point = await nodePoint(page, id);
  if (options?.modifiers) {
    for (const modifier of options.modifiers) await page.keyboard.down(modifier);
  }
  await page.mouse.click(point.x, point.y, { button: options?.button ?? "left" });
  if (options?.modifiers) {
    for (const modifier of options.modifiers) await page.keyboard.up(modifier);
  }
}

async function waitForCameraSettled(page: Page) {
  await page.waitForFunction(
    () => !(window as unknown as { __maruGraph: Bridge }).__maruGraph.cameraAnimating(),
  );
}

async function waitForLayoutSettled(page: Page) {
  await page.waitForFunction(
    () => !(window as unknown as { __maruGraph: Bridge }).__maruGraph.layoutRunning(),
  );
}

async function dblclickNode(page: Page, id: string, options?: { fit?: boolean }) {
  // Wait for the current camera transition and its render before resolving a
  // pixel coordinate. Only fit when the caller revealed a potentially
  // offscreen node; otherwise preserve the interaction being tested.
  // Freeze a running layout before fitting (as ensureNodeInViewport does):
  // switching back from the chain view remounts GraphCanvas and restarts FA2,
  // and a fit taken mid-layout let the node drift to the canvas edge
  // afterwards, half under the topbar, where the pointer never hovers it (#347).
  const cameraStart = await page.evaluate((fit) => {
    const bridge = (window as unknown as { __maruGraph: Bridge }).__maruGraph;
    if (fit && bridge.layoutRunning()) bridge.freezeLayout();
    const frame = bridge.frames();
    if (fit) bridge.fitView();
    return { frame, animated: fit || bridge.cameraAnimating() };
  }, options?.fit === true);
  if (cameraStart.animated) await waitForCameraSettled(page);
  // Sigma resolves hover through a GPU picking buffer that only updates on
  // render. Force exactly one fresh frame at the settled camera before
  // hovering: capture the frame count FIRST, then request the render, so the
  // wait can neither race an already-landed frame (the old frames() > frame
  // hang under host load) nor hover against a stale picking buffer (CI miss).
  const settled = await page.evaluate(() => {
    const bridge = (window as unknown as { __maruGraph: Bridge }).__maruGraph;
    const frame = bridge.frames();
    bridge.requestRender();
    return frame;
  });
  await page.waitForFunction(
    (frame) => (window as unknown as { __maruGraph: Bridge }).__maruGraph.frames() > frame,
    settled,
  );
  // Real users move the pointer onto a node before double-clicking. Warming
  // Sigma's picking pass avoids Playwright's instantaneous pointer teleport
  // racing the hover/hit buffer. Hover only updates on mousemove: a move that
  // lands on a stale picking buffer never registers no matter how long the
  // poll waits, because a repeat move to the same pixel emits no event. Retry
  // with a 1px jiggle over a freshly requested frame instead (CI's software
  // GL can leave the first post-settle buffer stale).
  let point = await nodePoint(page, id);
  for (let attempt = 0; ; attempt += 1) {
    await page.mouse.move(point.x + (attempt % 2), point.y, { steps: 3 });
    try {
      await expect.poll(() => hoveredId(page), { timeout: 2_000 }).toBe(id);
      break;
    } catch (error) {
      if (attempt >= 3) throw error;
      await page.evaluate(() => {
        (window as unknown as { __maruGraph: Bridge }).__maruGraph.requestRender();
      });
      point = await nodePoint(page, id);
    }
  }
  await page.mouse.dblclick(point.x, point.y);
}

async function hoverNode(page: Page, id: string) {
  await ensureNodeInViewport(page, id);
  // Sigma resolves hover against its most recent GPU picking buffer. Filters
  // can change visible nodes before that buffer has caught up. Refresh it,
  // then sweep a few CSS pixels around the reported center: software WebGL
  // quantizes the color-picking buffer differently from viewport coordinates
  // after several contexts have been created in the same browser process.
  const offsets = [
    [0, 0],
    [-1, 0],
    [1, 0],
    [0, -1],
    [0, 1],
    [-2, 0],
    [2, 0],
    [0, -2],
    [0, 2],
    [-3, -1],
    [3, 1],
    [-1, 3],
    [1, -3],
  ] as const;
  for (let attempt = 0; ; attempt += 1) {
    const frame = await page.evaluate(() => {
      const bridge = (window as unknown as { __maruGraph: Bridge }).__maruGraph;
      const current = bridge.frames();
      bridge.requestRender();
      return current;
    });
    await page.waitForFunction(
      (previousFrame) =>
        (window as unknown as { __maruGraph: Bridge }).__maruGraph.frames() >
        previousFrame,
      frame,
    );
    const point = await nodePoint(page, id);
    await page.mouse.move(Math.round(point.x - 8), Math.round(point.y), {
      steps: 2,
    });
    for (const [dx, dy] of offsets) {
      await page.mouse.move(Math.round(point.x + dx), Math.round(point.y + dy));
      await page.waitForTimeout(32);
      if ((await hoveredId(page)) === id) return;
    }
    if (attempt >= 3) break;
  }
  await expect.poll(() => hoveredId(page), { timeout: 500 }).toBe(id);
}

const screenState = (page: Page, id: string) =>
  page.evaluate(
    (nodeId) => (window as unknown as { __maruGraph: Bridge }).__maruGraph.nodeScreenState(nodeId),
    id,
  );

// Radix Tabs forceMount keeps BOTH workbench panels in the DOM — visibility
// assertions must scope to the non-hidden tab content.
const activeInspector = (page: Page) =>
  page.locator('.graph-right-content:not([hidden]) [data-testid="graph-inspector"]');

test("enters graph mode, shows degraded hint, and renders the live graph", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  // Web mode has no vault-graph.json → degraded hint, no communities badge.
  await expect(page.getByTestId("graph-degraded-hint")).toBeVisible();
  await expect(page.getByTestId("graph-canvas")).toBeVisible();

  // 2 resolved mock notes are visible; the unresolved "[[Maru Project]]"
  // ghost is hidden by default.
  expect((await stats(page)).visibleNodes).toBe(2);
  await expect.poll(() => screenState(page, "maru-glossary").then((s) => s.visible)).toBe(true);
  expect(await screenState(page, "maru-project")).toMatchObject({ visible: false });

  // Show ghosts → the unresolved target appears.
  await openFilters(page);
  await page.getByLabel("미해소 링크 표시").check();
  await expect.poll(async () => (await stats(page)).visibleNodes).toBe(3);
  // Close the overlay before pointer interaction. The fitted meeting node can
  // legitimately sit beneath the right-side filter controls while they are
  // open, where a real pointer cannot reach the canvas.
  const filtersToggle = page.getByTestId("graph-toggle-filters");
  await filtersToggle.click();
  await expect(filtersToggle).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByTestId("graph-filter-panel")).toBeHidden();
  await expect.poll(() => screenState(page, "maru-project").then((s) => s.visible)).toBe(true);

  expect(forbidden).toEqual([]);
});

test("type filter narrows nodes; click selects, double-click opens the note", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);
  expect((await stats(page)).visibleNodes).toBe(2);

  // Type chip filter (mock notes: meeting + reference).
  const panel = await openFilters(page);
  await panel.getByRole("button", { name: "reference", exact: true }).click();
  await expect.poll(async () => (await stats(page)).visibleNodes).toBe(1);
  await panel.getByRole("button", { name: "reference", exact: true }).click();
  await expect.poll(async () => (await stats(page)).visibleNodes).toBe(2);

  // Search combobox lists the match; Enter selects + centers it.
  await (await openSearch(page)).fill("용어집");
  const results = page.getByTestId("graph-search-results");
  await expect(results).toBeVisible();
  await expect(results.getByRole("option")).toHaveCount(1);
  await page.getByTestId("graph-search").press("Enter");
  await openSelectionDetails(page);
  await expect(activeInspector(page)).toContainText("Maru 용어집");
  // Centered: settle the camera first, then poll. The wait alone is not a
  // guarantee - it can run before the animation has started and report idle -
  // so the poll still does the asserting.
  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  await expect
    .poll(async () => {
      const [point, rect] = await Promise.all([nodePoint(page, "maru-glossary"), containerRect(page)]);
      return Math.max(
        Math.abs(point.x - (rect.x + rect.width / 2)) / rect.width,
        Math.abs(point.y - (rect.y + rect.height / 2)) / rect.height,
      );
    })
    .toBeLessThan(0.25);

  // Double click opens the note in pkm.
  await dblclickNode(page, "maru-glossary");
  await expect(page.getByTestId("graph-mode")).toHaveCount(0);
  await expect(page.getByText("Maru 용어집").first()).toBeVisible();

  expect(forbidden).toEqual([]);
});

test("centering during layout settles once; re-layout does not replay the old center", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  // Centering can be requested while FA2 is still moving the graph. The
  // camera must follow the settled coordinates, not the request-time frame.
  await page.evaluate(() => {
    (window as unknown as { __maruGraph: Bridge }).__maruGraph.resumeLayout();
  });
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __maruGraph: Bridge }).__maruGraph.layoutRunning()))
    .toBe(true);
  await (await openSearch(page)).fill("용어집");
  await expect(page.getByTestId("graph-search-results")).toBeVisible();
  await page.getByTestId("graph-search").press("Enter");
  await openSelectionDetails(page);
  await expect(activeInspector(page)).toContainText("Maru 용어집");
  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  await expect
    .poll(async () => {
      const [point, rect] = await Promise.all([nodePoint(page, "maru-glossary"), containerRect(page)]);
      return Math.max(
        Math.abs(point.x - (rect.x + rect.width / 2)) / rect.width,
        Math.abs(point.y - (rect.y + rect.height / 2)) / rect.height,
      );
    })
    .toBeLessThan(0.25);

  // A later explicit re-layout is a new user action. It resets the camera to
  // the whole-graph view and must not replay the already-consumed search center.
  await openMore(page);
  await page.getByTestId("graph-relayout").click();
  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  const camera = await cameraState(page);
  expect(camera.x).toBeCloseTo(0.5, 2);
  expect(camera.y).toBeCloseTo(0.5, 2);
  expect(camera.ratio).toBeCloseTo(1, 2);
  await expect
    .poll(async () => {
      const [point, rect] = await Promise.all([nodePoint(page, "maru-glossary"), containerRect(page)]);
      return Math.max(
        Math.abs(point.x - (rect.x + rect.width / 2)) / rect.width,
        Math.abs(point.y - (rect.y + rect.height / 2)) / rect.height,
      );
    })
    .toBeGreaterThan(0.25);

  expect(forbidden).toEqual([]);
});

test("manual camera intent supersedes a stale center across renderer rebuild", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  await page.evaluate(() => {
    (window as unknown as { __maruGraph: Bridge }).__maruGraph.resumeLayout();
  });
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __maruGraph: Bridge }).__maruGraph.layoutRunning()))
    .toBe(true);
  await (await openSearch(page)).fill("용어집");
  await expect(page.getByTestId("graph-search-results")).toBeVisible();
  await page.getByTestId("graph-search").press("Enter");

  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  await expect.poll(() => nodeCenterDistance(page, "maru-glossary")).toBeLessThan(0.25);
  const centered = await cameraState(page);
  const canvas = page.getByTestId("graph-canvas");
  await canvas.focus();
  await canvas.press("ArrowRight");
  await waitForCameraSettled(page);
  const panned = await cameraState(page);
  expect(Math.hypot(panned.x - centered.x, panned.y - centered.y)).toBeGreaterThan(0.01);
  await openSelectionDetails(page);
  await expect(activeInspector(page)).toContainText("Maru 용어집");
  await page.getByRole("button", { name: "포커스 해제", exact: true }).click();
  await page.getByRole("button", { name: "확대", exact: true }).click();
  await waitForCameraSettled(page);
  const manual = await cameraState(page);
  expect(manual.ratio).toBeLessThan(panned.ratio);

  await page.evaluate(() => {
    const w = window as unknown as {
      __maruGraph: Bridge;
      __maruGraphBeforeRebuild?: Bridge;
    };
    w.__maruGraphBeforeRebuild = w.__maruGraph;
    const root = document.documentElement;
    root.setAttribute("data-theme", root.getAttribute("data-theme") === "dark" ? "light" : "dark");
  });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __maruGraph?: Bridge;
      __maruGraphBeforeRebuild?: Bridge;
    };
    return w.__maruGraph != null && w.__maruGraph !== w.__maruGraphBeforeRebuild;
  });
  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  await expect.poll(() => nodeCenterDistance(page, "maru-glossary")).toBeGreaterThan(0.25);

  const search = await openSearch(page);
  await search.fill("");
  await search.fill("용어집");
  await expect(page.getByTestId("graph-search-results")).toBeVisible();
  await search.press("Enter");
  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  await expect.poll(() => nodeCenterDistance(page, "maru-glossary")).toBeLessThan(0.25);

  expect(forbidden).toEqual([]);
});

test("ghost node click seeds the note-creation dialog (F3b) and chain view toggles (F3c)", async ({
  page,
}) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  // Decision-chain view — mock vault has no decisions → empty lanes message.
  await openViewMenu(page);
  await page.getByTestId("graph-chain-toggle").click();
  await expect(page.getByTestId("decision-chains")).toBeVisible();
  await expect(page.getByText("supersedes 연결이 있는 결정이 없습니다")).toBeVisible();
  await openViewMenu(page);
  await page.getByTestId("graph-view-graph").click();

  // Ghost double-click → NewDocumentDialog opens seeded with the unresolved target.
  await openFilters(page);
  await page.getByLabel("미해소 링크 표시").check();
  await expect.poll(() => screenState(page, "maru-project").then((s) => s.visible)).toBe(true);
  await dblclickNode(page, "maru-project", { fit: true });
  const dialog = page.locator(".dialog-content", { hasText: "새 Maru 문서" });
  await expect(dialog).toBeVisible();
  // Seeded with the unresolved wikilink target as the title prefill.
  await expect(dialog.getByRole("textbox").first()).toHaveValue(/Maru Project/i);

  expect(forbidden).toEqual([]);
});

test("hover highlights the 1-hop neighborhood and dims the rest", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  // The only edge in the mock vault runs meeting → ghost, so show ghosts to
  // give the meeting note a visible neighbor to highlight.
  await openFilters(page);
  await page.getByLabel("미해소 링크 표시").check();
  await expect.poll(async () => (await stats(page)).visibleNodes).toBe(3);
  const filtersToggle = page.getByTestId("graph-toggle-filters");
  await filtersToggle.click();
  await expect(page.getByTestId("graph-filter-panel")).toBeHidden();

  const glossaryBefore = await screenState(page, "maru-glossary");
  const ghostBefore = await screenState(page, "maru-project");

  // Hover the meeting node: the unrelated glossary dims, the ghost neighbor
  // keeps its color.
  await hoverNode(page, "maru-weekly-meeting");
  await expect
    .poll(() => hoveredId(page))
    .toBe("maru-weekly-meeting");
  const glossaryDimmed = await screenState(page, "maru-glossary");
  expect(glossaryDimmed.color).toBeTruthy();
  expect(glossaryDimmed.color).not.toBe(glossaryBefore.color);
  const ghostNeighbor = await screenState(page, "maru-project");
  expect(ghostNeighbor.color).toBe(ghostBefore.color);

  // Leaving the canvas clears the highlight.
  await filtersToggle.hover();
  await expect.poll(() => hoveredId(page)).toBe(null);
  const glossaryRestored = await screenState(page, "maru-glossary");
  expect(glossaryRestored.color).toBe(glossaryBefore.color);

  expect(forbidden).toEqual([]);
});

test("dragging a node moves it (pin) without selecting; alt-click unpins", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  // Warm Sigma's GPU picking buffer the same way clickNode does. enterGraph
  // ends on a 1ms camera animation and does not wait for the frame after it,
  // so nodeViewportPoint can report the fitted coordinate while the picking
  // buffer still holds the pre-fit frame. mouse.down() in that window resolves
  // to no node: Sigma emits downStage instead of downNode, the drag handler
  // never arms, and the moves pan the camera instead. Every assertion below
  // except the pin still passes in that case, which is why this test used to
  // fail on CI with nothing but "Expected: true, Received: false".
  await waitForLayoutSettled(page);
  await waitForCameraSettled(page);
  await hoverNode(page, "maru-glossary");

  const cameraBefore = await cameraState(page);
  const before = await nodePoint(page, "maru-glossary");
  await page.mouse.move(before.x, before.y);
  await page.mouse.down();
  // Keep the dragged node inside the canvas so the follow-up real-picking
  // Alt-click remains a valid pointer interaction near the lower edge.
  await page.mouse.move(before.x + 90, before.y + 20, { steps: 6 });
  await page.mouse.up();

  // The node moved and the camera did not. Either half alone is satisfied by a
  // camera pan, which is what a missed pick degrades into and what this test
  // could not previously tell apart from a real drag.
  const after = await nodePoint(page, "maru-glossary");
  expect(Math.hypot(after.x - before.x, after.y - before.y)).toBeGreaterThan(20);
  expect(await cameraState(page)).toMatchObject({
    x: cameraBefore.x,
    y: cameraBefore.y,
    ratio: cameraBefore.ratio,
  });
  await expect(activeInspector(page)).toHaveCount(0);
  await expect.poll(() => nodePinned(page, "maru-glossary")).toBe(true);
  await expect.poll(() => nodeClickReady(page, "maru-glossary")).toBe(true);

  // Alt-click unpins (releases the fixed flag) — smoke: no crash, no select.
  await clickNode(page, "maru-glossary", { modifiers: ["Alt"] });
  await expect.poll(() => nodePinned(page, "maru-glossary")).toBe(false);
  await expect(activeInspector(page)).toHaveCount(0);

  expect(forbidden).toEqual([]);
});

test("search-as-filter narrows the graph to matches", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);
  expect((await stats(page)).visibleNodes).toBe(2);

  // Off: search only highlights, count unchanged.
  await (await openSearch(page)).fill("용어집");
  await expect.poll(async () => (await stats(page)).visibleNodes).toBe(2);

  // On: the graph narrows to the match (glossary is an orphan, so no neighbors).
  await openMore(page);
  await page.getByTestId("graph-search-filter-toggle").click();
  await expect(page.getByTestId("graph-search-filter-toggle")).toHaveAttribute("aria-checked", "true");
  await expect.poll(async () => (await stats(page)).visibleNodes).toBe(1);
  await expect.poll(() => screenState(page, "maru-glossary").then((s) => s.visible)).toBe(true);

  expect(forbidden).toEqual([]);
});

test("graph view/filter settings persist across a mode switch", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  await openMore(page);
  await page.getByTestId("graph-search-filter-toggle").click();
  await openFilters(page);
  await page.getByLabel("미해소 링크 표시").check();

  // Leave graph (open a note), then return via the activity rail.
  await openSelectedNode(page, "maru-glossary");
  await expect(page.getByTestId("graph-mode")).toHaveCount(0);
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();

  // Both settings survived (seeded from persisted MaruSettings).
  await openMore(page);
  await expect(page.getByTestId("graph-search-filter-toggle")).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("graph-more-menu").click();
  await openFilters(page);
  await expect(page.getByLabel("미해소 링크 표시")).toBeChecked();

  expect(forbidden).toEqual([]);
});

test("keeps filter profiles isolated when switching graph sources", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  const filters = await openFilters(page);
  await filters.getByLabel("미해소 링크 표시").check();

  await openViewMenu(page);
  await page.getByRole("menuitemradio", { name: "지식", exact: true }).click();
  await expect(page.getByTestId("graph-view-menu")).toContainText("지식");
  await expect((await openFilters(page)).getByLabel("미해소 링크 표시")).not.toBeChecked();

  await openViewMenu(page);
  await page.getByRole("menuitemradio", { name: "Workspace", exact: true }).click();
  await expect(page.getByTestId("graph-view-menu")).toContainText("Workspace");
  await expect((await openFilters(page)).getByLabel("미해소 링크 표시")).toBeChecked();

  await openViewMenu(page);
  await page.getByRole("menuitemradio", { name: "지식", exact: true }).click();
  await expect((await openFilters(page)).getByLabel("미해소 링크 표시")).not.toBeChecked();

  expect(forbidden).toEqual([]);
});

test("saved views restore the current profile and can be deleted", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  await openFilters(page);
  await page.getByLabel("미해소 링크 표시").check();
  await expect.poll(async () => (await stats(page)).visibleEdges).toBe(1);

  await openViewMenu(page);
  await page.getByLabel("보기 이름").fill("Ghost review");
  await page.getByTitle("현재 보기 저장").click();
  await expect(page.getByText("Ghost review", { exact: true })).toBeVisible();
  await page.getByTestId("graph-view-menu").click();

  await page.getByLabel("미해소 링크 표시").uncheck();
  await expect.poll(async () => (await stats(page)).visibleEdges).toBe(0);

  await openViewMenu(page);
  await page.getByText("Ghost review", { exact: true }).click();
  await expect(page.getByLabel("미해소 링크 표시")).toBeChecked();
  await expect.poll(async () => (await stats(page)).visibleEdges).toBe(1);

  await openViewMenu(page);
  await page.getByLabel("저장된 보기 삭제").click();
  await expect(page.getByText("저장된 보기가 없습니다")).toBeVisible();

  expect(forbidden).toEqual([]);
});

test("Neighborhood opens the exact note as a Local graph target", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  await openSelectedNode(page, "maru-glossary");
  await expect(page.getByTestId("graph-mode")).toHaveCount(0);
  await openMode(page, "다이어그램");
  await expect(workspaceTab(page, "diagram")).toHaveAttribute("aria-selected", "true");
  await openMode(page, "문서");
  const showOutline = page.getByRole("button", { name: "오른쪽 패널 보이기" });
  if (await showOutline.count()) await showOutline.click();
  await page.getByRole("tab", { name: "개요", exact: true }).click();
  const openLocal = page.getByRole("button", { name: "그래프에서 보기" });
  await expect(openLocal).toBeVisible();
  await openLocal.click();

  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await expect(page.getByTestId("graph-focus-bar")).toContainText("Maru 용어집");
  await openViewMenu(page);
  await expect(page.getByTestId("graph-view-local")).toHaveAttribute("aria-checked", "true");

  await workspaceButton(page, "today").click();
  await workspaceButton(page, "knowledge").click();
  await expect(workspaceTab(page, "graph")).toHaveAttribute("aria-selected", "true");

  expect(forbidden).toEqual([]);
});

test("right-click opens the node context menu; Escape closes it", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  await clickNode(page, "maru-glossary", { button: "right" });
  const menu = page.getByTestId("graph-node-context-menu");
  await expect(menu).toBeVisible();
  await expect(menu).toContainText("Maru 용어집");

  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);

  expect(forbidden).toEqual([]);
});

test("favoriting a node from the inspector marks it on the canvas", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  await clickNode(page, "maru-glossary");
  await openSelectionDetails(page);
  expect((await screenState(page, "maru-glossary")).favorite).toBe(false);

  // Favorite → the nodeReducer flags the node. The bridge-observable cue is
  // stable even though selection emphasis owns the visible border.
  await page.getByTestId("graph-inspector-favorite").click();
  await expect
    .poll(() => screenState(page, "maru-glossary").then((s) => s.favorite))
    .toBe(true);

  await page.getByTestId("graph-inspector-favorite").click();
  await expect
    .poll(() => screenState(page, "maru-glossary").then((s) => s.favorite))
    .toBe(false);

  expect(forbidden).toEqual([]);
});

test("exports the current graph view as an SVG download", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);
  await expect(page.getByTestId("graph-canvas")).toBeVisible();

  // Web mode → chooseSaveFile returns null → direct blob download. The export
  // action lives in the More menu since V5.
  const downloadPromise = page.waitForEvent("download");
  await page.getByTestId("graph-more-menu").click();
  await page.getByTestId("graph-export-svg").click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toMatch(/^graph-\d{4}-\d{2}-\d{2}\.svg$/);

  expect(forbidden).toEqual([]);
});

test("GPU loss falls back to an interactive, exportable static graph", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  // Observe the transient overlay from inside the page: a MutationObserver
  // cannot miss a state that exists for only one render, unlike a poll.
  await page.evaluate(() => {
    const w = window as unknown as { __maruSawRecovery?: boolean };
    w.__maruSawRecovery = false;
    const seen = () =>
      document.querySelector('[data-testid="graph-gpu-recovery"]') !== null;
    const observer = new MutationObserver(() => {
      if (seen()) w.__maruSawRecovery = true;
    });
    observer.observe(document.body, { childList: true, subtree: true });
    (window as unknown as { __maruGraph: Bridge }).__maruGraph.simulateContextLost();
    if (seen()) w.__maruSawRecovery = true;
  });
  // The recovery overlay is a ~1s transient before the fallback swap, so
  // asserting it with a polling matcher races the transition. Assert the end
  // state, and prove the overlay actually rendered by catching it as it
  // appears rather than by sampling afterwards.
  await expect(page.locator("svg.graph-static-fallback")).toBeVisible({ timeout: 5_000 });
  expect(
    await page.evaluate(
      () => (window as unknown as { __maruSawRecovery?: boolean }).__maruSawRecovery,
    ),
  ).toBe(true);

  const downloadPromise = page.waitForEvent("download");
  await page.getByTestId("graph-more-menu").click();
  await page.getByTestId("graph-export-svg").click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toMatch(/^graph-\d{4}-\d{2}-\d{2}\.svg$/);

  expect(forbidden).toEqual([]);
});

test("enriched overlay renders the communities badge, legend, and color groups", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  // Opt into the mock community overlay (web mode has no vault-graph.json).
  // Registered after the beforeEach localStorage clear, so the flag survives.
  await page.addInitScript(() => {
    window.localStorage.setItem("maru:e2e:graph-overlay", "1");
  });
  await enterGraph(page);

  // The mock workspace has no vault, so origin coloring (the default) finds a
  // single class and keeps the canvas free of a meaningless color legend.
  await expect(page.getByTestId("graph-legend")).toHaveCount(0);
  await expect(page.getByTestId("graph-degraded-hint")).toHaveCount(0);

  // Opt into community colors and confirm the legend expands to the two mock
  // communities.
  const filters = await openFilters(page);
  await filters.getByTestId("graph-display-color-mode").selectOption("community");
  const legend = page.getByTestId("graph-legend");
  await expect(legend).toBeVisible();
  await expect(legend.locator(".graph-legend-item")).toHaveCount(2);

  // Communities are color groups: the two mock notes sit in different
  // communities and must render with different node fills.
  const meeting = await screenState(page, "maru-weekly-meeting");
  const glossary = await screenState(page, "maru-glossary");
  expect(meeting.color).toBeTruthy();
  expect(glossary.color).toBeTruthy();
  expect(meeting.color).not.toBe(glossary.color);

  // Origin coloring paints both notes with the same workspace color, and that
  // color is not the neutral grey.
  await filters.getByTestId("graph-display-color-mode").selectOption("neutral");
  const neutral = await screenState(page, "maru-weekly-meeting");
  await filters.getByTestId("graph-display-color-mode").selectOption("origin");
  await expect
    .poll(() => screenState(page, "maru-weekly-meeting").then((s) => s.color))
    .not.toBe(neutral.color);
  const originGlossary = await screenState(page, "maru-glossary");
  const originMeeting = await screenState(page, "maru-weekly-meeting");
  expect(originGlossary.color).toBe(originMeeting.color);

  expect(forbidden).toEqual([]);
});

test("toolbar, insights panel, and inspector surfaces render and respond", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await enterGraph(page);

  await expect(page.getByTestId("graph-toolbar")).toBeVisible();

  // The global search layer must not cover graph status/focus guidance.
  await openSearch(page);
  const searchBox = await page.locator(".graph-search-popover").boundingBox();
  const statusBox = await page.getByTestId("graph-degraded-hint").boundingBox();
  expect(searchBox).not.toBeNull();
  expect(statusBox).not.toBeNull();
  if (searchBox && statusBox) {
    expect(searchBox.y + searchBox.height).toBeLessThanOrEqual(statusBox.y);
  }

  // Insights are lazy and open only on demand.
  await page.getByTestId("graph-toggle-workbench").click();
  await expect(page.getByTestId("graph-insights")).toBeVisible();
  await expect(page.getByTestId("graph-insight-connect")).toHaveCount(0);

  // Selecting a node keeps the canvas primary and offers an explicit Details
  // action in the selection shelf.
  await clickNode(page, "maru-glossary");
  await openSelectionDetails(page);
  await expect(activeInspector(page)).toContainText("Maru 용어집");

  // Switch back to insights (Radix tabs keep role=tab).
  await page.getByRole("tab", { name: "인사이트" }).click();
  await expect(page.getByTestId("graph-insights")).toBeVisible();

  // Floating zoom cluster (zoom-in decreases the camera ratio).
  await page.getByTestId("graph-toggle-workbench").click();
  const ratioBefore = (await cameraState(page)).ratio;
  await page.getByRole("button", { name: "확대" }).click();
  await expect.poll(async () => (await cameraState(page)).ratio).toBeLessThan(ratioBefore);

  expect(forbidden).toEqual([]);
});

test("dense vault (1,200 nodes) reaches first meaningful render within budget", async ({ page }) => {
  const forbidden = watchForbiddenRequests(page);
  await page.addInitScript(() => {
    window.localStorage.setItem("maru:e2e:graph-dense", "1");
  });
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  const startedAt = Date.now();
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await page.waitForFunction(
    () => {
      const bridge = (window as unknown as { __maruGraph?: Bridge }).__maruGraph;
      return bridge != null && bridge.frames() > 0 && bridge.graphStats().visibleNodes > 0;
    },
    undefined,
    { timeout: 15_000 },
  );
  const elapsed = Date.now() - startedAt;
  const dense = await stats(page);
  expect(dense.nodes).toBe(1_200);
  expect(dense.visibleNodes).toBeGreaterThan(0);
  // Budget: 5s CI tolerance (SwiftShader software GL on shared runners; a
  // hardware-accelerated dev machine does this in ~1.5s).
  expect(elapsed).toBeLessThan(5_000);

  expect(forbidden).toEqual([]);
});
