import { expect, test, type Page } from "@playwright/test";
import { openMode, openModeRight, workspaceButton, workspaceTab } from "./helpers/workspace";

const settingsKey = "maru:settings:fallback:v1:mock://maru-sample-workspace";
const cacheKey = "maru:graph-layout:mock://maru-sample-workspace";
const inspector = (page: Page) => page.getByRole("region", { name: "Graph inspector" });
const controls = (page: Page) => page.getByRole("toolbar", { name: "Graph controls" });
const canvas = (page: Page) => page.getByRole("application", { name: /Graph canvas/ });

test.describe.configure({ retries: process.env.CI ? 2 : 0 });

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.addInitScript(() => {
    if (sessionStorage.getItem("graph-e2e")) return;
    localStorage.clear();
    sessionStorage.setItem("graph-e2e", "1");
  });
});

const forbidden = new WeakMap<Page, string[]>();
test.beforeEach(async ({ page }) => {
  const urls: string[] = [];
  forbidden.set(page, urls);
  page.on("request", request => {
    const url = request.url();
    if (["localhost:5500", "fonts.googleapis.com", "fonts.gstatic.com"].some(host => url.includes(host))) urls.push(url);
  });
});
test.afterEach(async ({ page }) => {
  expect(forbidden.get(page)).toEqual([]);
});

async function enterGraph(page: Page) {
  await page.goto("/");
  await openMode(page, "그래프");
  await expect(canvas(page).locator("canvas").first()).toBeVisible();
}

async function focus(page: Page, title = "Maru 용어집") {
  await page.getByTestId("graph-search-toggle").click();
  await page.getByTestId("graph-search").fill(title);
  await page.locator(".graph-host-search").getByRole("button", { name: title }).click();
  await expect(inspector(page)).toContainText(title);
}

test("offline vault and workspace show local links, report communities and no link action", async ({ page }) => {
  await page.addInitScript(key => {
    localStorage.setItem("maru:e2e:graph-overlay", "1");
    if (!localStorage.getItem(key)) localStorage.setItem(key, JSON.stringify({
      graph: { schemaVersion: 3, source: "vault", profiles: {
        vault: { types: ["decision"] }, workspace: { domains: ["projects"] },
      } },
    }));
  }, settingsKey);
  await enterGraph(page);
  for (const source of ["vault", "workspace"]) {
    await page.getByTestId("graph-source-" + source).click();
    await expect(page.getByTestId("graph-source-" + source)).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("graph-read-only")).toBeVisible();
    await expect(controls(page)).toContainText(/3 notes · [1-9]/);
    await expect(controls(page)).toContainText("Layout: worker");
    await focus(page);
    await expect(inspector(page)).toContainText("references/maru-glossary.md");
    await expect(page.getByRole("button", { name: "Propose link" })).toHaveCount(0);
    const communities = controls(page).getByRole("button", { name: "Communities" });
    if (await communities.getAttribute("aria-pressed") !== "true") await communities.click();
    await expect(page.getByRole("list", { name: "Community colours" })).toContainText("Community 1");
  }
  // Wait for the settings saver, then prove neither persisted profile was clobbered.
  await expect.poll(() => page.evaluate(key => JSON.parse(localStorage.getItem(key) ?? "{}").graph, settingsKey))
    .toMatchObject({ source: "workspace", profiles: {
      vault: { types: ["decision"] }, workspace: { domains: ["projects"] },
    } });
  await page.reload();
  await openMode(page, "그래프");
  await expect(page.getByTestId("graph-source-workspace")).toHaveAttribute("aria-pressed", "true");
});

