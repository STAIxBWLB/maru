import { expect, test } from "@playwright/test";
import type {} from "../src/lib/e2eInvoke";
import { openMode, workspaceButton, workspaceTab } from "./helpers/workspace";

test("shows a failed job even when Inbox fails, then opens that job's logs", async ({ page }) => {
  await page.addInitScript(() => {
    window.__MARU_E2E_INVOKE__ = {
      scan_inbox_entries: () => { throw new Error("Inbox fixture unavailable"); },
      jobs_list: () => [{
        id: "failed-job", title: "Failed fixture job", description: "",
        installed: false, loaded: false, enabled: false, plistPath: "", label: "",
        schedule: { hour: 9, minute: 0, recoveryIntervalSeconds: 0, recoveryMode: "repeat", runAtLoad: false },
        lastExitCode: 23, lastRunAt: "2026-12-01T03:00:00Z",
      }],
      jobs_read_log: () => ({ stdout: "", stderr: "fixture exited early" }),
    };
  });
  await page.goto("/");
  await workspaceButton(page, "today").click();
  await workspaceTab(page, "review").click();
  const queue = page.locator(".review-queue");
  await expect(queue.getByRole("alert").first()).toContainText("Inbox fixture unavailable");
  await expect(queue).toContainText("종료 코드 23");
  const failedJob = queue.getByRole("button", { name: /Failed fixture job/ });
  await failedJob.focus();
  await expect(queue).toContainText("fixture exited early");
  await expect(workspaceButton(page, "today")).toContainText("1");
  await failedJob.click();
  const job = page.locator(".settings-overlay .jobs-list-item[aria-current=true]");
  await expect(job).toContainText("Failed fixture job");
  await expect(job).toContainText("fixture exited early");
});

test("opens the keyboard-selected Inbox row and restores focus on return", async ({ page }) => {
  await page.addInitScript(() => {
    const pending = (id: string, title: string, receivedAt: string) => ({
      id, title, receivedAt, kind: "pendingItem", path: `/work/inbox/${id}`, relPath: `inbox/${id}`,
      channel: "email", sourceKind: null, dropPath: null, configuredRoot: "/work/inbox",
      itemId: id, status: "pending", manifestPath: null, summaryPath: null, routePath: null,
      sizeBytes: 0, intakeMode: "manual",
    });
    window.__MARU_E2E_INVOKE__ = {
      scan_inbox_entries: async ({ intakeMode }) => {
        const earlier = pending("earlier", "Earlier note", "2026-12-01T09:00:00Z");
        if (intakeMode !== "all" && document.documentElement.dataset.inboxArrived !== "true") return [earlier];
        if (intakeMode !== "all") await new Promise((resolve) => setTimeout(resolve, 150));
        return [pending("later", "Later note", "2026-12-01T10:00:00Z"), earlier];
      },
    };
  });
  await page.goto("/");
  await openMode(page, "인박스");
  await expect(page.locator('[data-inbox-row-key="entry:earlier"]')).toBeVisible();
  await expect(page.locator('[data-inbox-row-key="entry:later"]')).toHaveCount(0);
  await page.evaluate(() => { document.documentElement.dataset.inboxArrived = "true"; });
  await workspaceButton(page, "today").click();
  await workspaceTab(page, "review").click();
  const queue = page.locator(".review-queue");
  const earlier = queue.getByRole("button", { name: /Earlier note/ });
  const later = queue.getByRole("button", { name: /Later note/ });
  await earlier.focus();
  await page.keyboard.press("ArrowDown");
  await expect(later).toBeFocused();
  await expect(later).toHaveCSS("outline-style", "solid");
  await page.keyboard.press("Enter");
  await expect(page.locator('[data-inbox-row-key="entry:later"]')).toHaveClass(/selected/);
  await workspaceButton(page, "today").click();
  await expect(later).toBeFocused();
});

test("lists and clears a valid failed run while warning about a skipped file", async ({ page }) => {
  await page.addInitScript(() => {
    window.__MARU_E2E_INVOKE__ = { list_ai_missions: () => ({ issues: [{ file: "broken.json", error: "trailing characters" }], records: [{
      id: "failed-queue-run", kind: "skill", status: "failed", exitCode: 1,
      startedAt: "2026-12-02T00:00:00Z", lastOutputAt: "2026-12-02T00:01:00Z",
      outputLogPath: null, metadata: { workspacePath: "mock://maru-sample-workspace", skillName: "Queue failure" },
    }] }) };
  });
  await page.goto("/");
  await workspaceButton(page, "today").click();
  await workspaceTab(page, "review").click();
  await expect(workspaceButton(page, "today")).toHaveAccessibleDescription("검토 대기 1건");
  const warning = page.locator(".review-queue .status-banner-warning");
  await expect(warning).toHaveCount(1);
  await expect(warning).toContainText("broken.json: trailing characters");
  await page.locator(".review-queue").getByRole("button", { name: /Queue failure/ }).click();
  const card = page.locator(".skill-run-card", { hasText: "Queue failure" });
  await card.getByRole("button", { name: "숨기기" }).click();
  await expect(workspaceButton(page, "today")).not.toHaveAccessibleDescription("검토 대기 1건");
  await workspaceButton(page, "today").click();
  await expect(page.locator(".review-queue")).not.toContainText("Queue failure");
});

