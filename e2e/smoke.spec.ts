import { openMode, openModeRight, workspaceButton } from "./helpers/workspace";
import { expect, test, type Page } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (window.sessionStorage.getItem("maru:e2e:storage-cleared") === "true") return;
    window.localStorage.clear();
    window.sessionStorage.setItem("maru:e2e:storage-cleared", "true");
  });
});

async function dispatchDrag(
  page: Page,
  sourceSelector: string,
  sourceLabel: string,
  targetSelector: string,
  targetLabel: string,
  altKey = false,
) {
  await page.evaluate(
    ({ sourceSelector, sourceLabel, targetSelector, targetLabel, altKey }) => {
      const findByLabel = (selector: string, label: string) =>
        Array.from(document.querySelectorAll<HTMLElement>(selector)).find((element) => {
          const text = element.textContent ?? "";
          const aria = element.getAttribute("aria-label") ?? "";
          const title = element.getAttribute("title") ?? "";
          return text.includes(label) || aria.includes(label) || title.includes(label);
        });
      const source = findByLabel(sourceSelector, sourceLabel);
      const target = findByLabel(targetSelector, targetLabel);
      if (!source || !target) {
        throw new Error(`Cannot dispatch drag from ${sourceLabel} to ${targetLabel}`);
      }
      const dataTransfer = new DataTransfer();
      source.dispatchEvent(
        new DragEvent("dragstart", {
          bubbles: true,
          cancelable: true,
          dataTransfer,
          altKey,
        }),
      );
      target.dispatchEvent(
        new DragEvent("dragenter", {
          bubbles: true,
          cancelable: true,
          dataTransfer,
          altKey,
        }),
      );
      target.dispatchEvent(
        new DragEvent("dragover", {
          bubbles: true,
          cancelable: true,
          dataTransfer,
          altKey,
        }),
      );
      target.dispatchEvent(
        new DragEvent("drop", {
          bubbles: true,
          cancelable: true,
          dataTransfer,
          altKey,
        }),
      );
      source.dispatchEvent(
        new DragEvent("dragend", {
          bubbles: true,
          cancelable: true,
          dataTransfer,
          altKey,
        }),
      );
    },
    { sourceSelector, sourceLabel, targetSelector, targetLabel, altKey },
  );
}

async function runCommandPaletteAction(page: Page, label: string) {
  await page.locator(".topbar-command-action").click();
  const input = page.locator(".cmdk-input input");
  await expect(input).toBeVisible();
  await input.fill(label);
  await page.locator(".cmdk-item", { hasText: label }).click();
}

async function ensureRightPaneVisible(page: Page) {
  // Wait for the app shell first: first paint is async (locale chunk load,
  // workspace boot), and isVisible() would read the not-yet-rendered page.
  await page.locator(".activity-rail").waitFor();
  const rightPane = page.locator(".outline-pane");
  if (!(await rightPane.isVisible())) {
    await page.locator(".activity-rail").getByLabel("오른쪽 패널 보이기").click();
  }
  await expect(rightPane).toBeVisible();
}

test("boots the sample workspace and opens multiple editor tabs", async ({ page }) => {
  await page.goto("/");

  await expect(page.getByRole("button", { name: "Sample Workspace", exact: true })).toBeVisible();
  await expect(page.getByRole("tab", { name: "Private" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Public 추가" })).toBeVisible();
  const documentList = page.locator(".document-list");
  await expect(documentList.getByRole("button", { name: /Maru 사업 주간 점검 회의/ })).toBeVisible();

  await documentList.getByRole("button", { name: "모두 펴기" }).click();
  await documentList.getByRole("button", { name: /Maru 용어집/ }).click();

  await expect(page.locator(".document-tab-title", { hasText: "Maru 사업 주간 점검 회의" })).toBeVisible();
  await expect(page.locator(".document-tab-title", { hasText: "Maru 용어집" })).toBeVisible();

  await page.locator(".tab-trigger", { hasText: "원문" }).click();
  await expect(page.locator("textarea.source-editor")).toHaveValue(/# Maru 용어집/);

  await page.locator(".tab-trigger", { hasText: "미리보기" }).click();
  await expect(page.locator(".preview-surface")).toContainText("Maru 용어집");

  await page.getByRole("tab", { name: "증빙" }).click();
  await expect(page.locator(".evidence-binder")).toContainText("Evidence Binder");
  await expect(page.locator(".evidence-card")).toContainText("receipt.pdf");
});

test("opens the right-rail Explorer on demand and filters the workspace tree", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 420 });
  await page.goto("/");
  await ensureRightPaneVisible(page);

  const rightPane = page.locator(".outline-pane");
  await rightPane.getByRole("tab", { name: "Explorer" }).click();
  const explorer = rightPane.locator(".explorer-pane");
  await expect(explorer).toBeVisible();
  const tree = explorer.getByRole("tree", { name: "Workspace 파일 트리" });
  await expect(tree).toBeVisible();

  const attachments = tree.getByRole("treeitem", { name: "attachments" });
  await expect(attachments).toHaveAttribute("aria-level", "1");
  await expect(attachments).toHaveAttribute("aria-expanded", "false");
  await attachments.focus();
  await attachments.press("ArrowRight");
  await expect(attachments).toHaveAttribute("aria-expanded", "true");
  await attachments.press("ArrowDown");
  await expect(tree.getByRole("treeitem", { name: "raw-dump.bin" })).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(attachments).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(attachments).toHaveAttribute("aria-expanded", "false");

  const namesSearch = explorer.getByRole("textbox", {
    name: "파일 이름 및 경로 검색",
  });
  await namesSearch.fill(".");
  await expect
    .poll(() =>
      tree.evaluate((element) => element.scrollHeight > element.clientHeight),
    )
    .toBe(true);
  await tree.evaluate((element) => {
    element.scrollTop = element.scrollHeight;
    element.dispatchEvent(new Event("scroll"));
  });
  const mountedTabStop = tree.locator('[role="treeitem"][tabindex="0"]');
  await expect(mountedTabStop).toHaveCount(1);
  const contentsTab = explorer.getByRole("tab", { name: "Contents" });
  await contentsTab.focus();
  await page.keyboard.press("Tab");
  await expect(mountedTabStop).toBeFocused();

  await namesSearch.fill("minutes");
  await expect(explorer.getByRole("treeitem", { name: "minutes-template.md" })).toBeVisible();
  await expect(explorer.locator(".files-tree-target", { hasText: "rise-budget-review.pdf" })).toHaveCount(0);

  await contentsTab.click();
  await explorer.getByRole("textbox", { name: "파일 내용 검색" }).fill("meeting");
  await expect(explorer).toContainText("일치하는 내용이 없습니다.");
});

test("routes a non-document Explorer result to the selected Files row", async ({
  page,
}) => {
  await page.goto("/");
  await ensureRightPaneVisible(page);

  const rightPane = page.locator(".outline-pane");
  await rightPane.getByRole("tab", { name: "Explorer" }).click();
  const explorer = rightPane.locator(".explorer-pane");
  await explorer
    .getByRole("textbox", { name: "파일 이름 및 경로 검색" })
    .fill("raw-dump");
  await explorer.getByRole("treeitem", { name: "raw-dump.bin" }).click();

  await expect(page.locator(".files-workbench")).toBeVisible();
  await expect(
    page.locator('[data-files-path$="/attachments/raw-dump.bin"]'),
  ).toHaveAttribute("aria-selected", "true");
});

test("keeps the Sites address bar at the top and closes the active tab with Cmd+W", async ({
  page,
}) => {
  await page.goto("/");
  await openMode(page, "사이트");

  const tabstrip = page.locator(".sites-tabstrip");
  const toolbar = page.locator(".sites-toolbar");
  const surface = page.locator(".sites-surface");
  await expect(toolbar).toBeVisible();
  await expect(surface).toBeVisible();
  await expect(page.locator(".sites-passkey-status.empty")).toHaveCount(1);
  await expect(page.getByRole("button", { name: "패스키 활성화" })).toHaveCount(0);

  const [tabstripBox, toolbarBox, surfaceBox] = await Promise.all([
    tabstrip.boundingBox(),
    toolbar.boundingBox(),
    surface.boundingBox(),
  ]);
  if (!tabstripBox || !toolbarBox || !surfaceBox) {
    throw new Error("Sites browser layout boxes are unavailable");
  }
  expect(toolbarBox.y).toBeGreaterThanOrEqual(tabstripBox.y + tabstripBox.height - 1);
  expect(surfaceBox.y).toBeGreaterThanOrEqual(toolbarBox.y + toolbarBox.height - 1);
  expect(surfaceBox.height).toBeGreaterThan(100);

  await page.getByRole("button", { name: "새 탭", exact: true }).click();
  const address = page.getByRole("textbox", { name: "주소" });
  await address.fill("https://halla.ai");
  await address.press("Enter");
  await expect(surface.getByRole("link", { name: "https://halla.ai" })).toBeVisible();
  await expect(page.getByRole("tab", { name: /halla\.ai/ })).toHaveCount(1);

  const closeShortcut = await page.evaluate(() =>
    navigator.platform.toLowerCase().includes("mac") ? "Meta+w" : "Control+w",
  );
  await page.keyboard.press(closeShortcut);
  await expect(page.getByRole("tab", { name: /halla\.ai/ })).toHaveCount(0);
});

test("opens Sites as a singleton beside the active document", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");

  await workspaceButton(page, "hub").click({ modifiers: ["Alt"] });

  const workbench = page.locator(".app-workbench.workbench-secondary-open");
  const editor = workbench.locator(":scope > .editor-pane");
  const sites = workbench.locator(":scope > .workbench-secondary-surface > .sites-pane");
  await expect(workbench).toBeVisible();
  await expect(editor).toBeVisible();
  await expect(sites).toBeVisible();
  await expect(page.locator(".sites-pane")).toHaveCount(1);

  const [editorBox, sitesBox] = await Promise.all([editor.boundingBox(), sites.boundingBox()]);
  expect(editorBox).not.toBeNull();
  expect(sitesBox).not.toBeNull();
  if (!editorBox || !sitesBox) return;
  expect(sitesBox.x).toBeGreaterThanOrEqual(editorBox.x + editorBox.width - 1);
  expect(sitesBox.width).toBeGreaterThan(250);
  const sitesSidebarBox = await sites.locator(".sites-sidebar").boundingBox();
  expect(sitesSidebarBox).not.toBeNull();
  if (sitesSidebarBox) expect(sitesSidebarBox.width).toBeLessThanOrEqual(90);
  const closeShortcut = await page.evaluate(() =>
    navigator.platform.toLowerCase().includes("mac") ? "Meta+w" : "Control+w",
  );

  await openModeRight(page, "회의록");
  const meetings = workbench.locator(":scope > .workbench-secondary-surface > .meetings-pane");
  await expect(meetings).toBeVisible();
  const [meetingsSidebarBox, meetingsMainBox] = await Promise.all([
    meetings.locator(".meetings-sidebar").boundingBox(),
    meetings.locator(".meetings-main").boundingBox(),
  ]);
  expect(meetingsSidebarBox).not.toBeNull();
  expect(meetingsMainBox).not.toBeNull();
  if (meetingsSidebarBox && meetingsMainBox) {
    expect(Math.abs(meetingsSidebarBox.x - meetingsMainBox.x)).toBeLessThanOrEqual(1);
    expect(meetingsMainBox.y).toBeGreaterThanOrEqual(
      meetingsSidebarBox.y + meetingsSidebarBox.height - 1,
    );
  }
  await meetings.locator("button").first().focus();
  await page.keyboard.press(closeShortcut);
  await expect(workbench).toBeHidden();

  await openModeRight(page, "사이트");
  await expect(sites).toBeVisible();
  const leftDocumentTabs = editor.locator(".document-tab");
  const leftDocumentTabCount = await leftDocumentTabs.count();
  expect(leftDocumentTabCount).toBeGreaterThan(0);
  await editor.click();
  await page.keyboard.press(closeShortcut);
  await expect(leftDocumentTabs).toHaveCount(leftDocumentTabCount - 1);
  await expect(workbench).toBeVisible();
  await expect(sites).toBeVisible();

  await sites.getByRole("button", { name: "새 탭", exact: true }).focus();
  await page.keyboard.press(closeShortcut);
  await expect(workbench).toBeHidden();

  await openModeRight(page, "사이트");
  await expect(sites).toBeVisible();
  await page.getByRole("button", { name: "메인 화면으로 이동" }).click();
  await expect(page.locator(".sites-pane")).toHaveCount(1);
  await expect(page.locator(".app-shell")).toHaveClass(/sites-mode/);
});