test("host focus reveals a filtered note and updates accessible favorites, pin and warm start", async ({ page }) => {
  await enterGraph(page);
  await page.getByLabel("Search notes", { exact: true }).fill("용어집");
  await expect(controls(page)).toContainText("1 notes");
  await page.getByRole("list", { name: "Graph search results" }).getByRole("button").first().click();
  await expect(inspector(page)).toContainText("Maru 용어집");
  await focus(page, "Maru 사업 주간 점검 회의");
  await expect(page.getByLabel("Search notes", { exact: true })).toHaveValue("");
  await focus(page);
  const favorite = page.getByTestId("graph-favorite");
  await favorite.click();
  await expect(favorite).toHaveAttribute("aria-pressed", "true");
  await expect(inspector(page).locator(".vmem-graph-mark")).toContainText("★");
  const pin = controls(page).getByRole("button", { name: "Pin", exact: true });
  await pin.click();
  await expect(pin).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => page.evaluate(key => JSON.parse(localStorage.getItem(key) ?? "null"), cacheKey))
    .toMatchObject({ version: 2, pinnedIds: ["maru-glossary"], positions: { "maru-glossary": [expect.any(Number), expect.any(Number)] } });
  await page.reload();
  await openMode(page, "그래프");
  await focus(page);
  await expect(pin).toHaveAttribute("aria-pressed", "true");
  await expect(favorite).toHaveAttribute("aria-pressed", "true");
  await pin.click();
  await expect(pin).toHaveAttribute("aria-pressed", "false");
});

test("primary Graph takes focus on entry before any canvas interaction", async ({ page }) => {
  await page.goto("/");
  // openMode would click the already active tab after entering Knowledge.
  await workspaceButton(page, "knowledge").click();
  await expect(canvas(page)).toBeVisible();
  await expect.poll(() => page.evaluate(() => document.activeElement?.getAttribute("data-testid"))).toBe("graph-mode");
  await page.keyboard.press("ControlOrMeta+f");
  await expect(page.getByTestId("graph-search")).toBeFocused();
});

test("Graph owns Cmd/Ctrl+F only when focused and can refocus an open search", async ({ page }) => {
  await enterGraph(page);
  const search = page.getByTestId("graph-search");
  for (const key of ["Control+f", "Meta+f"]) {
    await canvas(page).focus();
    await page.keyboard.press(key);
    await expect(search).toBeFocused();
  }
  await page.keyboard.press("Escape");
  await expect(search).toHaveCount(0);
  await expect(page.getByTestId("graph-mode")).toBeFocused();
  await page.keyboard.press("/");
  await expect(search).toBeFocused();
  await page.keyboard.press("Escape");
  await workspaceTab(page, "graph").focus();
  await page.keyboard.press("ControlOrMeta+f");
  await expect(search).toHaveCount(0);
});

test("keyboard traversal, local view, chains, insights, filters and offline HTML export", async ({ page }) => {
  await enterGraph(page);
  await canvas(page).press("ArrowRight");
  await expect(inspector(page)).toContainText("Path");
  await canvas(page).press("l");
  await expect(controls(page).getByRole("button", { name: "Local view" })).toHaveAttribute("aria-pressed", "true");
  await canvas(page).press("Escape");
  await expect(controls(page).getByRole("button", { name: "Global view" })).toHaveAttribute("aria-pressed", "true");
  await controls(page).getByRole("button", { name: "Decision chains" }).click();
  await expect(page.getByRole("region", { name: "Decision chains" })).toBeVisible();
  await controls(page).getByRole("button", { name: "Global view" }).click();
  await page.getByRole("button", { name: "Show insights" }).click();
  await expect(page.getByRole("region", { name: "Graph insights" })).toContainText("Orphan notes");
  await page.getByRole("group", { name: "Types" }).getByRole("checkbox", { name: /meeting/ }).check();
  await expect(controls(page)).toContainText("1 notes");
  const download = page.waitForEvent("download");
  await controls(page).getByRole("button", { name: "Export filtered graph HTML" }).click();
  expect((await download).suggestedFilename()).toMatch(/[.]html$/);
});

