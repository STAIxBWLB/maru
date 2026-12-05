import { openMode } from "./helpers/workspace";
import { expect, test } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (window.sessionStorage.getItem("maru:e2e:storage-cleared") === "true") return;
    window.localStorage.clear();
    window.sessionStorage.setItem("maru:e2e:storage-cleared", "true");
  });
});

test("opens the Messages per-source processing dashboard", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "메시지");

  const pane = page.locator(".comms-pane");
  await expect(pane).toBeVisible();

  // Source selector + one overview card per configured source (gws/mso/telegram/kakao).
  await expect(pane.locator(".comms-source-selector")).toBeVisible();
  await expect(pane.locator(".comms-source-grid .source-card")).toHaveCount(4);

  // Non-Tauri mock => no run state, so each source reports "never processed".
  await expect(pane.getByText("아직 처리한 적 없음").first()).toBeVisible();

  // Drill into a single source → detail view with the processing-results browser.
  await pane.locator(".source-card-open").first().click();
  await expect(pane.locator(".comms-source-detail")).toBeVisible();
  await expect(pane.locator(".comms-results")).toBeVisible();
});

test.describe("Gmail run history", () => {
  test.use({ locale: "en-US", timezoneId: "UTC" });

  for (const { name, mailDigestAt, showsDigest } of [
    { name: "newer mail digest", mailDigestAt: "2026-12-05T12:00:00Z", showsDigest: true },
    { name: "legacy Gmail cursor alone", mailDigestAt: null, showsDigest: false },
    { name: "Gmail cursor newer across offsets", mailDigestAt: "2026-07-18T13:00:00+02:00", showsDigest: false },
  ]) {
    test(`shows the ${name} in the Gmail overview and detail`, async ({ page }) => {
      await page.addInitScript((mailDigestAt) => {
        const gmail = {
          channel: "gws", provider: "gmail", lastRunAt: "2026-07-18T12:00:00Z",
          lastRunKind: "incremental", itemsFetched: 10, itemsNew: 2, digest: null,
        };
        const mailDigest = {
          channel: "mail-digest", provider: "multi", lastRunAt: mailDigestAt,
          lastRunKind: "digest", itemsFetched: 42, itemsNew: 9,
          digest: { itemsTotal: 9, itemsHigh: 3, itemsMed: 4, itemsLow: 2 },
        };
        window.__MARU_E2E_INVOKE__ = {
          read_inbox_source_runs: () => mailDigestAt ? [mailDigest, gmail] : [gmail],
        };
      }, mailDigestAt);

      await page.goto("/");
      await openMode(page, "메시지");

      const pane = page.locator(".comms-pane");
      const gmail = pane.locator(".comms-source-grid .source-card").filter({ hasText: "Gmail" });
      const date = showsDigest ? "12/05" : "07/18";
      const label = showsDigest ? "메일 다이제스트" : "Gmail 증분 동기화";
      await expect(gmail.locator(".source-card-meta")).toContainText(date);
      await expect(gmail.locator(".source-card-meta")).toContainText(label);
      await expect(gmail).toContainText(showsDigest ? "수집 42건" : "수집 10건");
      await expect(gmail).toContainText(showsDigest ? "신규 9건" : "신규 2건");
      if (showsDigest) {
        await expect(gmail).toContainText("전체 9 · 높음 3 · 보통 4 · 낮음 2");
        await expect(gmail).not.toContainText("07/18");
      }

      await gmail.locator(".source-card-open").click();
      const detail = pane.locator(".comms-source-detail .source-card");
      await expect(detail.locator(".source-card-meta")).toContainText(date);
      await expect(detail.locator(".source-card-meta")).toContainText(label);
    });
  }
});

test("shows the kakao relay panel and auth badge against browser mocks", async ({ page }) => {
  await page.goto("/");

  await openMode(page, "메시지");

  const pane = page.locator(".comms-pane");
  await expect(pane).toBeVisible();

  // Drill into the kakao source via the selector.
  await pane
    .locator(".comms-source-selector")
    .getByRole("button", { name: /카카오톡/ })
    .click();
  await expect(pane.locator(".comms-source-detail")).toBeVisible();

  // The auth badge now renders for kakao too (mock relay reports running).
  await expect(pane.locator(".source-controls .auth-status-badge")).toBeVisible();

  // The relay panel renders the mock room + captured messages, read-only viewer.
  const panel = pane.locator(".kakao-relay-panel");
  await expect(panel).toBeVisible();
  await expect(panel.locator("select").first()).toBeVisible();
  await expect(panel.locator(".kakao-relay-message")).toHaveCount(2);
  await expect(panel.getByText("이번 주 일정 공유드립니다.")).toBeVisible();

  // The composer is available because the mock room is send-allowed.
  await expect(
    panel.getByRole("button", { name: "보내기", exact: true }),
  ).toBeVisible();
});