test("opens Markdown source and live preview side by side", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 720 });
  await page.goto("/");
  await page.getByRole("button", {
    name: "마크다운 소스와 미리보기를 나란히 열기",
  }).click();

  const panes = page.locator(".editor-split-shell.split > .editor-pane");
  await expect(panes).toHaveCount(2);
  const splitGeometry = await page.locator(".editor-split-shell.split").evaluate((element) => ({
    clientWidth: element.clientWidth,
    scrollWidth: element.scrollWidth,
    style: element.getAttribute("style"),
    parentClass: element.parentElement?.className,
    workbenchWidth: element.closest(".app-workbench")?.clientWidth,
  }));
  const source = panes.nth(0).locator("textarea.source-editor");
  const preview = panes.nth(1).locator(".preview-surface");
  await expect(source).toBeVisible();
  await expect(preview).toBeVisible();

  const marker = "Live preview marker 8472";
  await source.fill(`${await source.inputValue()}\n\n${marker}`);
  await expect(preview).toContainText(marker);
  await expect(source).toBeFocused();

  for (const pane of await panes.all()) {
    const paneOverflow = await pane.evaluate((element) => ({
      clientWidth: element.clientWidth,
      scrollWidth: element.scrollWidth,
      children: Array.from(element.children).map((child) => ({
        className: child.className,
        clientWidth: (child as HTMLElement).clientWidth,
        scrollWidth: (child as HTMLElement).scrollWidth,
      })),
    }));
    expect(
      paneOverflow.scrollWidth,
      JSON.stringify({ splitGeometry, paneOverflow }),
    ).toBeLessThanOrEqual(
      paneOverflow.clientWidth + 1,
    );
    const toolbar = pane.locator(".editor-view-toolbar");
    expect(
      await toolbar.evaluate((element) => element.scrollWidth <= element.clientWidth + 1),
    ).toBe(true);
  }
  await expect(panes.first().locator(".editor-source-preview-preset span")).toBeHidden();
});

test("binds, targets, verifies, selects, undoes, and unbinds evidence explicitly", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("tab", { name: "증빙" }).click();
  const card = page.locator(".evidence-card", { hasText: "receipt.pdf" });
  await expect(card).toBeVisible();

  await card.getByRole("button", { name: "연결", exact: true }).click();
  await expect(card.getByLabel("문서 섹션")).toBeVisible();
  await card.getByLabel("문서 섹션").fill("개요, 성과");
  await card.getByLabel("KPI").fill("KPI 1");
  await card.getByLabel("제출 체크리스트").fill("서명 확인");
  await card.getByRole("button", { name: "대상 저장" }).click();
  await expect(card.getByLabel("문서 섹션")).toHaveValue("개요, 성과");

  await page.getByRole("button", { name: "마지막 변경 실행 취소" }).click();
  await expect(card.getByLabel("문서 섹션")).toHaveValue("");

  const verify = card.getByRole("button", { name: "로컬 검증" });
  await verify.click();
  await expect(card.getByRole("button", { name: "검증 취소" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );

  const include = card.getByRole("button", { name: "제출에 포함" });
  await include.click();
  await expect(card.getByRole("button", { name: "제출에서 제외" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );

  await card.getByRole("button", { name: "연결 해제" }).click();
  await expect(card.getByRole("button", { name: "연결", exact: true })).toBeVisible();
});

test("switches explorer between private and optional public workspace tabs", async ({
  page,
}) => {
  await page.goto("/?mockPublic=1");

  const privateTab = page.getByRole("tab", { name: "Private" });
  const publicTab = page.getByRole("tab", { name: "Public" });
  await expect(privateTab).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".workspace-caption")).toHaveText(
    "Sample Workspace · Local · 쓰기 가능",
  );
  await expect(page.getByRole("button", { name: "Public 추가" })).toHaveCount(0);

  await publicTab.click();

  await expect(publicTab).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".workspace-caption")).toHaveText(
    "Public Workspace · Google Drive · 쓰기 가능",
  );
  const documentList = page.locator(".document-list");
  await expect(documentList.getByRole("button", { name: /references/ })).toBeVisible();
  await expect(documentList.getByRole("button", { name: /Maru 용어집/ })).toHaveCount(0);
  await documentList.getByRole("button", { name: "모두 펴기" }).click();
  await expect(documentList.getByRole("button", { name: /Maru 용어집/ })).toBeVisible();
});

test("switches between public provider roots and gates read-only actions", async ({
  page,
}) => {
  await page.goto("/?mockPublic=1");

  await page.getByRole("tab", { name: "Public" }).click();
  await expect(page.locator(".workspace-caption")).toHaveText(
    "Public Workspace · Google Drive · 쓰기 가능",
  );
  await page.locator(".workspace-switcher").click();
  await page.locator(".workspace-menu-item", { hasText: "Shared Reference" }).click();

  await expect(page.locator(".workspace-caption")).toHaveText(
    "Shared Reference · SharePoint · 읽기 전용",
  );

  const documentList = page.locator(".document-list");
  await documentList.getByRole("button", { name: "모두 펴기" }).click();
  await documentList.getByRole("button", { name: /Maru 용어집/ }).click();
  await page.locator(".tab-trigger", { hasText: "원문" }).click();

  await expect(page.locator("textarea.source-editor")).toHaveAttribute("readonly", "");
  await expect(page.getByRole("button", { name: "스냅샷" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "저장" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "새 문서" })).toBeDisabled();

  await page.locator(".document-tab.active").click({ button: "right" });
  const menu = page.locator(".document-tab-context-menu");
  await expect(menu.getByRole("menuitem", { name: "이름 변경..." })).toBeDisabled();
  await expect(menu.getByRole("menuitem", { name: "이동..." })).toBeDisabled();
  await expect(menu.getByRole("menuitem", { name: "복제..." })).toBeDisabled();
  await expect(menu.getByRole("menuitem", { name: "삭제" })).toBeDisabled();

  await openMode(page, "파일");
  const files = page.locator(".files-workbench");
  await files.getByRole("tree").getByRole("button", { name: "references", exact: true }).click();
  await files.locator(".files-list-row", { hasText: "maru-glossary.md" }).click();
  const filesEditor = files.locator(".inline-document-editor");
  await expect(filesEditor.locator("textarea.source-editor")).toHaveAttribute("readonly", "");
  await expect(filesEditor.getByRole("button", { name: "저장", exact: true })).toBeDisabled();
});

test("restores direct write policy when leaving Obsidian provider", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "Public 추가" }).click();
  const dialog = page.locator(".dialog-content");
  const directPolicy = dialog.locator("button.chip").filter({ hasText: /^Direct$/ });
  const delegatedPolicy = dialog.locator("button.chip").filter({ hasText: /^Delegated$/ });
  const readOnlyPolicy = dialog.locator("button.chip").filter({ hasText: /^Read-only$/ });

  await dialog.getByRole("button", { name: "Obsidian", exact: true }).click();
  await expect(delegatedPolicy).toHaveClass(/active/);
  await expect(readOnlyPolicy).toBeDisabled();

  await dialog.getByRole("button", { name: "Google Drive", exact: true }).click();
  await expect(directPolicy).toHaveClass(/active/);
  await expect(readOnlyPolicy).toBeEnabled();
});