test("unresolved links offer note creation without a file action", async ({ page }) => {
  await enterGraph(page);
  await focus(page, "Maru Project");
  await expect(inspector(page)).toContainText("Unresolved");
  await expect(inspector(page).getByRole("button", { name: "Open note" })).toHaveCount(0);
  await inspector(page).locator(".vmem-graph-host-actions button").click();
  const dialog = page.locator(".dialog-content", { hasText: "새 Maru 문서" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("textbox").first()).toHaveValue(/Maru Project/i);
});

test("double-clicking blank stage never opens a selected note", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await enterGraph(page);
  await expect(page.locator(".vmem-graph-status")).toContainText("Layout settled");
  await focus(page);
  const stage = canvas(page);
  const activeTabs = page.locator(".document-tab.active");
  const before = await activeTabs.allTextContents();
  await stage.dblclick({ position: { x: 8, y: 8 } });
  await expect(inspector(page)).toContainText("Select a note");
  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await expect(activeTabs).toHaveText(before);
});

test("an unmatched second click on blank stage cannot reuse a search selection", async ({ page }) => {
  await enterGraph(page);
  await focus(page);
  // Only the second click reached the graph. Keep it inside the blank corner.
  const point = await canvas(page).evaluate(el => {
    const { left, top } = el.getBoundingClientRect();
    return { clientX: left + 8, clientY: top + 8 };
  });
  await canvas(page).locator("canvas").last().dispatchEvent("click", { detail: 2, ...point });
  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await expect(page.locator(".document-tab.active", { hasText: "Maru 용어집" })).toHaveCount(0);
});

test("double-click leaves the centered node in Graph until explicitly opened", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await enterGraph(page);
  await expect(page.locator(".vmem-graph-status")).toContainText("Layout settled");
  await focus(page);
  await canvas(page).press("Escape");
  await expect(inspector(page)).toContainText("Select a note");
  await canvas(page).hover();
  await canvas(page).dblclick();
  await expect(inspector(page)).toContainText("Maru 용어집");
  await expect(page.getByTestId("graph-mode")).toBeVisible();
  await inspector(page).getByRole("button", { name: "Open note" }).click();
  await expect(page.locator(".document-tab.active")).toContainText("Maru 용어집");
});

test("Enter opens the primary selection and Neighborhood targets the same note", async ({ page }) => {
  await enterGraph(page);
  await focus(page);
  await canvas(page).press("Enter");
  await expect(page.getByTestId("graph-mode")).toHaveCount(0);
  await expect(page.locator(".document-tab.active")).toContainText("Maru 용어집");
  await openMode(page, "다이어그램");
  await expect(workspaceTab(page, "diagram")).toHaveAttribute("aria-selected", "true");
  await openMode(page, "문서");
  const showOutline = page.getByRole("button", { name: "오른쪽 패널 보이기" });
  if (await showOutline.count()) await showOutline.click();
  await page.getByRole("tab", { name: "개요", exact: true }).click();
  await page.getByRole("button", { name: "그래프에서 보기" }).click();
  await expect(page.getByTestId("graph-focus-bar")).toContainText("Maru 용어집");
  await expect(inspector(page)).toContainText("references/maru-glossary.md");
  await page.evaluate(() => localStorage.setItem("maru:e2e:graph-overlay", "1"));
  await page.getByRole("button", { name: "그래프 새로고침" }).click();
  await expect(controls(page).getByRole("button", { name: "Communities", exact: true })).toBeVisible();
  await expect(inspector(page)).toContainText("references/maru-glossary.md");
  await canvas(page).press("Escape");
  await expect(page.getByTestId("graph-focus-bar")).toHaveCount(0);
  await workspaceButton(page, "today").click();
  await workspaceButton(page, "knowledge").click();
  await expect(workspaceTab(page, "graph")).toHaveAttribute("aria-selected", "true");
});

for (const placement of ["split", "bottom", "right"]) {
  test("opens in the left editor while retaining Graph in " + placement, async ({ page }) => {
    await page.goto("/");
    await openMode(page, "문서");
    if (placement === "split") await openModeRight(page, "그래프");
    else {
      await page.getByLabel("패널에서 그래프 열기").click();
      if (placement === "right") {
        await page.locator(".topbar-command-action").click();
        await page.locator(".cmdk-input input").fill("패널을 오른쪽에 배치");
        await page.locator(".cmdk-item", { hasText: "패널을 오른쪽에 배치" }).click();
      }
      await expect(page.locator(".app-shell")).toHaveClass(new RegExp("terminal-dock-" + placement));
    }
    await page.getByTestId("graph-source-workspace").click();
    await expect(canvas(page).locator("canvas").first()).toBeVisible();
    await focus(page);
    await inspector(page).getByRole("button", { name: "Open note" }).click();
    await expect(page.locator(".editor-pane .document-tab.active")).toContainText("Maru 용어집");
    await expect(canvas(page)).toBeVisible();
  });
}