test("filters processed results on the backend and refreshes without clearing the list", async ({
  page,
}) => {
  await page.addInitScript(() => {
    const calls: Array<{ command: string; args: Record<string, unknown> }> = [];
    let releaseInitialSnapshot: (() => void) | null = null;
    let initialSnapshotResolved = false;
    const initialSnapshotGate = new Promise<void>((resolve) => {
      releaseInitialSnapshot = resolve;
    });
    const items = [
      {
        id: "gws-budget",
        status: "done",
        channel: "gws",
        provider: "gws",
        kind: "message",
        receivedAt: "2026-07-24T09:00:00+09:00",
        itemDir: "/mock/inbox/items/done/gws-budget",
        manifestPath: "/mock/inbox/items/done/gws-budget/manifest.yaml",
        summaryPath: "/mock/inbox/items/done/gws-budget/summary.md",
        routePath: null,
        extractedPath: null,
        title: "Budget approval",
        description: null,
        project: "Shared University",
        classification: "action",
        routeStatus: "routed",
        summaryPreview: "Review the shared budget.",
        rawFileCount: 1,
        updatedAt: "2026-07-24T09:01:00+09:00",
        error: null,
      },
      {
        id: "mso-contract",
        status: "done",
        channel: "mso",
        provider: "mso",
        kind: "message",
        receivedAt: "2026-07-24T08:00:00+09:00",
        itemDir: "/mock/inbox/items/done/mso-contract",
        manifestPath: "/mock/inbox/items/done/mso-contract/manifest.yaml",
        summaryPath: "/mock/inbox/items/done/mso-contract/summary.md",
        routePath: null,
        extractedPath: null,
        title: "Contract review",
        description: null,
        project: "Research",
        classification: "action",
        routeStatus: "routed",
        summaryPreview: "Review the contract.",
        rawFileCount: 1,
        updatedAt: "2026-07-24T08:01:00+09:00",
        error: null,
      },
    ];
    const handlers: Record<string, (args: Record<string, unknown>) => unknown> = {
      scan_inbox_processed_snapshot: async (args) => {
        calls.push({ command: "scan_inbox_processed_snapshot", args });
        const channel = typeof args.channel === "string" ? args.channel : null;
        const query = typeof args.query === "string" ? args.query.toLowerCase() : "";
        if (!channel) {
          await initialSnapshotGate;
          initialSnapshotResolved = true;
        }
        return {
          items: items.filter(
            (item) =>
              (!channel || item.channel === channel) &&
              (!query ||
                item.title.toLowerCase().includes(query) ||
                item.summaryPreview.toLowerCase().includes(query)),
          ),
          counts: channel
            ? { gws: 1, mso: 1, telegram: 0, kakao: 0 }
            : { gws: 99, mso: 99, telegram: 0, kakao: 0 },
        };
      },
      read_inbox_source_runs: (args) => {
        calls.push({ command: "read_inbox_source_runs", args });
        return [];
      },
    };
    (
      window as unknown as {
        __MARU_E2E_INVOKE__: typeof handlers;
        __MARU_COMMS_CALLS__: typeof calls;
        __MARU_RELEASE_INITIAL_SNAPSHOT__: () => void;
        __MARU_INITIAL_SNAPSHOT_RESOLVED__: () => boolean;
      }
    ).__MARU_E2E_INVOKE__ = handlers;
    (
      window as unknown as {
        __MARU_COMMS_CALLS__: typeof calls;
      }
    ).__MARU_COMMS_CALLS__ = calls;
    (
      window as unknown as {
        __MARU_RELEASE_INITIAL_SNAPSHOT__: () => void;
      }
    ).__MARU_RELEASE_INITIAL_SNAPSHOT__ = () => releaseInitialSnapshot?.();
    (
      window as unknown as {
        __MARU_INITIAL_SNAPSHOT_RESOLVED__: () => boolean;
      }
    ).__MARU_INITIAL_SNAPSHOT_RESOLVED__ = () => initialSnapshotResolved;
  });
  await page.goto("/");
  await openMode(page, "메시지");

  const pane = page.locator(".comms-pane");
  const gmailFilter = pane
    .locator(".comms-source-selector")
    .getByRole("button", { name: /Gmail/ });
  await gmailFilter.click();
  await expect(pane.locator(".processed-row", { hasText: "Budget approval" })).toBeVisible();
  await expect(pane.locator(".processed-row", { hasText: "Contract review" })).toHaveCount(0);
  await expect(gmailFilter.locator(".count")).toHaveText("1");
  await page.evaluate(() => {
    (
      window as unknown as {
        __MARU_RELEASE_INITIAL_SNAPSHOT__?: () => void;
      }
    ).__MARU_RELEASE_INITIAL_SNAPSHOT__?.();
  });
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __MARU_INITIAL_SNAPSHOT_RESOLVED__?: () => boolean;
            }
          ).__MARU_INITIAL_SNAPSHOT_RESOLVED__?.() ?? false,
      ),
    )
    .toBe(true);
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        window.requestAnimationFrame(() => window.requestAnimationFrame(() => resolve()));
      }),
  );
  await expect(pane.locator(".processed-row", { hasText: "Contract review" })).toHaveCount(0);
  await expect(gmailFilter.locator(".count")).toHaveText("1");
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __MARU_COMMS_CALLS__?: Array<{
                command: string;
                args: Record<string, unknown>;
              }>;
            }
          ).__MARU_COMMS_CALLS__?.some(
            (call) =>
              call.command === "scan_inbox_processed_snapshot" &&
              call.args.channel === "gws",
          ) ?? false,
      ),
    )
    .toBe(true);

  await pane.getByPlaceholder("처리된 항목 검색").fill("Budget");
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __MARU_COMMS_CALLS__?: Array<{
                command: string;
                args: Record<string, unknown>;
              }>;
            }
          ).__MARU_COMMS_CALLS__?.some(
            (call) =>
              call.command === "scan_inbox_processed_snapshot" &&
              call.args.channel === "gws" &&
              call.args.query === "Budget",
          ) ?? false,
      ),
    )
    .toBe(true);

  await pane.getByRole("button", { name: "처리된 항목 새로고침" }).click();
  await expect(pane.locator(".processed-row", { hasText: "Budget approval" })).toBeVisible();
  const calls = await page.evaluate(
    () =>
      (
        window as unknown as {
          __MARU_COMMS_CALLS__?: Array<{
            command: string;
            args: Record<string, unknown>;
          }>;
        }
      ).__MARU_COMMS_CALLS__ ?? [],
  );
  expect(calls.map((call) => call.command)).not.toContain(
    "count_inbox_processed_by_channel",
  );
  expect(
    calls.filter(
      (call) =>
        call.command === "scan_inbox_processed_snapshot" &&
        call.args.channel === null,
    ),
  ).toHaveLength(1);
});