test("restores a dense shell with tabbed explorer and collapsed terminal", async ({
  page,
}) => {
  await page.goto("/");

  await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-bottom/);
  await expect(page.locator(".terminal-panel")).toHaveClass(/collapsed/);
  await expect(page.locator(".sidebar.embedded")).toBeVisible();
  await expect(page.locator(".document-list")).toBeVisible();

  const rail = page.locator(".activity-rail");
  await rail.getByLabel("오른쪽 패널 숨기기").click();
  await expect(page.locator(".sidebar")).toHaveCount(0);
  await rail.getByLabel("오른쪽 패널 보이기").click();
  await expect(page.locator(".sidebar.embedded")).toBeVisible();

  await rail.getByLabel("문서 패널 숨기기").click();
  await expect(page.locator(".document-list")).toHaveCount(0);
  await rail.getByLabel("문서 패널 보이기").click();
  await expect(page.locator(".document-list")).toBeVisible();
});

test("keeps close shortcut scoped to the focused terminal panel", async ({ page }) => {
  await page.goto("/");

  const documentTabs = page.locator(".document-tab");
  // First paint is async; count() does not auto-wait, so anchor on the
  // first tab being visible before counting.
  await expect(documentTabs.first()).toBeVisible();
  const tabCount = await documentTabs.count();
  expect(tabCount).toBeGreaterThan(0);

  const terminalTitle = page.locator(".terminal-title");
  await terminalTitle.click();
  await expect(page.locator(".terminal-panel")).not.toHaveClass(/collapsed/);
  await terminalTitle.focus();

  // Chromium reserves the physical Meta+W chord before the page receives it.
  // Dispatch the DOM event delivered by the Tauri menu/accelerator path and
  // verify the focused terminal consumes it even when it has no active tab.
  const shortcutHandled = await terminalTitle.evaluate((element) => {
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const event = new KeyboardEvent("keydown", {
      key: "w",
      code: "KeyW",
      metaKey: isMac,
      ctrlKey: !isMac,
      bubbles: true,
      cancelable: true,
    });
    element.dispatchEvent(event);
    return event.defaultPrevented;
  });
  expect(shortcutHandled).toBe(true);

  await expect(documentTabs).toHaveCount(tabCount);
  await expect(page.locator(".document-tab.active")).toBeVisible();
});

test("docks the terminal to a resizable uncapped right column", async ({ page }) => {
  await page.setViewportSize({ width: 1800, height: 1000 });
  await page.goto("/");

  const shell = page.locator(".app-shell");
  const terminalPanel = page.locator(".terminal-panel");
  await expect(shell).toHaveClass(/terminal-dock-bottom/);
  await expect(terminalPanel).toHaveClass(/collapsed/);

  await runCommandPaletteAction(page, "패널을 오른쪽에 배치");

  await expect(shell).toHaveClass(/terminal-dock-right/);
  await expect(terminalPanel).not.toHaveClass(/collapsed/);
  const rightPaneBox = await page.locator(".outline-pane").boundingBox();
  const terminalBox = await terminalPanel.boundingBox();
  expect(rightPaneBox).not.toBeNull();
  expect(terminalBox).not.toBeNull();
  if (!rightPaneBox || !terminalBox) return;
  expect(terminalBox.x).toBeGreaterThanOrEqual(rightPaneBox.x + rightPaneBox.width - 1);
  expect(terminalBox.width).toBeGreaterThan(520);

  const handleBox = await terminalPanel.locator(".terminal-resize-handle").boundingBox();
  expect(handleBox).not.toBeNull();
  if (!handleBox) return;
  await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(handleBox.x + handleBox.width / 2 - 140, handleBox.y + handleBox.height / 2);
  await page.mouse.up();

  const resizedBox = await terminalPanel.boundingBox();
  expect(resizedBox).not.toBeNull();
  if (!resizedBox) return;
  expect(resizedBox.width).toBeGreaterThan(terminalBox.width + 80);

  await page.setViewportSize({ width: 820, height: 720 });
  await expect
    .poll(() =>
      terminalPanel.evaluate((element) => Math.round(element.getBoundingClientRect().height)),
    )
    .toBeGreaterThan(150);

  await runCommandPaletteAction(page, "패널을 하단에 배치");
  await expect(shell).toHaveClass(/terminal-dock-bottom/);
  await expect(terminalPanel).not.toHaveClass(/collapsed/);
});

test("restores the previous app state on startup", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "인박스");
  await expect(page.locator(".inbox-pane")).toBeVisible();
  await expect
    .poll(() =>
      page.evaluate(() =>
        Array.from({ length: window.localStorage.length }, (_, index) =>
          window.localStorage.getItem(window.localStorage.key(index) ?? ""),
        ).some((value) => value?.includes('"activeAppMode":"inbox"')),
      ),
    )
    .toBe(true);

  await page.reload();
  await expect(page.locator(".inbox-pane")).toBeVisible();
  await openMode(page, "문서");

  await ensureRightPaneVisible(page);
  await page.locator(".tab-trigger", { hasText: "미리보기" }).click();
  await page.getByLabel("오른쪽으로 분할").first().click();
  await page.locator(".outline-pane").getByRole("tab", { name: "파일" }).click();
  await expect
    .poll(() =>
      page.evaluate(() =>
        Array.from({ length: window.localStorage.length }, (_, index) =>
          window.localStorage.getItem(window.localStorage.key(index) ?? ""),
        ).some(
          (value) =>
            value != null &&
            value.includes('"activeAppMode":"pkm"') &&
            value.includes('"editorViewMode":"preview"') &&
            value.includes('"rightPaneTab":"files"'),
        ),
      ),
    )
    .toBe(true);
  await expect
    .poll(() =>
      page.evaluate(() =>
        Array.from({ length: window.localStorage.length }, (_, index) =>
          window.localStorage.getItem(window.localStorage.key(index) ?? ""),
        ).some(
          (value) =>
            value != null &&
            value.includes('"rightRelPath":"maru-weekly-meeting.md"') &&
            value.includes('"focusedGroup":"right"'),
        ),
      ),
    )
    .toBe(true);

  await page.reload();

  await expect(page.locator(".sidebar")).toHaveCount(0);
  await expect(
    page.locator(".activity-rail").getByRole("button", { name: "문서", exact: true }),
  ).toHaveClass(/active/);
  await expect(page.locator(".outline-pane").getByRole("tab", { name: "파일" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(page.locator(".tab-trigger", { hasText: "미리보기" }).first()).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(page.locator(".editor-split-shell.split .editor-pane")).toHaveCount(2);
});

test("opens meetings mode with list, detail, and calendar views", async ({ page }) => {
  // Pin "today" inside the selected meeting's month (2026-04) so the calendar
  // defaults to a month that has meetings, regardless of the real wall clock.
  await page.clock.setFixedTime(new Date("2026-04-20T09:00:00"));
  await page.goto("/");

  await openMode(page, "회의록");
  await expect(page.locator(".meetings-pane")).toBeVisible();
  const meetingsPane = page.locator(".meetings-pane");
  await expect(
    meetingsPane.getByRole("button", { name: /Maru 사업 주간 점검/ }),
  ).toBeVisible();

  await meetingsPane.getByRole("button", { name: /Maru 사업 주간 점검/ }).click();
  await expect(page.locator(".meetings-detail-pane")).toContainText("Maru 사업 주간 점검");

  await meetingsPane.getByRole("button", { name: "캘린더" }).click();
  await expect(page.locator(".unified-calendar")).toBeVisible();
  await expect(page.locator(".unified-calendar")).toContainText("Maru 사업 주간 점검");

  // The transcript intake entry moved from an actions-bar button to a sidebar
  // nav item ("녹취록", hint "녹취록·메모를 회의록으로"). Match the label.
  await meetingsPane.getByRole("button", { name: /녹취록/ }).click();
  await expect(page.locator(".meetings-workbench")).toBeVisible();
  const reviewPastedSource = async (text: string) => {
    if (await meetingsPane.locator(".meeting-source-create textarea").isVisible()) {
      await meetingsPane.locator(".meeting-source-create textarea").fill(text);
      await meetingsPane.getByRole("button", { name: "회의록 만들기", exact: true }).click();
    } else {
      // The new-note button creates a blank note immediately; type into it.
      await meetingsPane.locator(".meeting-source-sessions").getByRole("button", { name: "새 회의록", exact: true }).click();
      await meetingsPane.locator(".meeting-source-editors textarea").last().fill(text);
    }
    await expect(meetingsPane.getByRole("button", { name: "회의록 생성", exact: true })).toBeDisabled();
    for (const checkbox of await meetingsPane.locator(".meeting-source-check input").all()) await checkbox.check();
    await meetingsPane.getByRole("button", { name: "검토 완료", exact: true }).click();
    await expect(meetingsPane.getByRole("button", { name: "회의록 생성", exact: true })).toBeEnabled();
  };
  await reviewPastedSource("참석자들이 워크숍 일정과 후속 작업을 논의했다.");
  await expect(meetingsPane.getByRole("textbox", { name: "회의 제목", exact: true })).toBeVisible();
  await expect(meetingsPane.getByRole("textbox", { name: "회의 맥락 메모", exact: true })).toBeVisible();
  await meetingsPane.getByRole("button", { name: "회의록 생성" }).click();
  await expect(page.locator(".meetings-runtime-chooser")).toContainText("실행 엔진 선택");
  await expect(page.getByRole("button", { name: "Claude로 실행" })).toBeVisible();
  await page.getByRole("button", { name: "Codex로 실행" }).click();
  await expect(page.locator(".meetings-run-panel")).toContainText("Codex");
  await expect(page.locator(".meetings-run-steps")).toContainText("스킬 실행");
  await expect(page.locator(".meetings-run-panel")).toContainText("진행 중인 회의록 작업");
  await expect(page.locator(".meetings-review-card")).toContainText("결과 대기");

  await meetingsPane.getByRole("button", { name: "전체" }).click();
  const progressDock = page.locator(".meetings-progress-dock");
  await expect(progressDock).toContainText("진행 중인 회의록 작업");
  await expect(progressDock.locator(".meetings-progress-list")).toBeVisible();
  await expect(progressDock.getByRole("button", { name: "진행 패널 접기" })).toHaveAttribute(
    "aria-expanded",
    "true",
  );

  await progressDock.getByRole("button", { name: "진행 패널 접기" }).click();
  await expect(progressDock).toHaveClass(/collapsed/);
  await expect(progressDock.locator(".meetings-progress-list")).toBeHidden();
  await expect(progressDock.getByRole("button", { name: "진행 패널 펼치기" })).toHaveAttribute(
    "aria-expanded",
    "false",
  );

  await progressDock.getByRole("button", { name: "진행 패널 펼치기" }).click();
  await expect(progressDock.locator(".meetings-progress-list")).toBeVisible();
  const initialDockHeight = await progressDock.evaluate((element) =>
    Math.round(element.getBoundingClientRect().height),
  );
  const resizeHandle = progressDock.locator(".meetings-progress-resize-handle");
  await expect(resizeHandle).toBeVisible();
  const resizeHandleBox = await resizeHandle.boundingBox();
  expect(resizeHandleBox).not.toBeNull();
  if (!resizeHandleBox) throw new Error("Missing meetings progress resize handle box.");
  await page.mouse.move(
    resizeHandleBox.x + resizeHandleBox.width / 2,
    resizeHandleBox.y + resizeHandleBox.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(
    resizeHandleBox.x + resizeHandleBox.width / 2,
    resizeHandleBox.y + resizeHandleBox.height / 2 - 56,
  );
  await page.mouse.up();
  await expect
    .poll(() =>
      progressDock.evaluate((element) => Math.round(element.getBoundingClientRect().height)),
    )
    .toBeGreaterThan(initialDockHeight + 32);

  const storedDockHeight = await page.evaluate(() => {
    let raw: string | null = null;
    for (let index = 0; index < window.localStorage.length; index += 1) {
      const key = window.localStorage.key(index);
      if (key?.startsWith("maru:meetings:progress-dock:")) {
        raw = window.localStorage.getItem(key);
        break;
      }
    }
    if (!raw) return 0;
    return Math.round(JSON.parse(raw).height);
  });
  expect(storedDockHeight).toBeGreaterThan(initialDockHeight + 32);

  await page.reload();
  const reloadedMeetingsPane = page.locator(".meetings-pane");
  await openMode(page, "회의록");
  await reloadedMeetingsPane.getByRole("button", { name: /녹취록/ }).click();
  await reviewPastedSource("새 회의록 작업으로 저장된 패널 높이를 확인한다.");
  await reloadedMeetingsPane.getByRole("button", { name: "회의록 생성" }).click();
  await page.getByRole("button", { name: "Codex로 실행" }).click();
  await reloadedMeetingsPane.getByRole("button", { name: "전체" }).click();
  const restoredDock = page.locator(".meetings-progress-dock");
  await expect(restoredDock).toBeVisible();
  await expect
    .poll(() =>
      restoredDock.evaluate((element) => Math.round(element.getBoundingClientRect().height)),
    )
    .toBe(storedDockHeight);

  // External summaries use the same mandatory source review and runtime chooser.
  await meetingsPane.getByRole("button", { name: /외부 회의록 교정/ }).click();
  await reviewPastedSource("외부 노트 초안을 회의록 형식으로 정리한다.");
  await reloadedMeetingsPane.getByRole("button", { name: "회의록 생성" }).click();
  await expect(page.locator(".meetings-runtime-chooser")).toContainText("실행 엔진 선택");
  await expect(page.locator(".meetings-run-panel")).toContainText("진행 중인 회의록 작업");
});

test("opens document studio with the seven-step shell", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "스튜디오");
  await expect(page.locator(".studio-pane")).toBeVisible();
  await expect(page.locator(".studio-header")).toContainText("문서 스튜디오");
  await expect(page.locator(".studio-header")).not.toContainText("Phase 4");
  await expect(page.locator(".studio-step-button")).toHaveCount(7);
  await expect(page.locator(".studio-step-rail")).toContainText("원본");
  await expect(page.locator(".studio-step-rail")).toContainText("패키지");
  await expect(page.locator(".studio-active-document")).toContainText(
    "Maru 사업 주간 점검 회의",
  );

  await page.getByRole("button", { name: "릴리스 상태" }).click();
  const release = page.getByRole("region", { name: "릴리스 상태" });
  await expect(release.getByRole("listitem")).toHaveCount(5);
  await expect(release.getByRole("listitem").filter({ hasText: "공유 사본" })).toContainText("대기");
  await release.getByRole("listitem").filter({ hasText: "렌더링 및 검증" }).getByRole("button").click();
  await expect(release).toHaveCount(0);
  await expect(page.locator(".studio-step-button.active")).toContainText("내보내기");
});