test("a registered vault previews, re-previews stale changes and only applies the fresh confirmation", async ({ page }) => {
  await page.addInitScript(() => {
    const calls: unknown[] = [];
    window.__MARU_E2E_INVOKE__ = {
      vmem_graph_snapshot: ({ request }) => {
        const linked = calls.length === 3;
        const common = {
          schema: 1, revision: linked ? "v2" : "v1", vault: "sample", offset: 0,
          totals: { nodes: 2, edges: linked ? 1 : 0, placeholders: 0, placeholdersOmitted: 0 },
        };
        if ((request as { page?: string }).page === "edges") return {
          ...common, kind: "edges", count: 1, next: null,
          columns: { source: [0], target: [1], relations: ["supports"], relation: [0],
            field: ["supports"], rel: [null], confidence_tag: "EXTRACTED" },
        };
        return {
          ...common, kind: "nodes", count: 2, next: linked ? "edges" : null,
          columns: {
            id: ["glossary", "meeting"], label: ["Maru 용어집", "Meeting"], type: ["reference", "meeting"],
            source_file: ["references/maru-glossary.md", "maru-weekly-meeting.md"],
            domain: [null, null], community: [null, null], updated: [null, null], date: [null, null],
            placeholder: [false, false],
          },
        };
      },
      vmem_graph_link: ({ request }) => {
        calls.push(request);
        sessionStorage.setItem("graph-links", JSON.stringify(calls));
        if (calls.length === 3) return { ok: true, applied: true };
        return { ok: true, needsConfirm: true, stale: calls.length === 2, fingerprint: "p" + calls.length,
          verb: "link", changes: [{ op: "link", target: "maru-weekly-meeting.md" }] };
      },
    };
  });
  await enterGraph(page);
  await expect(page.getByTestId("graph-read-only")).toHaveCount(0);
  await focus(page);
  await inspector(page).getByLabel("Link to", { exact: true }).selectOption("meeting");
  await inspector(page).getByLabel("Relation", { exact: true }).selectOption("supports");
  await inspector(page).getByLabel("Both directions").uncheck();
  await inspector(page).getByRole("button", { name: "Propose link" }).click();
  const confirm = page.getByRole("button", { name: "Confirm", exact: true });
  await expect(page.getByText(/maru-glossary.md → maru-weekly-meeting.md/)).toBeVisible();
  await confirm.click();
  await expect(page.getByText(/preview changed/)).toBeVisible();
  await confirm.click();
  await expect(page.getByText("Done", { exact: true })).toBeVisible();
  await expect(controls(page)).toContainText("2 notes · 1 links");
  await expect(inspector(page)).toContainText("references/maru-glossary.md");
  const link = { vault: "mock://maru-sample-workspace", action: "link", from: "references/maru-glossary.md",
    to: "maru-weekly-meeting.md", relation: "supports", bidirectional: false };
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("graph-links")!))).toEqual([
    link, { ...link, confirmed: true, fingerprint: "p1" }, { ...link, confirmed: true, fingerprint: "p2" },
  ]);
});

test("dense vault (1,200 nodes) reaches first meaningful render within budget", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("maru:e2e:graph-dense", "1"));
  await page.goto("/");
  const startedAt = Date.now();
  await openMode(page, "그래프");
  await expect(controls(page)).toContainText("1200 notes");
  await expect(canvas(page).locator("canvas").first()).toBeVisible();
  await expect(controls(page).getByRole("button", { name: "Export filtered graph HTML" })).toBeEnabled();
  expect(Date.now() - startedAt).toBeLessThan(5000);
});
