import { expect, test } from "@playwright/test";
import { openModeRight, workspaceButton, workspaceTab } from "./helpers/workspace";

const workspaces = [
  ["today", "오늘", ["review", "today"]],
  ["intake", "수신", ["inbox", "meetings", "comms"]],
  ["work", "업무", ["tasks", "catalog"]],
  ["documents", "문서", ["pkm", "files", "scratchpad", "drafts"]],
  ["official", "공문서", []],
  ["knowledge", "지식", ["graph", "diagram"]],
  ["hub", "앱 허브", []],
] as const;

const workspaceTabs = '[role="tab"][data-mode-id]';

test("groups every office mode under six workspace entries and a bottom App Hub", async ({ page }) => {
  await page.goto("/");
  const rail = page.locator(".activity-rail button[data-workspace-id]");
  await expect(rail).toHaveCount(workspaces.length);
  expect(await rail.evaluateAll((buttons) => buttons.map((button) => button.getAttribute("data-workspace-id"))))
    .toEqual(workspaces.map(([id]) => id));

  for (const [id, label, modes] of workspaces) {
    const button = workspaceButton(page, id);
    await expect(button).toHaveAccessibleName(label);
    await button.click();
    const tabs = page.locator(workspaceTabs);
    await expect(tabs).toHaveCount(modes.length);
    expect(await tabs.evaluateAll((items) => items.map((tab) => tab.getAttribute("data-mode-id"))))
      .toEqual(modes);
    if (modes.length) {
      await expect(workspaceTab(page, modes[0])).toHaveAttribute("aria-selected", "true");
      const strip = page.getByRole("tablist", { name: label, exact: true });
      // A workspace whose tab shares its name shows that name once.
      if (id === "today" || id === "documents") {
        await expect(strip.getByText(label, { exact: true })).toHaveCount(1);
        await expect(strip.getByRole("tab", { name: label, exact: true })).toBeVisible();
      } else {
        await expect(page.locator(".workspace-host-label")).toHaveText(label);
      }
    }
    if (id === "documents") {
      await expect(page.getByRole("tablist", { name: label, exact: true })).toHaveCSS("display", "flex");
      expect(new Set(await tabs.evaluateAll((items) => items.map((tab) => (tab as HTMLElement).offsetTop))).size)
        .toBe(1);
    }
    if (id === "official") await expect(page.locator(".studio-pane")).toBeVisible();
    if (id === "hub") await expect(page.locator(".sites-pane")).toBeVisible();
  }
  await expect(page.getByRole("button", { name: "E2E 플로우", exact: true })).toHaveCount(0);
});

test("opens a saved mode on startup and restores each workspace's last tab", async ({ page }) => {
  await page.addInitScript(() => {
    if (sessionStorage.getItem("workspace-navigation-seeded")) return;
    sessionStorage.setItem("workspace-navigation-seeded", "true");
    localStorage.setItem(
      "maru:settings:fallback:v1:mock://maru-sample-workspace",
      JSON.stringify({ ui: { activeAppMode: "files" } }),
    );
  });
  await page.goto("/");
  await expect(page.locator(".files-workbench")).toBeVisible();
  await expect(workspaceTab(page, "files")).toHaveAttribute("aria-selected", "true");

  await workspaceButton(page, "intake").click();
  await expect(workspaceTab(page, "inbox")).toHaveAttribute("aria-selected", "true");
  await workspaceTab(page, "meetings").click();
  await expect(page.locator(".meetings-pane")).toBeVisible();
  await workspaceButton(page, "documents").click();
  await expect(page.locator(".files-workbench")).toBeVisible();

  await expect.poll(() => page.evaluate(() => {
    const value = localStorage.getItem("maru:settings:fallback:v1:mock://maru-sample-workspace");
    return value ? JSON.parse(value).ui.workspaceLastUsedModes : null;
  })).toMatchObject({ documents: "files", intake: "meetings" });
  await page.reload();
  await expect(workspaceTab(page, "files")).toHaveAttribute("aria-selected", "true");
  await workspaceButton(page, "intake").click();
  await expect(workspaceTab(page, "meetings")).toHaveAttribute("aria-selected", "true");
});

test("switches tabs by keyboard and keeps mode shortcuts and right workbench routing", async ({ page }) => {
  await page.goto("/");
  await workspaceButton(page, "documents").click();
  await workspaceTab(page, "pkm").focus();
  await page.keyboard.press("ArrowRight");
  await expect(workspaceTab(page, "files")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(workspaceTab(page, "files")).toHaveAttribute("aria-selected", "true");

  await workspaceTab(page, "pkm").click();
  await openModeRight(page, "회의록");
  await expect(workspaceTab(page, "pkm")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".workbench-secondary-surface .meetings-pane")).toBeVisible();
  await expect(workspaceButton(page, "intake").locator("..")).toHaveClass(/secondary-active/);
  const marked = await page.locator(".activity-rail .activity-button").evaluateAll((buttons) => buttons
    .filter((button) => getComputedStyle(button, "::before").content === '""')
    .map((button) => button.getAttribute("data-workspace-id")));
  expect(marked).toEqual(["documents"]);

  // ControlOrMeta follows the host. Desktop Chrome can report Win32 on a Mac.
  const mod = await page.evaluate(() =>
    navigator.platform.toLowerCase().includes("mac") ? "Meta" : "Control",
  );
  await page.keyboard.press(`${mod}+Shift+m`);
  await expect(workspaceTab(page, "comms")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".workbench-primary-surface .comms-pane")).toBeVisible();
});

test("the dialog for a new workspace loads when it opens and starts empty each time", async ({ page }) => {
  await page.goto("/");
  const dialog = page.getByRole("dialog");
  const path = dialog.getByPlaceholder("/Users/.../workspace");
  const open = async (name: string, visibility: string) => {
    await page.locator(".workspace-switcher").click();
    await page.locator(".workspace-menu").getByLabel(name, { exact: true }).click();
    await expect(path).toHaveValue("");
    await expect(dialog.locator(".chip.active", { hasText: visibility })).toBeVisible();
  };

  await open("Workspace 추가", "Private");
  await path.fill("/tmp/not-saved");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await open("Public workspace 추가", "Public");
});