test("shows the meetings settings tab in the settings window shell", async ({ page }) => {
  await page.goto("/?window=settings&workPath=mock%3A%2F%2Fmaru-sample-workspace&tab=meetings");

  await expect(page.getByRole("tab", { name: "회의록" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(page.getByText("회의록 루트", { exact: true })).toBeVisible();
  await expect(page.getByText("작업 로그 append", { exact: true })).toBeVisible();
});

test("edits the document ignore list in settings", async ({ page }) => {
  await page.goto("/?window=settings&workPath=mock%3A%2F%2Fmaru-sample-workspace&tab=ignore");

  await expect(page.getByRole("tab", { name: "숨김 목록" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  const list = page.locator(".ignore-list").first();
  await expect(page.locator(".ignore-list code", { hasText: "*.png" })).toHaveCount(0);
  await page.locator(".ignore-add input").fill("*.png");
  await page.locator(".ignore-add button").click();
  await expect(list.locator("code", { hasText: "*.png" })).toBeVisible();
  // Re-adding the same pattern is refused instead of duplicating the row.
  await page.locator(".ignore-add input").fill("*.png");
  await page.locator(".ignore-add button").click();
  await expect(list.locator("code", { hasText: "*.png" })).toHaveCount(1);
  await expect(page.getByText("이미 등록된 패턴입니다.")).toBeVisible();
});

test("offers ignoring an entry from every workspace listing", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");

  // Documents list.
  const documentList = page.locator(".document-list");
  await documentList
    .getByRole("button", { name: /Maru 사업 주간 점검 회의/ })
    .first()
    .click({ button: "right" });
  await expect(
    page.locator(".context-menu").getByRole("menuitem", { name: /숨김 목록에 추가/ }),
  ).toBeVisible();
  await page.keyboard.press("Escape");

  // Right-rail Explorer tree.
  await ensureRightPaneVisible(page);
  const rightPane = page.locator(".outline-pane");
  await rightPane.getByRole("tab", { name: "Explorer" }).click();
  const explorer = rightPane.locator(".explorer-pane");
  await explorer
    .getByRole("tree", { name: "Workspace 파일 트리" })
    .getByRole("treeitem", { name: "attachments" })
    .click({ button: "right" });
  await expect(
    page.locator(".context-menu").getByRole("menuitem", { name: /숨김 목록에 추가/ }),
  ).toBeVisible();
  await page.keyboard.press("Escape");

  // Files workbench.
  await openMode(page, "파일");
  await page.locator(".files-list-row").first().click({ button: "right" });
  await expect(
    page.locator(".files-context-menu").getByRole("menuitem", { name: /숨김 목록에 추가/ }),
  ).toBeVisible();
});

test("opens dot sync management in Jobs without a Tauri runtime", async ({ page }) => {
  await page.goto("/?window=settings&workPath=mock%3A%2F%2Fmaru-sample-workspace&tab=jobs");

  await expect(page.getByRole("tab", { name: "작업" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(page.getByText("워크스페이스 동기화", { exact: true })).toBeVisible();
  await expect(page.getByText("dot CLI가 설치되지 않음", { exact: true })).toBeVisible();
  await expect(page.getByText("예약 작업 (launchd)", { exact: true })).toBeVisible();
});

test("manages secrets settings with full-width scroll and explicit reveal", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1200, height: 720 });
  await page.goto("/?window=settings&workPath=mock%3A%2F%2Fmaru-sample-workspace&tab=secrets");

  await expect(page.getByRole("tab", { name: "비밀 정보" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  const body = page.locator(".settings-overlay .system-body");
  const form = body.locator(".secrets-settings-form");
  await expect(form).toBeVisible();
  await expect(form).toContainText("작업공간 비밀 정보");
  await expect(form).toContainText("관리 인벤토리");
  const inventoryTable = form.locator(".secrets-inventory-table");
  await expect(inventoryTable).toBeVisible();
  await expect(inventoryTable).not.toContainText(".DS_Store");

  const bodyBox = await body.boundingBox();
  const formBox = await form.boundingBox();
  expect(bodyBox).not.toBeNull();
  expect(formBox).not.toBeNull();
  if (!bodyBox || !formBox) return;
  expect(formBox.width).toBeGreaterThan(bodyBox.width * 0.85);

  const scrollMetrics = await body.evaluate((element) => ({
    clientHeight: element.clientHeight,
    scrollHeight: element.scrollHeight,
  }));
  expect(scrollMetrics.scrollHeight).toBeGreaterThan(scrollMetrics.clientHeight);

  await form.getByRole("button", { name: "드라이런" }).click();
  const migrationPanel = form.locator(".settings-section-panel", {
    hasText: "마이그레이션 드라이런",
  });
  await expect(migrationPanel).toBeVisible();
  await expect(migrationPanel).toContainText("작업 3개 · 2개 선택됨");
  const applySelected = migrationPanel.getByRole("button", { name: "선택 항목 적용" });
  await expect(applySelected).toBeEnabled();

  const automaticActionCheck = migrationPanel.getByRole("checkbox", {
    name: "create-legacy-symlink .secrets 선택",
  });
  await expect(automaticActionCheck).toBeDisabled();
  await expect(automaticActionCheck).not.toBeChecked();

  const selectedChecks = migrationPanel.locator('input[type="checkbox"]:not(:disabled)');
  await expect(selectedChecks).toHaveCount(2);
  const checkCount = await selectedChecks.count();
  for (let index = 0; index < checkCount; index += 1) {
    await selectedChecks.nth(index).uncheck();
  }
  await expect(migrationPanel).toContainText("작업 3개 · 0개 선택됨");
  await expect(applySelected).toBeDisabled();
  await selectedChecks.first().check();
  await expect(migrationPanel).toContainText("작업 3개 · 1개 선택됨");
  await applySelected.click();
  await expect(form.locator(".settings-section-panel", { hasText: "적용된 마이그레이션" })).toBeVisible();

  await form
    .getByRole("button", {
      name: /services\/telegram-monitor\.config\.yaml 공개 및 편집/,
    })
    .click();
  const dialog = page.locator(".secret-editor-dialog");
  await expect(dialog).toBeVisible();
  const textarea = dialog.locator("textarea");
  await expect(textarea).toBeDisabled();
  await expect(textarea).toHaveValue("");
  await expect(dialog.getByRole("button", { name: "저장" })).toBeDisabled();

  await dialog.getByRole("button", { name: "공개" }).click();
  await expect(textarea).toBeEnabled();
  await expect(textarea).toHaveValue(/api_hash/);
  await expect(dialog.getByRole("button", { name: "저장" })).toBeEnabled();

  const confirmDialogPromise = new Promise<string>((resolve) => {
    page.once("dialog", async (confirmDialog) => {
      const message = confirmDialog.message();
      await confirmDialog.dismiss();
      resolve(message);
    });
  });
  await dialog.getByRole("button", { name: "삭제" }).click();
  const confirmMessage = await confirmDialogPromise;
  expect(confirmMessage).toContain(
    "텍스트 시크릿 파일 .maru/secrets/services/telegram-monitor.config.yaml 를 삭제할까요?",
  );
  expect(confirmMessage).not.toContain("metadata entry");
  await expect(dialog).toBeVisible();
});

test("supports tree bulk controls and Finder/Files context menu", async ({ page }) => {
  await page.goto("/");

  const documentList = page.locator(".document-list");
  await expect(documentList.getByRole("button", { name: /references/ })).toBeVisible();
  await expect(documentList.getByRole("button", { name: /Maru 용어집/ })).toHaveCount(0);

  await documentList.getByRole("button", { name: "모두 펴기" }).click();
  await expect(documentList.getByRole("button", { name: /Maru 용어집/ })).toBeVisible();

  await documentList.getByRole("button", { name: "모두 접기" }).click();
  await expect(documentList.getByRole("button", { name: /Maru 용어집/ })).toHaveCount(0);

  await documentList.getByRole("button", { name: "모두 펴기" }).click();
  await expect(documentList.getByRole("button", { name: /Maru 용어집/ })).toBeVisible();

  await documentList.getByRole("button", { name: /Maru 용어집/ }).click({
    button: "right",
  });
  await expect(page.getByRole("menuitem", { name: "파일 열기" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Finder에서 보기" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Files에서 보기" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "경로 복사", exact: true })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "상대 경로 복사" })).toBeVisible();

  await page.getByRole("menuitem", { name: "Files에서 보기" }).click();
  await expect(page.locator(".files-workbench")).toBeVisible();
  const revealedFile = page.locator(".files-list-row", { hasText: "maru-glossary.md" });
  await expect(revealedFile).toBeVisible();
  await expect(revealedFile).toHaveAttribute("aria-selected", "true");
  await expect(revealedFile).toBeFocused();
});

test("shows supported document tab menu items and performs file operations", async ({
  page,
}) => {
  await page.goto("/");

  const documentList = page.locator(".document-list");
  await documentList.getByRole("button", { name: "모두 펴기" }).click();
  await documentList.getByRole("button", { name: /Maru 용어집/ }).click();
  await documentList.getByRole("button", { name: "목록" }).click();

  const glossaryTab = page.locator(".document-tab[title='references/maru-glossary.md']");
  await expect(glossaryTab).toBeVisible();
  await glossaryTab.click({ button: "right" });

  const menu = page.locator(".document-tab-context-menu");
  await expect(menu.getByRole("menuitem", { name: "닫기", exact: true })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "다른 탭 닫기" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "오른쪽 탭 닫기" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "저장된 탭 닫기" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "이름 복사" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "상대 경로 복사" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "이름 변경..." })).toBeEnabled();
  await expect(menu.getByRole("menuitem", { name: "이동..." })).toBeEnabled();
  await expect(menu.getByRole("menuitem", { name: "복제..." })).toBeEnabled();
  await expect(menu.getByRole("menuitem", { name: "삭제" })).toBeEnabled();
  await expect(menu.getByRole("menuitem", { name: "미리보기 열기" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Finder에서 보기" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Explorer View에서 보기" })).toBeVisible();
  await expect(menu).not.toContainText("Remote URL");
  await expect(menu).not.toContainText("Share");
  await expect(menu).not.toContainText("Open Changes");
  await expect(menu).not.toContainText("File History");
  await expect(menu).not.toContainText("Reopen Editor With");

  await menu.getByRole("menuitem", { name: "Explorer View에서 보기" }).click();
  const revealedGlossary = documentList.getByRole("button", { name: /Maru 용어집/ });
  await expect(documentList.getByRole("button", { name: "트리" })).toHaveClass(/active/);
  await expect(revealedGlossary).toBeVisible();
  await expect(revealedGlossary).toBeFocused();

  await glossaryTab.click({ button: "right" });
  await page
    .locator(".document-tab-context-menu")
    .getByRole("menuitem", { name: "복제..." })
    .click();
  const copyTab = page.locator(".document-tab[title='references/maru-glossary-copy.md']");
  await expect(copyTab).toBeVisible();

  await copyTab.click({ button: "right" });
  await page
    .locator(".document-tab-context-menu")
    .getByRole("menuitem", { name: "이름 변경..." })
    .click();
  // In-app text prompt (#377): the app webview shows no window.prompt.
  const renamePrompt = page.getByRole("dialog", { name: "새 파일 이름" });
  await renamePrompt.getByRole("textbox").fill("maru-glossary-renamed");
  await renamePrompt.getByRole("button", { name: "확인" }).click();
  const renamedTab = page.locator(".document-tab[title='references/maru-glossary-renamed.md']");
  await expect(renamedTab).toBeVisible();

  await renamedTab.click({ button: "right" });
  await page
    .locator(".document-tab-context-menu")
    .getByRole("menuitem", { name: "이동..." })
    .click();
  const movePrompt = page.getByRole("dialog", { name: "이동할 workspace-relative .md 경로" });
  await movePrompt.getByRole("textbox").fill("moved/maru-glossary-renamed.md");
  await movePrompt.getByRole("button", { name: "확인" }).click();
  const movedTab = page.locator(".document-tab[title='moved/maru-glossary-renamed.md']");
  await expect(movedTab).toBeVisible();
  await expect(page.locator("textarea.source-editor")).toHaveValue(/# Maru 용어집/);

  await movedTab.click({ button: "right" });
  await page
    .locator(".document-tab-context-menu")
    .getByRole("menuitem", { name: "삭제" })
    .click();
  // #441: the delete is reviewed in the app dialog, then goes to the system Trash.
  const deleteDialog = page.getByRole("dialog", { name: "문서 삭제" });
  await deleteDialog.getByRole("button", { name: "파일 1개 삭제" }).click();
  await expect(movedTab).toHaveCount(0);
  await expect(
    page.locator(".toast", { hasText: "휴지통으로 옮겼습니다: moved/maru-glossary-renamed.md" }),
  ).toBeVisible();
});

test("suppresses native context menus outside document surfaces", async ({ page }) => {
  await page.goto("/");

  const topbarPrevented = await page.locator(".topbar").evaluate((node) => {
    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      button: 2,
    });
    return !node.dispatchEvent(event);
  });
  expect(topbarPrevented).toBe(true);

  const editorPrevented = await page.locator("textarea.source-editor").evaluate((node) => {
    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      button: 2,
    });
    return !node.dispatchEvent(event);
  });
  expect(editorPrevented).toBe(false);
});

test("keeps macOS window controls outside custom drag regions", async ({ page }) => {
  await page.goto("/");

  const dragRegion = await page.locator(".topbar").evaluate((node) => {
    const guard = node.querySelector(".topbar-window-controls-guard");
    if (!(guard instanceof HTMLElement)) {
      throw new Error("Missing topbar window-controls guard");
    }
    const guardBox = guard.getBoundingClientRect();
    return {
      hasTauriDragRegion: node.hasAttribute("data-tauri-drag-region"),
      topbarAppRegion: window.getComputedStyle(node).getPropertyValue("-webkit-app-region"),
      guardAppRegion: window.getComputedStyle(guard).getPropertyValue("-webkit-app-region"),
      guardWidth: guardBox.width,
    };
  });

  expect(dragRegion.hasTauriDragRegion).toBe(true);
  expect(dragRegion.topbarAppRegion).toBe("drag");
  expect(dragRegion.guardAppRegion).toBe("no-drag");
  expect(dragRegion.guardWidth).toBeGreaterThanOrEqual(70);
});

test("drives the Files folder tree and reveals only the target's chain", async ({ page }) => {
  await page.goto("/");
  await openMode(page, "파일");

  const files = page.locator(".files-workbench");
  const tree = files.getByRole("tree");
  await expect(files).toBeVisible();

  // Root children are always listed; bulk actions drive everything below them.
  // (The sample workspace tree is flat, so nested expansion is unit-tested in
  // filesWorkbench.test.ts rather than here.)
  await expect(tree.getByRole("button", { name: "attachments", exact: true })).toBeVisible();
  await files.getByRole("button", { name: "모두 펴기" }).click();
  await expect(tree.getByRole("button", { name: "attachments", exact: true })).toBeVisible();
  await files.getByRole("button", { name: "모두 접기" }).click();
  await expect(tree.getByRole("button", { name: "attachments", exact: true })).toBeVisible();

  // Expand/collapse current are only meaningful inside a folder.
  await expect(files.getByRole("button", { name: "현재 폴더 펴기" })).toBeDisabled();
  await tree.getByRole("button", { name: "attachments", exact: true }).click();
  await expect(files.getByRole("button", { name: "현재 폴더 펴기" })).toBeEnabled();
  await expect(files.locator(".files-breadcrumbs")).toContainText("attachments");

  // Selecting a file keeps the folder chain the tree is showing.
  await files.locator(".files-list-row", { hasText: "rise-budget-review.pdf" }).click();
  await expect(files.locator(".files-breadcrumbs")).toContainText("attachments");
});

test("scopes Files select-all to rows, search text, or preview text", async ({ page }) => {
  await page.goto("/");
  await openMode(page, "파일");

  const files = page.locator(".files-workbench");
  const rows = files.locator(".files-list-row");
  const meeting = rows.filter({ hasText: "maru-weekly-meeting.md" });
  await expect(meeting).toBeVisible();
  const rowCount = await rows.count();
  const appShortcut = await page.evaluate(() =>
    navigator.platform.toLowerCase().includes("mac") ? "Meta+A" : "Control+A",
  );
  // `Desktop Chrome` advertises a Windows UA even when Playwright runs on
  // macOS. Maru follows the browser platform, while Chromium's native input
  // editing follows the host OS, so exercise each boundary with its own combo.
  const nativeShortcut = process.platform === "darwin" ? "Meta+A" : "Control+A";

  await meeting.click();
  await page.keyboard.press(appShortcut);
  await expect(files.locator('.files-list-row[aria-selected="true"]')).toHaveCount(rowCount);

  const search = files.getByPlaceholder("파일명, 경로 검색");
  await search.fill("maru");
  await expect(search).toBeFocused();
  await search.press(nativeShortcut);
  await expect
    .poll(() =>
      search.evaluate((input: HTMLInputElement) => ({
        start: input.selectionStart,
        end: input.selectionEnd,
        length: input.value.length,
      })),
    )
    .toEqual({ start: 0, end: 4, length: 4 });

  await search.fill("");
  await meeting.click();
  const inlineEditor = files.locator(".inline-document-editor");
  await expect(inlineEditor).toBeVisible();
  await inlineEditor.locator(".tab-trigger", { hasText: "미리보기" }).click();
  const preview = files.locator(".preview-surface");
  await expect(preview).toContainText("Maru 사업 주간 점검 회의");
  await preview.click({ position: { x: 80, y: 80 } });
  await page.keyboard.press(appShortcut);
  await expect
    .poll(() => page.evaluate(() => window.getSelection()?.toString() ?? ""))
    .toContain("Maru 사업 주간 점검 회의");
});

test("edits Markdown in Files and shares the saved draft with Documents", async ({ page }) => {
  await page.goto("/");
  await openMode(page, "파일");

  const files = page.locator(".files-workbench");
  const meeting = files.locator(".files-list-row", { hasText: "maru-weekly-meeting.md" });
  await meeting.click();
  const editor = files.locator(".inline-document-editor");
  await expect(editor).toBeVisible();
  await expect(editor.locator(".tab-trigger", { hasText: "리치" })).toBeVisible();
  await expect(editor.locator(".tab-trigger", { hasText: "원문" })).toBeVisible();
  await expect(editor.locator(".tab-trigger", { hasText: "미리보기" })).toBeVisible();

  const source = editor.locator("textarea.source-editor");
  const marker = "Files inline editor marker 4862";
  await source.fill(`${await source.inputValue()}\n\n${marker}`);
  await expect(editor.getByText("저장 필요")).toBeVisible();

  const attachments = files.locator(".files-list-row", { hasText: "attachments" });
  await expect(attachments).toBeVisible();
  await attachments.click();
  await meeting.click();
  await expect(editor.locator("textarea.source-editor")).toHaveValue(new RegExp(marker));

  const saveShortcut = await page.evaluate(() =>
    navigator.platform.toLowerCase().includes("mac") ? "Meta+S" : "Control+S",
  );
  await source.focus();
  await page.keyboard.press(saveShortcut);
  await expect(editor.getByText("저장됨")).toBeVisible();
  await editor.locator(".tab-trigger", { hasText: "미리보기" }).click();
  await expect(editor.locator(".preview-surface")).toContainText(marker);

  await editor.getByRole("button", { name: "문서에서 열기" }).click();
  await expect(page.locator(".document-list")).toBeVisible();
  await page.locator(".tab-trigger", { hasText: "원문" }).click();
  await expect(page.locator("textarea.source-editor")).toHaveValue(new RegExp(marker));
});

test("keeps a Files draft intact when revision-checked save conflicts", async ({ page }) => {
  await page.addInitScript(() => {
    (window as unknown as {
      __MARU_E2E_INVOKE__: Record<string, () => unknown>;
    }).__MARU_E2E_INVOKE__ = {
      save_document: () => {
        throw Object.assign(new Error("revision changed"), { code: "document_conflict" });
      },
    };
  });
  await page.goto("/");
  await openMode(page, "파일");
  const files = page.locator(".files-workbench");
  await files.locator(".files-list-row", { hasText: "maru-weekly-meeting.md" }).click();
  const editor = files.locator(".inline-document-editor");
  const source = editor.locator("textarea.source-editor");
  const marker = "conflicting Files draft 6184";
  await source.fill(`${await source.inputValue()}\n\n${marker}`);
  await editor.getByRole("button", { name: "저장", exact: true }).click();

  await expect(editor.getByRole("alert")).toContainText("document_conflict");
  await expect(source).toHaveValue(new RegExp(marker));
  page.once("dialog", (dialog) => dialog.accept());
  await editor.getByRole("button", { name: "디스크에서 다시 불러오기" }).click();
  await expect(source).not.toHaveValue(new RegExp(marker));
});

test("switches between standalone Documents and Files workspaces", async ({ page }) => {
  await page.goto("/");

  await expect(page.locator(".document-list")).toBeVisible();
  await openMode(page, "파일");

  const files = page.locator(".files-workbench");
  await expect(files).toBeVisible();
  await expect(files.locator(".files-tree-pane")).toBeVisible();
  await expect(files.locator(".files-collection-pane")).toBeVisible();
  await expect(files.locator(".files-preview-pane")).toBeVisible();
  await expect(files.locator(".files-list-row", { hasText: "attachments" })).toBeVisible();
  await expect(
    files.locator(".files-list-row", { hasText: "rise-budget-review.pdf" }),
  ).toHaveCount(0);

  await page.reload();
  await expect(page.locator(".files-workbench")).toBeVisible();

  await files.getByRole("tree").getByRole("button", { name: "attachments", exact: true }).click();
  const pdf = files.locator(".files-list-row", { hasText: "rise-budget-review.pdf" });
  await expect(pdf).toBeVisible();
  await pdf.click();
  await expect(files.locator(".binary-viewer--pdf")).toBeVisible();

  await files.getByRole("button", { name: "폴더 트리 숨기기" }).click();
  await expect(files.locator(".files-tree-pane")).toHaveCount(0);
  await files.getByRole("button", { name: "폴더 트리 보이기" }).click();
  await expect(files.locator(".files-tree-pane")).toBeVisible();

  await openMode(page, "문서");
  await expect(page.locator(".document-list")).toBeVisible();
  await expect(page.locator(".files-workbench")).toHaveCount(0);
});

test("queues selected files in the right Files pane and applies explicitly", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "파일");
  const files = page.locator(".files-workbench");
  await files.locator(".files-list-row", { hasText: "maru-weekly-meeting.md" }).click();
  await files.getByRole("button", { name: "선택 파일 추가" }).click();
  await openMode(page, "문서");

  const rightPane = page.locator(".outline-pane");
  await expect(rightPane.getByRole("tab", { name: "파일" })).toHaveAttribute("aria-selected", "true");
  await expect(rightPane.getByRole("button", { name: "아이콘 보기" })).toHaveClass(/active/);
  await expect(rightPane.locator(".right-list.file-shelf-icons")).toBeVisible();
  await expect(rightPane.locator(".right-list-item.queue", { hasText: "maru-weekly-meeting.md" })).toBeVisible();
  await expect(rightPane.locator('.queue-file-icon[data-kind="markdown"]')).toBeVisible();
  await rightPane.getByRole("button", { name: "리스트 보기" }).click();
  await expect(rightPane.locator(".right-list.file-shelf-icons")).toHaveCount(0);
  await rightPane.getByRole("button", { name: "Apply" }).click();
  await expect(rightPane.locator(".right-list-item.queue.done", { hasText: "완료" })).toBeVisible();
});