test("opens a screened vault proposal in the App Hub proposals panel", async ({ page }) => {
  await page.addInitScript(() => {
    window.__MARU_E2E_INVOKE__ = {
      vmem_proposal_list: () => [{
        id: "f0e7c14f-8a73-4a02-87b4-c22440de293d", vault: "fixture",
        path: "notes/review-candidate.md", createdAt: "2026-12-04T00:00:00Z",
      }],
    };
  });
  await page.goto("/");
  await workspaceButton(page, "today").click();
  await workspaceTab(page, "review").click();
  const queue = page.locator(".review-queue");
  await expect(queue).toContainText("notes/review-candidate.md");
  await queue.getByRole("button", { name: /review-candidate/ }).click();
  await expect(page.locator(".sites-url input"))
    .toHaveValue(/#\/local\/vmem\/proposals\?vault=fixture&id=f0e7c14f-8a73-4a02-87b4-c22440de293d/);
});

for (const panel of [true, false]) {
  test(`shows a failed ajob job ${panel ? "with a link to its panel" : "without a link when no panel shows the workspace"}`, async ({ page }) => {
    await page.addInitScript((panel) => {
      window.__MARU_E2E_INVOKE__ = {
        // Maru's receipts of a job that was moved to ajob.
        jobs_list: () => [{
          id: "nightly-backup", title: "Old Maru entry", description: "",
          installed: false, loaded: false, enabled: false, plistPath: "", label: "",
          schedule: { hour: 9, minute: 0, recoveryIntervalSeconds: 0, recoveryMode: "repeat", runAtLoad: false },
          lastExitCode: 23, lastRunAt: "2026-12-01T03:00:00Z",
        }],
        ajob_job_list: () => ({ panel: panel ? "5e1f" : null, jobs: [{
          id: "nightly-backup", registered: true,
          failure: { outcome: "failed", exitCode: 7, finishedAt: 1_766_700_000 },
        }] }),
      };
    }, panel);
    await page.goto("/");
    await workspaceButton(page, "today").click();
    await workspaceTab(page, "review").click();
    const queue = page.locator(".review-queue");
    const item = queue.getByRole("button", { name: /nightly-backup/ });
    await expect(item).toBeVisible();
    await expect(queue.locator("[data-review-item]")).toHaveCount(1);
    await expect(queue).toContainText("failed · 종료 코드 7");
    await expect(workspaceButton(page, "today")).toContainText("1");
    if (panel) {
      await item.click();
      await expect(page.locator(".sites-url input")).toHaveValue(/#\/local\/ajob\/jobs\?id=nightly-backup&workspaceId=5e1f$/);
    } else {
      await expect(item).toHaveAttribute("aria-disabled", "true");
      await expect(queue).toContainText("asuite sync --tools ajob");
      await item.press("Enter");
      await expect(item).toBeVisible();
    }
  });
}

test("holds Maru's failed jobs until the first answer about ajob", async ({ page }) => {
  await page.addInitScript(() => {
    window.__MARU_E2E_INVOKE__ = {
      jobs_list: () => [{
        id: "moved", title: "Old Maru entry", description: "",
        installed: false, loaded: false, enabled: false, plistPath: "", label: "",
        schedule: { hour: 9, minute: 0, recoveryIntervalSeconds: 0, recoveryMode: "repeat", runAtLoad: false },
        lastExitCode: 23, lastRunAt: "2026-12-01T03:00:00Z",
      }],
      ajob_job_list: () => new Promise((_, reject) => {
        addEventListener("e2e-ajob-answer", () => reject(new Error("ajob_missing: synthetic")));
      }),
    };
  });
  await page.goto("/");
  await workspaceButton(page, "today").click();
  await workspaceTab(page, "review").click();
  const queue = page.locator(".review-queue");
  await expect(queue.getByRole("status").first()).toBeVisible();
  await page.waitForTimeout(500);
  await expect(queue).not.toContainText("Old Maru entry");
  await expect(queue.locator(".empty-state[role=status]")).toBeVisible();
  await page.evaluate(() => dispatchEvent(new Event("e2e-ajob-answer")));
  await expect(queue).toContainText("Old Maru entry");
});

test("reports an ajob fault in one fixed line and keeps the other sources", async ({ page }) => {
  await page.addInitScript(() => {
    window.__MARU_E2E_INVOKE__ = {
      ajob_job_list: () => { throw new Error("private detail at /Users/fixture"); },
    };
  });
  await page.goto("/");
  await workspaceButton(page, "today").click();
  await workspaceTab(page, "review").click();
  const queue = page.locator(".review-queue");
  await expect(queue).toContainText("ajob 작업 목록을 읽지 못했습니다.");
  await expect(queue).not.toContainText("private detail");
  await expect(queue.locator(".empty-state")).toBeVisible();
});
