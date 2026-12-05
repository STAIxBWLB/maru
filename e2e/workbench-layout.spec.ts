import { openMode, openModeRight, workspaceButton, workspaceTab } from "./helpers/workspace";
import { expect, test, type Page } from "@playwright/test";
import { DEFAULT_MARU_SETTINGS } from "../src/lib/settings";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (window.sessionStorage.getItem("maru:e2e:layout-storage-cleared") === "true") return;
    window.localStorage.clear();
    window.sessionStorage.setItem("maru:e2e:layout-storage-cleared", "true");
  });
});

async function dockTerminalRight(page: Page) {
  await page.locator(".topbar-command-action").click();
  const input = page.locator(".cmdk-input input");
  await input.fill("패널을 오른쪽에 배치");
  await page.locator(".cmdk-item", { hasText: "패널을 오른쪽에 배치" }).click();
}

const PRIMARY_MODES = [
  ["스크래치패드", ".scratchpad-workspace"],
  ["파일", ".files-workbench"],
  ["인박스", ".inbox-pane"],
  ["메시지", ".comms-pane"],
  ["회의록", ".meetings-pane"],
  ["오늘", ".today-pane"],
  ["태스크", ".tasks-pane"],
  ["아이디어", ".drafts-pane"],
  ["프로젝트", ".catalog-pane"],
  ["스튜디오", ".studio-pane"],
  ["사이트", ".sites-pane"],
  ["그래프", ".graph-view"],
  ["다이어그램", ".maru-diagram"],
] as const;

async function readPersistedLayout(page: Page) {
  return page.evaluate(() => {
    for (let index = 0; index < window.localStorage.length; index += 1) {
      const key = window.localStorage.key(index);
      if (!key?.startsWith("maru:settings:fallback:v1:")) continue;
      const raw = window.localStorage.getItem(key);
      if (!raw) continue;
      return (JSON.parse(raw) as { ui?: { layout?: Record<string, unknown> } }).ui?.layout ?? null;
    }
    return null;
  });
}