test("opens the kakao relay console in the browser with the resolved theme", async ({ page }) => {
  await page.addInitScript(() => {
    (window as unknown as { __relayOpens: Array<{ url: string; target?: string; features?: string }> }).__relayOpens = [];
    window.open = (url, target, features) => {
      (window as unknown as { __relayOpens: Array<{ url: string; target?: string; features?: string }> }).__relayOpens.push({ url: String(url), target, features });
      return null;
    };
  });
  await page.goto("/");
  await openMode(page, "메시지");
  const pane = page.locator(".comms-pane");
  await pane.locator(".comms-source-selector").getByRole("button", { name: /카카오톡/ }).click();
  const console_ = pane.locator(".kakao-relay-console");
  await expect(console_).toBeVisible();
  await expect(console_.locator(".kakao-relay-console-url")).toHaveText("http://127.0.0.1:8787");
  await expect(console_.locator("iframe")).toHaveCount(0);
  const readOpens = () => page.evaluate(() =>
    (window as unknown as { __relayOpens: Array<{ url: string; target?: string; features?: string }> }).__relayOpens,
  );
  expect(await readOpens()).toEqual([]);
  await console_.getByRole("button", { name: "브라우저에서 열기" }).click();
  const opens = await readOpens();
  expect(opens).toHaveLength(1);
  expect(opens[0].url).toMatch(/^http:\/\/127\.0\.0\.1:8787\/\?theme=(light|dark)$/);
  expect(opens[0].target).toBe("_blank");
  expect(opens[0].features).toBe("noopener,noreferrer");
  await expect(console_.locator("iframe")).toHaveCount(0);
});

test("shows browser handoff failures without embedding the relay", async ({ page }) => {
  await page.addInitScript(() => {
    window.open = () => { throw new Error("browser unavailable"); };
  });
  await page.goto("/");
  await openMode(page, "메시지");
  const pane = page.locator(".comms-pane");
  await pane.locator(".comms-source-selector").getByRole("button", { name: /카카오톡/ }).click();
  const console_ = pane.locator(".kakao-relay-console");
  await console_.getByRole("button", { name: "브라우저에서 열기" }).click();
  await expect(console_.getByRole("alert")).toContainText("browser unavailable");
  await expect(console_.getByRole("alert")).toContainText("다시 시도하세요");
  await expect(console_.locator("iframe")).toHaveCount(0);
  await expect(console_.getByRole("button", { name: "브라우저에서 열기" })).toBeEnabled();
});

test("both Intake gears open one settings tab at their respective sections", async ({ page }) => {
  await page.goto("/");
  await openMode(page, "메시지");
  await page.getByRole("button", { name: "메시지 설정", exact: true }).first().click();

  const settings = page.getByRole("dialog", { name: "시스템" });
  await expect(settings.getByRole("tab", { name: "수신 채널", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(settings.getByRole("tab", { name: "메시지", exact: true })).toHaveCount(0);
  await expect(settings.getByRole("heading", { name: "Gmail / Google Workspace" })).toBeInViewport();

  await page.keyboard.press("Escape");
  await openMode(page, "인박스");
  await page.getByRole("button", { name: "인박스 설정", exact: true }).click();
  await expect(settings.getByRole("tab", { name: "수신 채널", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(settings.getByRole("heading", { name: "개요", exact: true })).toBeInViewport();
});

test("the legacy comms settings deep link lands at Gmail", async ({ page }) => {
  await page.goto("/?window=settings&tab=comms");
  const settings = page.getByRole("dialog", { name: "시스템" });
  await expect(settings.getByRole("tab", { name: "수신 채널", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(settings.getByRole("heading", { name: "Gmail / Google Workspace" })).toBeInViewport();
});