test("clears selected and all file shelf items explicitly", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "파일");
  const files = page.locator(".files-workbench");
  await files.locator(".files-list-row", { hasText: "maru-weekly-meeting.md" }).click();
  await files.getByRole("button", { name: "선택 파일 추가" }).click();
  await files.getByPlaceholder("파일명, 경로 검색").fill("minutes-template");
  await files.locator(".files-list-row", { hasText: "minutes-template.md" }).click();
  await files.getByRole("button", { name: "선택 파일 추가" }).click();
  await openMode(page, "문서");

  const rightPane = page.locator(".outline-pane");
  await rightPane.getByRole("tab", { name: "파일" }).click();
  await expect(rightPane.locator(".right-list-item.queue")).toHaveCount(2);

  await rightPane.locator(".right-list-item.queue", { hasText: "minutes-template.md" }).click();
  await rightPane.getByRole("button", { name: "선택 항목 1개 비우기" }).click();
  await expect(rightPane.locator(".right-list-item.queue", { hasText: "minutes-template.md" })).toHaveCount(0);
  await expect(rightPane.locator(".right-list-item.queue", { hasText: "maru-weekly-meeting.md" })).toBeVisible();

  await rightPane.getByRole("button", { name: "전체 비우기" }).click();
  await expect(rightPane.locator(".right-list-item.queue")).toHaveCount(0);
  await expect(rightPane.locator(".outline-empty", { hasText: "대기 중인 파일 작업이 없습니다." })).toBeVisible();
});