for (const width of [1024, 1280, 1440]) {
  test(`keeps Docs usable with terminal right and an editor split at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.goto("/");
    await dockTerminalRight(page);

    const workbench = page.locator(".app-workbench");
    const documents = workbench.locator(".document-list");
    const outline = workbench.locator(".outline-pane");
    const singleEditor = workbench.locator(".editor-split-shell > .editor-pane");
    await expect(documents).toBeVisible();
    await expect(outline).toBeVisible();
    await expect(singleEditor).toBeVisible();

    const [workbenchBox, documentsBox, editorBox, outlineBox, terminalBox] =
      await Promise.all([
        workbench.boundingBox(),
        documents.boundingBox(),
        singleEditor.boundingBox(),
        outline.boundingBox(),
        page.locator(".terminal-panel").boundingBox(),
      ]);
    expect(workbenchBox).not.toBeNull();
    expect(documentsBox).not.toBeNull();
    expect(editorBox).not.toBeNull();
    expect(outlineBox).not.toBeNull();
    expect(terminalBox).not.toBeNull();
    if (!workbenchBox || !documentsBox || !editorBox || !outlineBox || !terminalBox) return;
    expect(workbenchBox.width).toBeGreaterThanOrEqual(735);
    expect(documentsBox.width).toBeGreaterThan(180);
    expect(editorBox.width).toBeGreaterThanOrEqual(300);
    expect(outlineBox.width).toBeGreaterThan(160);
    expect(terminalBox.x).toBeGreaterThanOrEqual(workbenchBox.x + workbenchBox.width - 1);
    expect(await documents.locator(".list-scroll").evaluate((element) =>
      getComputedStyle(element).overflowY,
    )).toBe("auto");
    expect(await outline.locator(".right-pane-tabs").evaluate((element) =>
      getComputedStyle(element).overflowY,
    )).toBe("auto");
    expect(
      await documents.evaluate((element) => element.scrollWidth <= element.clientWidth + 1),
    ).toBe(true);
    expect(
      await documents.locator(".list-header").evaluate(
        (element) => element.scrollWidth <= element.clientWidth + 1,
      ),
    ).toBe(true);

    await page.getByRole("button", {
      name: "마크다운 소스와 미리보기를 나란히 열기",
    }).click();
    const splitPanes = workbench.locator(".editor-split-shell.split > .editor-pane");
    await expect(splitPanes).toHaveCount(2);
    await expect(outline).toBeVisible();
    const terminalPanel = page.locator(".terminal-panel");
    const [
      splitWorkbenchBox,
      splitDocumentsBox,
      splitOutlineBox,
      leftBox,
      rightBox,
      splitTerminalBox,
    ] = await Promise.all([
      workbench.boundingBox(),
      documents.boundingBox(),
      outline.boundingBox(),
      splitPanes.nth(0).boundingBox(),
      splitPanes.nth(1).boundingBox(),
      terminalPanel.boundingBox(),
    ]);
    expect(splitWorkbenchBox).not.toBeNull();
    expect(splitDocumentsBox).not.toBeNull();
    expect(splitOutlineBox).not.toBeNull();
    expect(leftBox).not.toBeNull();
    expect(rightBox).not.toBeNull();
    expect(splitTerminalBox).not.toBeNull();
    if (
      !splitWorkbenchBox ||
      !splitDocumentsBox ||
      !splitOutlineBox ||
      !leftBox ||
      !rightBox ||
      !splitTerminalBox
    ) return;
    expect(splitWorkbenchBox.width).toBeGreaterThanOrEqual(735);
    expect(splitDocumentsBox.width).toBeGreaterThanOrEqual(180);
    expect(splitOutlineBox.width).toBeGreaterThanOrEqual(140);
    expect(leftBox.width).toBeGreaterThanOrEqual(190);
    expect(rightBox.width).toBeGreaterThanOrEqual(190);
    expect(splitTerminalBox.width).toBeGreaterThanOrEqual(220);
    expect(splitTerminalBox.x).toBeGreaterThanOrEqual(
      splitWorkbenchBox.x + splitWorkbenchBox.width - 1,
    );
    for (const pane of await splitPanes.all()) {
      expect(
        await pane.evaluate((element) => element.scrollWidth <= element.clientWidth + 1),
      ).toBe(true);
    }
    for (const surface of [
      terminalPanel,
      terminalPanel.locator(".terminal-header"),
      terminalPanel.locator(".terminal-workspace"),
      terminalPanel.locator(".terminal-main"),
      terminalPanel.locator(".terminal-body"),
      documents,
      documents.locator(".list-header"),
    ]) {
      expect(
        await surface.evaluate((element) => element.scrollWidth <= element.clientWidth + 1),
      ).toBe(true);
    }
    const terminalWorkspaceSize = await terminalPanel.locator(".terminal-workspace").evaluate(
      (element) => ({ width: element.clientWidth, height: element.clientHeight }),
    );
    expect(terminalWorkspaceSize.width).toBeGreaterThan(0);
    expect(terminalWorkspaceSize.height).toBeGreaterThan(0);
    const terminalBodySize = await terminalPanel.locator(".terminal-body").evaluate(
      (element) => ({ width: element.clientWidth, height: element.clientHeight }),
    );
    expect(terminalBodySize.width).toBeGreaterThanOrEqual(190);
    expect(terminalBodySize.height).toBeGreaterThan(0);
    if (width === 1024) {
      const compactSidebar = terminalPanel.locator(".terminal-session-sidebar");
      const compactSidebarBox = await compactSidebar.boundingBox();
      expect(compactSidebarBox).not.toBeNull();
      if (compactSidebarBox) expect(compactSidebarBox.width).toBeLessThanOrEqual(43);
      // Responsive compaction must not mutate the session-local user state.
      await expect(
        compactSidebar.getByRole("button", {
          name: "사이드바 접기",
          includeHidden: true,
        }),
      ).toBeAttached();
    }
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1),
    ).toBe(true);

    await expect
      .poll(() => readPersistedLayout(page))
      .toMatchObject({
        documentsPaneOpen: true,
        documentsPaneWidth: 340,
        outlineOpen: true,
        outlinePaneWidth: 280,
        terminalDock: "right",
        terminalWidth: 640,
      });

    if (width === 1280) {
      await page.reload();
      await expect(page.locator(".editor-split-shell.split > .editor-pane")).toHaveCount(2);
      await expect(page.locator(".outline-pane")).toBeVisible();
      await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-right/);
    }
  });
}

for (const width of [1024, 1280, 1440]) {
  test(`keeps every primary workbench contained with terminal right at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.goto("/");
    await dockTerminalRight(page);

    for (const [label, selector] of PRIMARY_MODES) {
      await openMode(page, label);
      const root = page.locator(selector);
      await expect(root).toHaveCount(1);
      await expect(root).toBeVisible();

      const [workbenchBox, terminalBox, statusBox] = await Promise.all([
        page.locator(".app-workbench").boundingBox(),
        page.locator(".terminal-panel").boundingBox(),
        page.locator(".agent-usage-bar").boundingBox(),
      ]);
      expect(workbenchBox).not.toBeNull();
      expect(terminalBox).not.toBeNull();
      expect(statusBox).not.toBeNull();
      if (!workbenchBox || !terminalBox || !statusBox) continue;
      expect(workbenchBox.width).toBeGreaterThan(300);
      expect(workbenchBox.height).toBeGreaterThan(200);
      expect(terminalBox.x).toBeGreaterThanOrEqual(workbenchBox.x + workbenchBox.width - 1);
      expect(statusBox.y).toBeGreaterThanOrEqual(workbenchBox.y + workbenchBox.height - 1);
      // Per mode: the bar must span the shell. Several legacy mode templates
      // define no `status` area, and a bar that falls back to auto-placement
      // lands in the 48px activity column with every chip clipped.
      expect(statusBox.x).toBeLessThanOrEqual(1);
      expect(statusBox.width).toBeGreaterThanOrEqual(width - 1);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1),
      ).toBe(true);
    }
  });
}

