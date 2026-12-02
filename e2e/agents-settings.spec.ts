import { expect, test } from "@playwright/test";
import type {} from "../src/lib/e2eInvoke";

const SETTINGS_URL = "/?window=settings&workPath=mock%3A%2F%2Fmaru-sample-workspace&tab=ai";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (window.sessionStorage.getItem("maru:e2e:storage-cleared") === "true") return;
    window.localStorage.clear();
    window.sessionStorage.setItem("maru:e2e:storage-cleared", "true");
  });
});

test("deep link selects Office AI and shows the four runtime account tabs", async ({
  page,
}) => {
  await page.goto(SETTINGS_URL);

  await expect(page.getByRole("tab", { name: "업무 AI 및 자동화" })).toHaveAttribute(
    "aria-selected",
    "true",
  );

  const subtabs = page.locator(".agents-subtabs");
  await expect(subtabs).toBeVisible();
  await expect(subtabs.getByRole("tab")).toHaveCount(4);
  await expect(subtabs.getByRole("tab", { name: "Claude Code" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(subtabs.getByRole("tab", { name: "Codex" })).toBeVisible();
  await expect(subtabs.getByRole("tab", { name: "Kimi" })).toBeVisible();
  await expect(subtabs.getByRole("tab", { name: "Kiro" })).toBeVisible();
});

test("Office AI keeps automation controls available beside runtime settings", async ({ page }) => {
  await page.goto(SETTINGS_URL);

  await expect(page.getByText("업무 자동화", { exact: true })).toBeVisible();
  const automations = page.locator(".office-ai-automation");
  await expect(automations).toHaveCount(11);
  await expect(automations.first().getByRole("switch")).toBeVisible();
  await expect(automations.filter({ hasText: "Git 자동 동기화" }).getByRole("switch"))
    .toHaveAttribute("aria-checked", "false");
  await expect(automations.filter({ hasText: "지식 그래프 정합성 점검" }).getByRole("button", { name: "일정 추가" }))
    .toBeVisible();
});

test("claude sub-tab shows the connected badge and account details from the mock", async ({
  page,
}) => {
  await page.goto(SETTINGS_URL);

  const authSection = page.locator(".settings-section", { hasText: "인증" }).first();
  await expect(authSection.locator(".agents-badge.connected")).toHaveText("연결됨");

  const accountTable = authSection.locator(".agents-account-table");
  await expect(accountTable).toContainText("버전");
  await expect(accountTable).toContainText("2.1.220");
  await expect(accountTable).toContainText("Anthropic");
  await expect(accountTable).toContainText("jeju.ai");
  await expect(accountTable).toContainText("hello@jeju.ai");

  await expect(
    page.getByRole("button", { name: "claude auth login 실행" }),
  ).toBeVisible();

  const usageSection = page.locator(".settings-section", { hasText: "사용량" }).first();
  await expect(usageSection).toContainText("19% 사용");
  await expect(usageSection).toContainText("89% 사용");
});

test("kiro sub-tab shows the unauthenticated state", async ({ page }) => {
  await page.goto(SETTINGS_URL);

  await page.locator(".agents-subtabs").getByRole("tab", { name: "Kiro" }).click();

  const authSection = page.locator(".settings-section", { hasText: "인증" }).first();
  await expect(authSection.locator(".agents-badge")).toHaveText("연결 안 됨");
  await expect(authSection.locator(".agents-badge.connected")).toHaveCount(0);
  await expect(authSection).toContainText("Not logged in.");

  const usageSection = page.locator(".settings-section", { hasText: "사용량" }).first();
  await expect(usageSection).toContainText("이 에이전트는 사용량 조회를 지원하지 않습니다.");
});

test("launch command override persists across reload via the settings fallback", async ({
  page,
}) => {
  await page.goto(SETTINGS_URL);

  const overrideField = page.locator("label.field", { hasText: "명령 재정의" });
  const overrideInput = overrideField.locator("input");
  await expect(overrideInput).toBeVisible();
  await expect(page.locator("label.field", { hasText: "추가 인자" })).toBeVisible();

  await overrideInput.fill("/opt/claude/bin/claude");
  await overrideInput.blur();

  await expect
    .poll(() =>
      page.evaluate(() => {
        const raw = window.localStorage.getItem(
          "maru:settings:fallback:v1:mock://maru-sample-workspace",
        );
        if (!raw) return null;
        const settings = JSON.parse(raw) as {
          ai?: { commandOverrides?: Record<string, string | null> };
          terminal?: {
            launchers?: Record<string, { command?: string | null }>;
          };
        };
        return {
          ai: settings.ai?.commandOverrides?.claude ?? null,
          terminal: settings.terminal?.launchers?.claude?.command ?? null,
        };
      }),
    )
    .toEqual({
      ai: "/opt/claude/bin/claude",
      terminal: "/opt/claude/bin/claude",
    });

  await page.reload();
  await expect(page.getByRole("tab", { name: "업무 AI 및 자동화" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(
    page.locator("label.field", { hasText: "명령 재정의" }).locator("input"),
  ).toHaveValue("/opt/claude/bin/claude");
});

test("main window footer renders agent usage chips from the mock", async ({ page }) => {
  await page.goto("/");

  const bar = page.locator(".agent-usage-bar");
  await expect(bar).toBeVisible();

  const claudeChip = bar.locator(".agent-usage-chip", { hasText: "Claude Code" });
  await expect(claudeChip).toContainText("19%");
  await expect(claudeChip).toContainText("89%");

  const codexChip = bar.locator(".agent-usage-chip", { hasText: "Codex" });
  await expect(codexChip).toContainText("5%");

  await expect(
    bar.getByRole("button", { name: "사용량 새로고침" }),
  ).toBeVisible();
});

test("the status-bar Agents stat opens the runs panel from Files", async ({ page }) => {
  await page.goto("/");
  const rail = page.locator(".activity-rail");
  await rail.getByRole("button", { name: "파일", exact: true }).click();
  await expect(page.locator(".files-workbench")).toBeVisible();
  await expect(page.locator(".skill-runs-panel")).toHaveCount(0);

  await page.locator(".agent-usage-bar").getByTitle("실행 중인 에이전트 열기").click();
  await expect(page.locator(".skill-runs-panel")).toBeVisible();
  await expect(rail.getByRole("button", { name: "문서", exact: true })).toHaveClass(/\bactive\b/);
});

test("Office AI adds a weekly agent job after approval", async ({ page }) => {
  await page.addInitScript(() => {
    const script = {
      id: "script",
      title: "Workspace script",
      installed: true,
      loaded: true,
      enabled: true,
      schedule: { hour: 8, minute: 15, daysOfWeek: [1], recoveryIntervalSeconds: 0 },
      lastRunAt: "2026-12-01T09:00:00Z",
      lastExitCode: 2,
    };
    const jobs = [script];
    window.__MARU_E2E_INVOKE__ = {
      jobs_list: () => [...jobs],
      jobs_read_log: () => ({ stdout: "", stderr: "Script failed" }),
      jobs_add_agent: ({ schedule, approvalId }) => {
        const timing = schedule as { agentId: string; hour: number; minute: number; daysOfWeek: number[] };
        if (!String(approvalId).startsWith("mock-approval-")
          || timing.agentId !== "vault-hygiene" || timing.hour !== 22
          || timing.daysOfWeek.length !== 1 || timing.daysOfWeek[0] !== 0) {
          throw new Error("Expected an approved vault hygiene job");
        }
        const job = {
          ...script,
          id: "vault-hygiene",
          title: "Vault hygiene job",
          schedule: { ...timing, recoveryIntervalSeconds: 0 },
          lastExitCode: 0,
        };
        jobs.push(job);
        return job;
      },
    };
  });
  await page.goto(SETTINGS_URL);
  await expect(page.getByText("Workspace script", { exact: true })).toBeVisible();
  await expect(page.getByText("종료 코드 2", { exact: true })).toBeVisible();
  await expect(page.getByText("Script failed", { exact: true })).toBeVisible();
  const row = page.locator(".office-ai-automation").filter({ hasText: "지식 그래프 정합성 점검" });
  await row.getByRole("button", { name: "일정 추가" }).click();
  const approval = page.locator(".approval-dialog");
  await expect(approval).toBeVisible();
  await expect(page.getByText("Vault hygiene job", { exact: true })).toHaveCount(0);
  await approval.getByRole("button", { name: "승인", exact: true }).click();
  await expect(page.getByText("Vault hygiene job", { exact: true })).toBeVisible();
});