test("copies selected Files items with the internal clipboard", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "파일");
  const files = page.locator(".files-workbench");
  await files.getByPlaceholder("파일명, 경로 검색").fill(".md");
  await files.locator(".files-list-row", { hasText: "maru-weekly-meeting.md" }).click();
  await files.locator(".files-list-row", { hasText: "minutes-template.md" }).click({
    modifiers: ["Meta"],
  });
  await files.getByRole("button", { name: "복사", exact: true }).click();
  await expect(files.locator(".files-statusbar")).toContainText("2개 항목 복사 대기");

  await files.getByRole("tree").getByRole("button", { name: "templates", exact: true }).click();
  await files.getByRole("button", { name: "붙여넣기", exact: true }).click();
  await expect(page.locator(".toast")).toHaveCount(0);
});

test("drags a Documents list item into the right Files shelf", async ({ page }) => {
  await page.goto("/");

  const explorer = page.locator(".document-list");
  await explorer.getByRole("button", { name: "목록" }).click();
  await page
    .locator(".document-list .doc-row", { hasText: "Maru 사업 주간 점검 회의" })
    .dragTo(page.locator(".outline-pane").getByRole("tab", { name: "파일" }));

  const rightPane = page.locator(".outline-pane");
  await expect(rightPane.getByRole("tab", { name: "파일" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(
    rightPane.locator(".right-list-item.queue", { hasText: "maru-weekly-meeting.md" }),
  ).toBeVisible();
});

test("drags explorer items directly onto left tree targets", async ({ page }) => {
  await page.goto("/");

  const explorer = page.locator(".document-list");
  await explorer.getByRole("button", { name: "모두 펴기" }).click();
  await page
    .locator(".document-list .tree-row.file", { hasText: "Maru 사업 주간 점검 회의" })
    .dragTo(page.locator(".document-list .tree-row.folder", { hasText: "references" }));

  const rightPane = page.locator(".outline-pane");
  await expect(rightPane.getByRole("tab", { name: "파일" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(rightPane.locator(".right-list-item.queue.done")).toHaveCount(1);
});

test("drags multi-selected Files rows onto a folder tree target", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "파일");
  const files = page.locator(".files-workbench");
  await files.getByPlaceholder("파일명, 경로 검색").fill(".md");
  await files.locator(".files-list-row", { hasText: "maru-weekly-meeting.md" }).click();
  await files.locator(".files-list-row", { hasText: "minutes-template.md" }).click({
    modifiers: ["Meta"],
  });

  // dispatchDrag instead of dragTo: dragTo scrolls the drop target into view
  // while the button is down, which shifts the virtualized rows under the
  // pointer and starts the drag from the wrong row.
  await dispatchDrag(
    page,
    ".files-list .files-list-row",
    "maru-weekly-meeting.md",
    ".files-tree-scroll .files-tree-row",
    "attachments",
  );

  await expect(page.locator(".toast")).toHaveCount(0);
  await expect(files.locator(".files-statusbar")).toContainText("0개 선택");
});

test("blocks moving dirty open documents by drag and drop", async ({ page }) => {
  await page.goto("/");

  const textarea = page.locator("textarea.source-editor");
  await textarea.fill(`${await textarea.inputValue()}\n\nUnsaved local edit`);

  const explorer = page.locator(".document-list");
  await explorer.getByRole("button", { name: "모두 펴기" }).click();
  await dispatchDrag(
    page,
    ".document-list .tree-row.file",
    "Maru 사업 주간 점검 회의",
    ".document-list .tree-row.folder",
    "references",
    true,
  );

  await expect(page.locator(".toast")).toContainText("저장되지 않은 문서는 이동할 수 없습니다");
  await expect(page.locator(".outline-pane .right-list-item.queue.done")).toHaveCount(0);
});

test("resizes document and right panes with drag handles", async ({ page }) => {
  await page.goto("/");

  const documentList = page.locator(".document-list");
  const outlinePane = page.locator(".outline-pane");
  await expect(documentList).toBeVisible();
  await expect(outlinePane).toBeVisible();

  const initialDocumentBox = await documentList.boundingBox();
  const documentHandleBox = await page.locator(".documents-pane-resize").boundingBox();
  expect(initialDocumentBox).not.toBeNull();
  expect(documentHandleBox).not.toBeNull();
  if (!initialDocumentBox || !documentHandleBox) return;

  await page.mouse.move(
    documentHandleBox.x + documentHandleBox.width / 2,
    documentHandleBox.y + documentHandleBox.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(
    documentHandleBox.x + documentHandleBox.width / 2 + 70,
    documentHandleBox.y + documentHandleBox.height / 2,
  );
  await page.mouse.up();

  const resizedDocumentBox = await documentList.boundingBox();
  expect(resizedDocumentBox).not.toBeNull();
  if (!resizedDocumentBox) return;
  expect(resizedDocumentBox.width).toBeGreaterThan(initialDocumentBox.width + 40);

  const initialOutlineBox = await outlinePane.boundingBox();
  const outlineHandleBox = await page.locator(".outline-pane-resize").boundingBox();
  expect(initialOutlineBox).not.toBeNull();
  expect(outlineHandleBox).not.toBeNull();
  if (!initialOutlineBox || !outlineHandleBox) return;

  await page.mouse.move(
    outlineHandleBox.x + outlineHandleBox.width / 2,
    outlineHandleBox.y + outlineHandleBox.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(
    outlineHandleBox.x + outlineHandleBox.width / 2 - 60,
    outlineHandleBox.y + outlineHandleBox.height / 2,
  );
  await page.mouse.up();

  const resizedOutlineBox = await outlinePane.boundingBox();
  expect(resizedOutlineBox).not.toBeNull();
  if (!resizedOutlineBox) return;
  expect(resizedOutlineBox.width).toBeGreaterThan(initialOutlineBox.width + 35);
});

test("keeps split editor modes independent and constrained to their pane widths", async ({ page }) => {
  await page.goto("/");

  await page.locator(".tab-trigger", { hasText: "원문" }).click();
  await page.getByLabel("오른쪽으로 분할").first().click();

  const panes = page.locator(".editor-split-shell.split .editor-pane");
  await expect(panes).toHaveCount(2);
  await expect(page.locator(".editor-split-shell.split textarea.source-editor")).toHaveCount(2);

  await panes.nth(0).locator(".tab-trigger", { hasText: "미리보기" }).click();
  await expect(panes.nth(0).locator(".preview-surface")).toBeVisible();
  await expect(panes.nth(1).locator("textarea.source-editor")).toBeVisible();

  for (let i = 0; i < 2; i += 1) {
    const paneBox = await panes.nth(i).boundingBox();
    const editorBox = await panes
      .nth(i)
      .locator(i === 0 ? ".preview-surface" : "textarea.source-editor")
      .boundingBox();
    expect(paneBox).not.toBeNull();
    expect(editorBox).not.toBeNull();
    if (!paneBox || !editorBox) return;
    expect(editorBox.x).toBeGreaterThanOrEqual(paneBox.x - 1);
    expect(editorBox.x + editorBox.width).toBeLessThanOrEqual(paneBox.x + paneBox.width + 1);
  }

  await expect
    .poll(() =>
      page.evaluate(() =>
        Array.from({ length: window.localStorage.length }, (_, index) =>
          window.localStorage.getItem(window.localStorage.key(index) ?? ""),
        ).some((value) => {
          if (!value) return false;
          try {
            const modes = JSON.parse(value)?.ui?.editorPaneViewModes;
            return modes?.left === "preview" && modes?.right === "source";
          } catch {
            return false;
          }
        }),
      ),
    )
    .toBe(true);
});

test("manages Terminal and Graph in one persistent bottom or right panel", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");

  await page.getByLabel("패널에서 그래프 열기").click();

  const panel = page.locator(".terminal-panel");
  const graphSurface = page.getByTestId("panel-graph-surface");
  await expect(panel).not.toHaveClass(/collapsed/);
  await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-bottom/);
  await expect(page.getByTestId("panel-graph-tab")).toHaveAttribute("aria-selected", "true");
  await expect(graphSurface).toBeVisible();
  await expect(graphSurface.getByTestId("graph-mode")).toBeVisible();
  await expect(page.locator(".document-tab.active")).toBeVisible();

  await graphSurface.getByTestId("graph-search-toggle").click();
  await expect(graphSurface.getByTestId("graph-search")).toBeVisible();

  const documentList = page.locator(".document-list");
  await documentList.getByRole("button", { name: "모두 펴기" }).click();
  await documentList.getByRole("button", { name: /Maru 용어집/ }).click();
  await expect(graphSurface).toBeVisible();
  await expect(
    page.locator(".editor-pane").locator(".document-tab-title", {
      hasText: "Maru 용어집",
    }),
  ).toBeVisible();

  await panel.getByRole("tab", { name: "터미널" }).click();
  await expect(panel.getByRole("tab", { name: "터미널" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(page.locator(".terminal-workspace")).toBeVisible();
  await expect(graphSurface).toBeHidden();
  await page.getByTestId("terminal-theme-select").selectOption("light");
  await expect(panel).toHaveAttribute("data-terminal-theme", "light");
  await expect
    .poll(() =>
      page
        .locator(".terminal-workspace")
        .evaluate((element) => getComputedStyle(element).backgroundColor),
    )
    .toBe("rgb(255, 255, 255)");

  await page.getByTestId("panel-graph-tab").click();
  await page.getByTestId("panel-graph-theme-select").selectOption("light");
  await expect(graphSurface.locator(".graph-view")).toHaveAttribute(
    "data-graph-theme",
    "light",
  );

  await runCommandPaletteAction(page, "패널을 오른쪽에 배치");
  await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-right/);

  await expect
    .poll(() =>
      page.evaluate(() =>
        Array.from({ length: window.localStorage.length }, (_, index) =>
          window.localStorage.getItem(window.localStorage.key(index) ?? ""),
        ).some((value) => {
          if (!value) return false;
          try {
            const parsed = JSON.parse(value);
            const layout = parsed?.ui?.layout;
            return (
              layout?.terminalOpen === true &&
              layout?.terminalDock === "right" &&
              layout?.toolPanelSurface === "graph" &&
              parsed?.graph?.display?.theme === "light"
            );
          } catch {
            return false;
          }
        }),
      ),
    )
    .toBe(true);

  await page.reload();
  await expect(page.locator(".terminal-panel")).not.toHaveClass(/collapsed/);
  await expect(page.locator(".app-shell")).toHaveClass(/terminal-dock-right/);
  await expect(page.getByTestId("panel-graph-surface")).toBeVisible();
  await expect(page.getByTestId("panel-graph-surface").getByTestId("graph-mode")).toBeVisible();
  await expect(page.getByTestId("panel-graph-theme-select")).toHaveValue("light");

  await page
    .getByTestId("panel-graph-surface")
    .click();

  const shortcutHandled = await page.getByTestId("panel-graph-surface").evaluate((element) => {
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const event = new KeyboardEvent("keydown", {
      key: "w",
      code: "KeyW",
      metaKey: isMac,
      ctrlKey: !isMac,
      bubbles: true,
      cancelable: true,
    });
    element.dispatchEvent(event);
    return event.defaultPrevented;
  });
  expect(shortcutHandled).toBe(true);

  await expect(page.locator(".terminal-panel")).toHaveClass(/collapsed/);
  await expect(page.getByTestId("panel-graph-surface")).toBeHidden();
  await expect(page.locator(".document-tab.active")).toBeVisible();
});

test("closes the focused right editor pane with Cmd/Ctrl+W", async ({ page }) => {
  await page.goto("/");
  await page.getByLabel("오른쪽으로 분할").first().click();

  const panes = page.locator(".editor-split-shell.split .editor-pane");
  await expect(panes).toHaveCount(2);
  const rightSource = panes.nth(1).locator("textarea.source-editor");
  await rightSource.click();
  await expect
    .poll(() =>
      page.evaluate(() =>
        Array.from({ length: window.localStorage.length }, (_, index) =>
          window.localStorage.getItem(window.localStorage.key(index) ?? ""),
        ).some((value) => {
          if (!value) return false;
          try {
            return JSON.parse(value)?.focusedGroup === "right";
          } catch {
            return false;
          }
        }),
      ),
    )
    .toBe(true);
  await page.waitForTimeout(100);
  // Chromium reserves the physical Meta+W chord before a web page receives
  // it. Dispatch the same DOM event that the Tauri webview/native menu route
  // delivers so this regression covers Maru's active-pane behavior.
  const shortcutHandled = await rightSource.evaluate((element) => {
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const event = new KeyboardEvent("keydown", {
      key: "w",
      code: "KeyW",
      metaKey: isMac,
      ctrlKey: !isMac,
      bubbles: true,
      cancelable: true,
    });
    element.dispatchEvent(event);
    return event.defaultPrevented;
  });
  expect(shortcutHandled).toBe(true);

  await expect(page.locator(".editor-split-shell.split")).toHaveCount(0);
  await expect(page.locator(".editor-pane")).toHaveCount(1);
  await expect(page.locator(".document-tab.active")).toBeVisible();
});

test("keeps document list rows from overlapping in list mode", async ({ page }) => {
  await page.goto("/");

  const documentList = page.locator(".document-list");
  await documentList.getByRole("button", { name: "목록" }).click();
  const rows = documentList.locator(".virtual-list-row.entry");
  await expect(rows.first()).toBeVisible();
  await expect(rows.nth(1)).toBeVisible();

  const first = await rows.nth(0).boundingBox();
  const second = await rows.nth(1).boundingBox();
  const firstCard = await rows.nth(0).locator(".doc-row").boundingBox();
  const secondCard = await rows.nth(1).locator(".doc-row").boundingBox();
  expect(first).not.toBeNull();
  expect(second).not.toBeNull();
  expect(firstCard).not.toBeNull();
  expect(secondCard).not.toBeNull();
  if (!first || !second || !firstCard || !secondCard) return;

  expect(first.y + first.height).toBeLessThanOrEqual(second.y + 1);
  expect(firstCard.y + firstCard.height).toBeLessThanOrEqual(secondCard.y + 1);
});

test("keeps a long document status and type to one ellipsized line (#738)", async ({ page }) => {
  const status = "보완; 2026-12-06 사용자 결정으로 긴 상태 문장이 frontmatter에 그대로 들어간 경우 ".repeat(3);
  const type = "custom-type-".repeat(8);
  await page.addInitScript(({ status, type }) => {
    window.__MARU_E2E_INVOKE__ = {
      scan_vault: ({ vaultPath }) => [{
        path: `${vaultPath}/notes/long-status.md`,
        relPath: "notes/long-status.md",
        title: "Long status note",
        frontmatter: { type, status },
        updatedAt: "2026-12-06T09:00:00+09:00",
        wordCount: 3,
        snippet: "Long status note",
        fileKind: "markdown",
        versionCount: 0,
      }],
    };
  }, { status, type });
  await page.goto("/");

  const documentList = page.locator(".document-list");
  await documentList.getByRole("button", { name: "목록" }).click();
  const row = documentList.locator(".doc-row", { hasText: "Long status note" });
  await expect(row.locator(".status-pill")).toHaveAttribute("title", status);
  const layout = await row.evaluate((node) => {
    const pill = node.querySelector<HTMLElement>(".status-pill")!;
    const badge = node.querySelector<HTMLElement>(".type-badge")!;
    const time = node.querySelector<HTMLElement>(".doc-row-top time")!;
    const title = node.querySelector<HTMLElement>("strong")!;
    const row = node.querySelector<HTMLElement>(".doc-row-top")!.getBoundingClientRect();
    return {
      pillHeight: pill.getBoundingClientRect().height,
      pillBottom: pill.getBoundingClientRect().bottom,
      pillClipped: pill.scrollWidth > pill.clientWidth,
      pillEllipsis: getComputedStyle(pill).textOverflow,
      badgeClipped: badge.scrollWidth > badge.clientWidth,
      badgeEllipsis: getComputedStyle(badge).textOverflow,
      timeClipped: time.scrollWidth > time.clientWidth,
      timeInside: time.getBoundingClientRect().right <= row.right + 1,
      titleTop: title.getBoundingClientRect().top,
    };
  });
  expect(layout.pillHeight).toBeLessThanOrEqual(20);
  expect(layout.pillClipped).toBe(true);
  expect(layout.pillEllipsis).toBe("ellipsis");
  expect(layout.badgeClipped).toBe(true);
  expect(layout.badgeEllipsis).toBe("ellipsis");
  expect(layout.timeClipped).toBe(false);
  expect(layout.timeInside).toBe(true);
  expect(layout.pillBottom).toBeLessThanOrEqual(layout.titleTop);
});

test("places the right pane active marker on the rail edge", async ({ page }) => {
  await page.goto("/");

  const activeTab = page.locator(".right-pane-tabs button.active").first();
  await expect(activeTab).toBeVisible();
  const marker = await activeTab.evaluate((node) => {
    const style = window.getComputedStyle(node, "::before");
    return {
      left: style.left,
      right: style.right,
      width: style.width,
    };
  });

  expect(marker.right).not.toBe("auto");
  expect(marker.width).toBe("2px");
});

test("centers the empty editor placeholder", async ({ page }) => {
  await page.goto("/");

  await page.locator(".document-tab-close").first().click();
  const editor = page.locator(".editor-empty");
  const plate = editor.locator(".empty-document-plate");
  await expect(plate).toBeVisible();

  const editorBox = await editor.boundingBox();
  const plateBox = await plate.boundingBox();
  expect(editorBox).not.toBeNull();
  expect(plateBox).not.toBeNull();
  if (!editorBox || !plateBox) return;

  const editorCenter = {
    x: editorBox.x + editorBox.width / 2,
    y: editorBox.y + editorBox.height / 2,
  };
  const plateCenter = {
    x: plateBox.x + plateBox.width / 2,
    y: plateBox.y + plateBox.height / 2,
  };

  expect(Math.abs(editorCenter.x - plateCenter.x)).toBeLessThan(2);
  expect(Math.abs(editorCenter.y - plateCenter.y)).toBeLessThan(2);
});

test("keeps the settings overlay content anchored at the top", async ({ page }) => {
  await page.goto("/?window=settings&workPath=mock://maru-sample-workspace");

  const overlay = page.locator(".settings-overlay");
  const activeTab = overlay.locator(".settings-nav-item.active");
  const body = overlay.locator(".system-body");

  await expect(overlay).toBeVisible();
  await expect(activeTab).toHaveText("일반");
  await expect(body).toBeVisible();

  const overlayBox = await overlay.boundingBox();
  const bodyBox = await body.boundingBox();
  expect(overlayBox).not.toBeNull();
  expect(bodyBox).not.toBeNull();
  if (!overlayBox || !bodyBox) return;

  expect(overlayBox.y).toBeLessThan(2);
  expect(bodyBox.y).toBeLessThan(96);
});