for (const width of [1024, 1280]) {
  test(`contains every right workbench beside a right-docked terminal at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.goto("/");
    await dockTerminalRight(page);

    for (const [label, selector] of PRIMARY_MODES.filter(
      ([modeLabel]) => modeLabel !== "스크래치패드",
    )) {
      await openModeRight(page, label);

      const workbench = page.locator(".app-workbench.workbench-secondary-open");
      const secondary = workbench.locator(".workbench-secondary-surface");
      const terminal = page.locator(".terminal-panel");
      const root = secondary.locator(`:scope > ${selector}`);
      await expect(workbench.locator(":scope > .editor-pane")).toBeVisible();
      await expect(root).toHaveCount(1);
      await expect(root).toBeVisible();
      await expect(page.locator(selector)).toHaveCount(1);

      const [workbenchBox, secondaryBox, terminalBox] = await Promise.all([
        workbench.boundingBox(),
        secondary.boundingBox(),
        terminal.boundingBox(),
      ]);
      expect(workbenchBox).not.toBeNull();
      expect(secondaryBox).not.toBeNull();
      expect(terminalBox).not.toBeNull();
      if (workbenchBox && secondaryBox && terminalBox) {
        expect(secondaryBox.width).toBeGreaterThan(250);
        expect(secondaryBox.height).toBeGreaterThan(200);
        expect(terminalBox.x).toBeGreaterThanOrEqual(
          workbenchBox.x + workbenchBox.width - 1,
        );
      }
      expect(
        await secondary.evaluate((element) => element.scrollWidth <= element.clientWidth + 1),
      ).toBe(true);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1),
      ).toBe(true);
    }
  });
}

test("gives Scratchpad a resizable main navigator and editor", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  await openMode(page, "스크래치패드");

  const workspace = page.locator(".scratchpad-workspace");
  const tree = workspace.locator(".scratchpad-tree-pane");
  const navigator = workspace.locator(".scratchpad-navigator");
  const editor = workspace.locator(".scratchpad-editor-region");
  const treeResize = workspace.getByRole("separator", {
    name: "스크래치패드 폴더 트리 너비 조절",
  });
  const resize = workspace.getByRole("separator", {
    name: "스크래치패드 목록 너비 조절",
  });
  await expect(workspace).toBeVisible();
  await expect(tree).toBeVisible();
  await expect(treeResize).toBeVisible();
  await expect(resize).toBeVisible();

  const [workspaceBox, treeBox, navigatorBox, editorBox] = await Promise.all([
    workspace.boundingBox(),
    tree.boundingBox(),
    navigator.boundingBox(),
    editor.boundingBox(),
  ]);
  expect(workspaceBox).not.toBeNull();
  expect(treeBox).not.toBeNull();
  expect(navigatorBox).not.toBeNull();
  expect(editorBox).not.toBeNull();
  if (!workspaceBox || !treeBox || !navigatorBox || !editorBox) return;
  expect(treeBox.width).toBeGreaterThanOrEqual(200);
  expect(navigatorBox.width).toBeGreaterThanOrEqual(260);
  expect(editorBox.width).toBeGreaterThan(navigatorBox.width);
  expect(editorBox.x).toBeGreaterThanOrEqual(navigatorBox.x + navigatorBox.width);
  expect(workspaceBox.width).toBeGreaterThanOrEqual(900);

  await resize.focus();
  await resize.press("ArrowRight");
  await treeResize.focus();
  await treeResize.press("ArrowRight");
  await expect
    .poll(async () => (await navigator.boundingBox())?.width ?? 0)
    .toBeGreaterThan(navigatorBox.width);
  await expect
    .poll(() => readPersistedLayout(page))
    .toMatchObject({ scratchpadListWidth: 332, scratchpadTreeWidth: 252 });
});

// A right-docked terminal leaves Scratchpad 721-980px wide. The folder tree
// used to turn into an absolute drawer there and cover the list for as long
// as it stayed open.
test("keeps the Scratchpad folder tree beside the list at a mid-width workbench", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.goto("/");
  await openMode(page, "스크래치패드");

  const workspace = page.locator(".scratchpad-workspace");
  const tree = workspace.locator(".scratchpad-tree-pane");
  const navigator = workspace.locator(".scratchpad-navigator");
  const editor = workspace.locator(".scratchpad-editor-region");
  await expect(tree).toBeVisible();

  const [workspaceBox, treeBox, navigatorBox, editorBox] = await Promise.all([
    workspace.boundingBox(),
    tree.boundingBox(),
    navigator.boundingBox(),
    editor.boundingBox(),
  ]);
  expect(workspaceBox).not.toBeNull();
  expect(treeBox).not.toBeNull();
  expect(navigatorBox).not.toBeNull();
  expect(editorBox).not.toBeNull();
  if (!workspaceBox || !treeBox || !navigatorBox || !editorBox) return;
  expect(workspaceBox.width).toBeGreaterThan(720);
  expect(workspaceBox.width).toBeLessThanOrEqual(980);
  expect(navigatorBox.x).toBeGreaterThanOrEqual(treeBox.x + treeBox.width);
  expect(editorBox.x).toBeGreaterThanOrEqual(navigatorBox.x + navigatorBox.width);
  expect(editorBox.x + editorBox.width).toBeLessThanOrEqual(
    workspaceBox.x + workspaceBox.width + 1,
  );
  expect(navigatorBox.width).toBeGreaterThanOrEqual(220);
  expect(editorBox.width).toBeGreaterThanOrEqual(280);
});

test("stacks the Scratchpad navigator above the editor in a compact workbench", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 800 });
  await page.goto("/");
  await openMode(page, "스크래치패드");

  const workspace = page.locator(".scratchpad-workspace");
  const navigator = workspace.locator(".scratchpad-navigator");
  const editor = workspace.locator(".scratchpad-editor-region");
  await expect(workspace.locator(".scratchpad-resize-wide")).toBeHidden();
  await expect(workspace.locator(".scratchpad-resize-compact")).toBeVisible();
  const [navigatorBox, editorBox] = await Promise.all([
    navigator.boundingBox(),
    editor.boundingBox(),
  ]);
  expect(navigatorBox).not.toBeNull();
  expect(editorBox).not.toBeNull();
  if (!navigatorBox || !editorBox) return;
  expect(editorBox.y).toBeGreaterThanOrEqual(navigatorBox.y + navigatorBox.height);
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1),
  ).toBe(true);
});

test("keeps Scratchpad text and primary action legible in dark mode", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  await openMode(page, "스크래치패드");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");

  const ratios = await page.locator(".scratchpad-workspace").evaluate((workspace) => {
    const parseRgb = (value: string) => {
      const channels = value.match(/[\d.]+/g)?.slice(0, 3).map(Number) ?? [0, 0, 0];
      return channels.map((channel) => {
        const normalized = channel / 255;
        return normalized <= 0.04045
          ? normalized / 12.92
          : ((normalized + 0.055) / 1.055) ** 2.4;
      });
    };
    const luminance = (value: string) => {
      const [red, green, blue] = parseRgb(value);
      return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    };
    const contrast = (foreground: string, background: string) => {
      const lighter = Math.max(luminance(foreground), luminance(background));
      const darker = Math.min(luminance(foreground), luminance(background));
      return (lighter + 0.05) / (darker + 0.05);
    };
    const title = workspace.querySelector<HTMLElement>(".mode-header-title");
    const header = workspace.querySelector<HTMLElement>(".scratchpad-mode-header");
    const primary = workspace.querySelector<HTMLElement>(".scratchpad-actions > button:first-child");
    if (!title || !header || !primary) return { title: 0, primary: 0 };
    const titleStyle = getComputedStyle(title);
    const headerStyle = getComputedStyle(header);
    const primaryStyle = getComputedStyle(primary);
    return {
      title: contrast(titleStyle.color, headerStyle.backgroundColor),
      primary: contrast(primaryStyle.color, primaryStyle.backgroundColor),
    };
  });
  expect(ratios.title).toBeGreaterThanOrEqual(4.5);
  expect(ratios.primary).toBeGreaterThanOrEqual(4.5);
});

test("keeps every status bar control inside the status row", async ({ page }) => {
  // A screenshot of the bar element itself renders content the parent grid
  // clips, so this asserts geometry instead: the row must contain its own
  // content, and no control may cross the window edge.
  for (const height of [720, 900]) {
    await page.setViewportSize({ width: 1280, height });
    await page.goto("/");
    const bar = page.locator(".agent-usage-bar");
    await expect(bar).toBeVisible();
    await expect(bar.locator(".agent-usage-chip").first()).toBeVisible();

    const measured = await bar.evaluate((node) => ({
      scrollHeight: node.scrollHeight,
      clientHeight: node.clientHeight,
      bottom: node.getBoundingClientRect().bottom,
      width: node.getBoundingClientRect().width,
      shellWidth:
        document.querySelector(".app-shell")?.getBoundingClientRect().width ?? 0,
      overflowing: Array.from(node.querySelectorAll("button")).filter((child) => {
        const rect = child.getBoundingClientRect();
        const box = node.getBoundingClientRect();
        return rect.top < box.top - 0.5 || rect.bottom > box.bottom + 0.5;
      }).length,
    }));
    // The bar must span the shell, not land in the activity column: a bad
    // grid placement left it 48px wide with every chip overflowing unseen.
    expect(measured.width).toBeGreaterThanOrEqual(measured.shellWidth - 1);
    expect(measured.scrollHeight).toBeLessThanOrEqual(measured.clientHeight + 1);
    expect(measured.overflowing).toBe(0);
    expect(measured.bottom).toBeLessThanOrEqual(height + 0.5);
  }
});

test("keeps terminal and status inside a 720x800 viewport", async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 800 });
  await page.goto("/");
  await dockTerminalRight(page);

  const [shellBox, workbenchBox, terminalBox, statusBox] = await Promise.all([
    page.locator(".app-shell").boundingBox(),
    page.locator(".app-workbench").boundingBox(),
    page.locator(".terminal-panel").boundingBox(),
    page.locator(".agent-usage-bar").boundingBox(),
  ]);
  expect(shellBox).not.toBeNull();
  expect(workbenchBox).not.toBeNull();
  expect(terminalBox).not.toBeNull();
  expect(statusBox).not.toBeNull();
  if (!shellBox || !workbenchBox || !terminalBox || !statusBox) return;

  expect(shellBox.height).toBeLessThanOrEqual(801);
  expect(workbenchBox.height).toBeGreaterThan(100);
  expect(terminalBox.y).toBeGreaterThanOrEqual(workbenchBox.y + workbenchBox.height - 1);
  expect(statusBox.y + statusBox.height).toBeLessThanOrEqual(801);
  await expect(page.locator(".agent-usage-bar")).toBeVisible();
  expect(
    await page.evaluate(
      () =>
        document.documentElement.scrollHeight <= window.innerHeight + 1 &&
        document.body.scrollHeight <= window.innerHeight + 1,
    ),
  ).toBe(true);
});

test("contains the opt-in E2E workbench in main and right placements", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 800 });
  await page.goto("/?maru-e2e=1");
  await dockTerminalRight(page);

  await page.getByRole("button", { name: "E2E 플로우", exact: true }).click();
  await expect(page.locator(".e2e-pane")).toHaveCount(1);
  await expect(page.locator(".e2e-pane")).toBeVisible();

  await openModeRight(page, "E2E 플로우");
  const secondary = page.locator(
    ".workbench-secondary-surface > .e2e-pane",
  );
  await expect(secondary).toHaveCount(1);
  await expect(secondary).toBeVisible();
  expect(
    await secondary.evaluate((element) => element.scrollWidth <= element.clientWidth + 1),
  ).toBe(true);
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1),
  ).toBe(true);
});

test("falls back from a persisted Diagram split when Diagram is disabled", async ({ page }) => {
  await page.goto("/?maru-diagram=0");
  await expect(page.locator(".document-tab.active")).toBeVisible();

  const settings = structuredClone(DEFAULT_MARU_SETTINGS);
  settings.ui.activeAppMode = "pkm";
  settings.ui.rightWorkbenchSurface = "diagram";
  settings.ui.layout.editorSplitOpen = true;
  await page.evaluate((nextSettings) => {
    window.dispatchEvent(
      new CustomEvent("maru://settings-updated", {
        detail: {
          workPath: "mock://maru-sample-workspace",
          settings: nextSettings,
          globalChanged: true,
          workspaceChanged: true,
        },
      }),
    );
  }, settings);

  await expect(page.locator(".workbench-secondary-surface")).toHaveCount(0);
  await expect(page.locator(".editor-pane")).toBeVisible();
  await workspaceButton(page, "knowledge").click();
  await expect(page.locator(".graph-view")).toBeVisible();
  await expect(workspaceTab(page, "diagram")).toHaveCount(0);
});

test("opens a pinned site from the command palette in the right workbench", async ({ page }) => {
  await page.goto("/");
  await openMode(page, "문서");
  await expect(page.locator(".app-workbench .document-list")).toBeVisible();
  await page.evaluate(() => localStorage.setItem("maru:sites:fallback:v1", JSON.stringify({
    version: 2,
    sites: [{
      id: "pinned-docs",
      label: "Pinned documentation",
      pinned: true,
      connection: { kind: "static-url", url: "https://docs.example.com/", devUrl: "http://localhost:4321/" },
    }],
  })));

  await page.locator(".topbar-command-action").click();
  await page.locator(".cmdk-input input").fill("Pinned documentation");
  await page.locator(".cmdk-item", { hasText: "Pinned documentation" }).click();
  const sites = page.locator(".workbench-secondary-surface > .sites-pane");
  await expect(sites).toBeVisible();
  await expect(page.locator(".app-workbench > .editor-pane")).toBeVisible();
  await expect(sites.locator(".sites-url input")).toHaveValue("https://docs.example.com/");

  const environment = sites.getByRole("button", { name: "개발 URL 사용" });
  await environment.click();
  await expect(environment).toHaveAttribute("aria-pressed", "true");
  await expect(sites.locator(".sites-url input")).toHaveValue("http://localhost:4321/");
  await expect.poll(() => page.evaluate(() => {
    const raw = localStorage.getItem("maru:sites:fallback:v1");
    return raw ? JSON.parse(raw).sites[0].connection.preferDev : null;
  })).toBe(true);
  const bookmark = sites.getByRole("button", { name: "북마크 편집" });
  await expect(bookmark).toBeEnabled();
  await bookmark.click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("textbox").first()).toHaveValue("Pinned documentation");
  await expect.poll(() => page.evaluate(() => {
    const raw = localStorage.getItem("maru:sites:fallback:v1");
    return raw ? JSON.parse(raw).sites.map(({ id }: { id: string }) => id) : [];
  })).toEqual(["pinned-docs"]);

});

test("keeps the bottom tool header controls separate at 1024px", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  await page.goto("/");
  const header = page.locator(".terminal-panel.dock-bottom .terminal-header");
  await expect(header.locator(".terminal-launchers")).toBeVisible();
  const widths = await header.evaluate((node) => {
    const headerEnd = node.getBoundingClientRect().right;
    const controls = [...node.querySelectorAll<HTMLElement>(".tool-panel-tab, .terminal-launchers button, .terminal-context-chip, .tool-panel-theme, .terminal-icon-button")]
      .map((control) => control.getBoundingClientRect());
    return controls.map((rect, index) => ({
      end: rect.right,
      limit: controls[index + 1]?.left ?? headerEnd,
    }));
  });
  expect(widths.length).toBeGreaterThan(5);
  for (const { end, limit } of widths) expect(end).toBeLessThanOrEqual(limit + 1);
});
