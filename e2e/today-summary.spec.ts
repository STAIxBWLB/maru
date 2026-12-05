import { expect, test } from "@playwright/test";
import { buildTodaySeed, FIXTURE_DAY, FIXTURE_WORK_PATH, installTodayMocks, readTodayCalls } from "./helpers/todayFixtures";
import { openMode } from "./helpers/workspace";

test.use({ timezoneId: "Asia/Seoul" });

const boot = { markerDay: FIXTURE_DAY, persistedMode: "today" } as const;

function task(fileName: string, title: string, due: string | null, bucket = "active") {
  const relPath = `tasks/${bucket}/${fileName}.md`;
  return {
    path: `${FIXTURE_WORK_PATH}/${relPath}`,
    relPath,
    fileName: `${fileName}.md`,
    bucket,
    sizeBytes: 320,
    updatedAt: "2026-07-20T18:00:00+09:00",
    frontmatter: { title, due, status: bucket, priority: "medium" },
  };
}

test("opens the matching Tasks list filter for Today attention counts", async ({ page }) => {
  const seeds = [
    { label: "오늘 마감", filterLabel: "오늘", row: task("today", "오늘 마감 보고서", FIXTURE_DAY) },
    { label: "기한 초과", filterLabel: "기한 초과", row: task("late", "기한 지난 회신", "2026-07-18") },
    { label: "대기(백로그)", filterLabel: "Backlog", row: task("waiting", "대기 중 초안", null, "backlog") },
  ];
  await installTodayMocks(page, buildTodaySeed({ ...boot, taskRows: seeds.map(({ row }) => row) }));
  await page.goto("/");
  const summary = page.locator(".today-main > .today-summary");
  for (const { label, filterLabel, row } of seeds) {
    const chip = summary.getByRole("button", { name: `${label} 1`, exact: true });
    await chip.click();
    const tasks = page.locator(".tasks-pane");
    await expect(tasks.locator(".tasks-filter.active").first()).toContainText(filterLabel);
    await expect(tasks.locator(".tasks-list").getByText(row.frontmatter.title)).toBeVisible();
    for (const other of seeds.filter((seed) => seed.row !== row)) {
      await expect(tasks.locator(".tasks-list").getByText(other.row.frontmatter.title)).toHaveCount(0);
    }
    await openMode(page, "오늘");
  }
});

test("shows catalog counts in a narrow pane and opens the selected signal list", async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 760 });
  await installTodayMocks(page, buildTodaySeed(boot));
  await page.goto("/");
  const summary = page.locator(".today-summary");
  await expect(summary.getByRole("button", { name: "마감 임박 2" })).toBeVisible();
  await expect(summary.getByRole("button", { name: "결재 진행 중 1" })).toBeVisible();
  await expect(summary.getByRole("button", { name: "미연결 증빙 1" })).toBeVisible();
  expect(await summary.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);

  await summary.getByRole("button", { name: "마감 임박 2" }).click();
  const catalog = page.locator(".catalog-pane");
  await expect(catalog.getByRole("heading", { name: "마감 임박" })).toBeVisible();
  await expect(catalog.getByText("RISE 사업 중간보고서")).toBeVisible();
  await expect(catalog.getByText("KOICA 사업계획서")).toBeVisible();
  await expect(catalog.getByText("여름학기 예산 결재")).toHaveCount(0);
  await catalog.getByRole("button", { name: "프로젝트", exact: true }).click();
  await expect(page.locator(".projects-pane")).toBeVisible();
});

test("shows recent documents and opens one in the editor", async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem("maru:recent:v1", JSON.stringify([
      "mock://maru-sample-workspace/maru-weekly-meeting.md",
      "mock://maru-sample-workspace/references/maru-glossary.md",
    ]));
  });
  await installTodayMocks(page, buildTodaySeed(boot));
  await page.goto("/");
  const recents = page.locator(".today-summary-recents");
  await expect(recents.getByRole("button")).toHaveCount(2);
  await recents.getByRole("button", { name: "Maru 용어집" }).click();
  await expect(page.locator(".document-tab-title", { hasText: "Maru 용어집" })).toBeVisible();
});

test("a catalog failure leaves task attention available and Retry rescans the catalog", async ({ page }) => {
  await installTodayMocks(page, buildTodaySeed({ ...boot, catalogScanFailUntilRecovery: true }));
  await page.goto("/");
  const summary = page.locator(".today-summary");
  await expect(summary.getByRole("status")).toContainText("mock catalog scan failure");
  await expect(summary.getByRole("button", { name: /^오늘 마감 / })).toBeVisible();
  await page.evaluate(() => (
    window as unknown as { __MARU_TODAY_MOCK__: { recoverCatalogScan: () => void } }
  ).__MARU_TODAY_MOCK__.recoverCatalogScan());
  await summary.getByRole("button", { name: "다시 시도" }).click();
  await expect(summary.getByRole("button", { name: "마감 임박 2" })).toBeVisible();
  await expect(summary.getByRole("status")).toHaveCount(0);
  const scans = (await readTodayCalls(page)).filter((call) => call.command === "catalog_scan");
  expect(scans.at(-1)?.args.req).toMatchObject({ force_refresh: true });
});
