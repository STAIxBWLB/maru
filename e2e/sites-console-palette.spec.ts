import { expect, test, type Page } from "@playwright/test";
import { openMode } from "./helpers/workspace";

const origin = "http://127.0.0.1:8790";
const resident = { kind: "resident-loopback", origin, healthPath: "/healthz", fallbackPreset: "acon-local" };
const registry = {
  version: 2,
  sites: [
    { id: "console", label: "Local Console", pinned: true,
      connection: { ...resident, route: "/?ticket=demo#/local/space" } },
    { id: "custom", label: "Custom Console", providerKey: "family:acon",
      connection: { kind: "static-url", url: "https://console.example/?palette=system#/custom" } },
    { id: "other", label: "Local Board",
      connection: { ...resident, fallbackPreset: null, route: "/?ticket=demo#/local/space" } },
    { id: "docs", label: "Documentation",
      connection: { kind: "static-url", url: "https://docs.example/?tab=start#/guide" } },
    { id: "managed", label: "Managed Board", url: "http://127.0.0.1",
      connection: { kind: "managed-launcher", preset: "ahub-all", route: "/#/board" } },
  ],
};

// Boot the browser workspace first. Only stub IPC at the native boundary so
// the real buttons, request queue, Sites pane and siteView adapter all run.
async function captureSites(page: Page) {
  await page.addInitScript(() => localStorage.setItem("maru:locale:v1", "ko"));
  await page.route(/https?:\/\/(127\.0\.0\.1:8790|[a-z]+\.example)\//, (route) => route.abort());
  await page.goto("/");
  await openMode(page, "문서");
  await expect(page.locator(".app-workbench .document-list")).toBeVisible();
  const opens: Record<string, unknown>[] = [];
  const saves: unknown[] = [];
  await page.exposeFunction("siteInvoke", (command: string, args: Record<string, unknown> = {}) => {
    switch (command) {
      case "read_sites": return registry;
      case "save_sites": saves.push(args.value); break;
      case "site_view_open": opens.push(args); break;
      case "site_view_take_opened_urls": return [];
      case "family_tools_status": return args.residentOnly ? "online" : [{
        id: "acon", package: "@staix/agent-console", state: "installed", ownership: "agent-suite",
        canLaunch: true, commands: [], detail: [],
      }];
      case "browser_passkey_status": return { supported: false, authorization: "unsupported" };
      default:
        if (!command.startsWith("site_view_") && !command.startsWith("plugin:event|")) {
          throw new Error(`Native command unavailable in browser: ${command}`);
        }
    }
    return null;
  });
  await page.evaluate(() => {
    let callbackId = 0;
    Object.assign(window, {
      __TAURI_INTERNALS__: {
        invoke: Reflect.get(window, "siteInvoke"),
        transformCallback: () => ++callbackId,
      },
      __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => undefined },
    });
  });
  return { opens, saves };
}

test("Sites selection and sidebar new tab preserve the console query and panel", async ({ page }) => {
  const { opens, saves } = await captureSites(page);
  await openMode(page, "사이트");
  const entry = page.locator(".sites-item-primary", { hasText: "Local Console" });
  const route = "/?ticket=demo&palette=maru#/local/space";
  const expected = { url: origin + route, connection: { ...resident, route } };
  await entry.click();
  await expect.poll(() => opens).toMatchObject([expected]);
  await entry.click({ button: "right" });
  await page.getByRole("menuitem", { name: "새 탭에서 열기" }).click();
  await expect.poll(() => opens).toMatchObject([expected, expected]);
  expect(opens[1].tabId).not.toBe(opens[0].tabId);
  expect(saves).toEqual([]);
});

test("a pinned console opened from the command palette keeps its configured route", async ({ page }) => {
  const { opens, saves } = await captureSites(page);
  await page.locator(".topbar-command-action").click();
  await page.locator(".cmdk-input input").fill("Local Console");
  await page.locator(".cmdk-item", { hasText: "Local Console" }).click();
  const route = "/?ticket=demo&palette=maru#/local/space";
  await expect.poll(() => opens).toMatchObject([{ url: origin + route, connection: { ...resident, route } }]);
  expect(saves).toEqual([]);
});

test("Family tools launch requests the console palette on the inbox route", async ({ page }) => {
  const { opens, saves } = await captureSites(page);
  await page.locator(".activity-rail").getByRole("button", { name: "설정", exact: true }).click();
  await page.getByRole("tab", { name: "패밀리 도구" }).click();
  await page.getByRole("combobox", { name: "도구", exact: true }).selectOption("acon");
  await page.getByRole("button", { name: "Agent Console 열기" }).click();
  const route = "/?palette=maru#/local/inbox";
  await expect.poll(() => opens).toMatchObject([{ url: origin + route, connection: { ...resident, route } }]);
  expect(saves).toEqual([]);
});

test("an explicit palette and unrelated resident, static and managed sites are unchanged", async ({ page }) => {
  const { opens, saves } = await captureSites(page);
  await openMode(page, "사이트");
  const entry = (label: string) => page.locator(".sites-item-primary", { hasText: label });
  await entry("Custom Console").click();
  await expect.poll(() => opens).toMatchObject([{ url: "https://console.example/?palette=system#/custom" }]);
  expect(saves).toEqual([]);
  await entry("Local Board").click();
  await expect.poll(() => opens[1]).toMatchObject({
    url: origin + "/?ticket=demo#/local/space",
    connection: { ...resident, fallbackPreset: null, route: "/?ticket=demo#/local/space" },
  });
  await entry("Documentation").click();
  await expect.poll(() => opens[2]).toMatchObject({ url: "https://docs.example/?tab=start#/guide" });
  expect(opens[2]).not.toHaveProperty("connection");
  await entry("Managed Board").click();
  await expect.poll(() => opens[3]).toMatchObject({
    url: "http://127.0.0.1",
    connection: { kind: "managed-launcher", preset: "ahub-all", route: "/#/board" },
  });
});
