import { expect, test } from "@playwright/test";
import type {} from "../src/lib/e2eInvoke";
import { openMode, openModeRight, workspaceButton, workspaceTab } from "./helpers/workspace";

test("joins project rows, preserves exact task counts, and opens owning views", async ({ page }) => {
  await page.addInitScript(() => {
    const task = (name: string, projects: string[], due?: string) => {
      const relPath = `tasks/active/${name}.md`;
      return {
        relPath, path: `mock://maru-sample-workspace/${relPath}`, fileName: `${name}.md`,
        bucket: "active", sizeBytes: 20, updatedAt: "2026-12-01T00:00Z",
        frontmatter: { title: name, status: "active", projects, due },
      };
    };
    const meeting = "meetings/2026/2026-12/261201-meeting-project.md";
    window.__MARU_E2E_INVOKE__ = {
      list_workspace_projects: () => [
        { id: "project", name: "Reference project", path: "references", status: "active" },
        { id: "child", name: "Reference child", path: "references/child", status: "paused" },
      ],
      scan_task_notes: () => [task("Parent task", ["project"], "2099-12-01"), task("Child task", ["child"]), task("Shared task", ["project", "child"])],
      scan_meeting_notes: () => [{
        path: `mock://maru-sample-workspace/${meeting}`, relPath: meeting,
        fileName: "261201-meeting-project.md", updatedAt: "2026-12-01T00:00Z", sizeBytes: 20,
        frontmatter: { title: "Project discussion", related_projects: ["[[references#topic|Reference]]"], type: "회의", topic: "Planning" },
      }],
      scan_project_activity: () => ({
        generatedAt: "", warnings: [], elapsedMs: 0,
        rows: [{ id: "project", path: "references", lastMeetingDay: "2026-12-01", lastActivityAt: "2026-12-02T03:00Z",
          recentMeetings: [{ relPath: meeting, title: "Project discussion", day: "2026-12-01" }],
        }],
      }),
      catalog_query: () => [
        { title: "Upcoming proposal", path: "references/proposal.md", kind: "deadline-due", deadline: "2099-12-03" },
        { title: "Approval draft", path: "references/maru-glossary.md", kind: "approval-in-flight", approval_status: "review" },
        { title: "Unlinked receipt", path: "references/receipt.pdf", kind: "evidence-unlinked" },
      ],
    };
  });
  await page.goto("/");
  await openMode(page, "프로젝트");
  const pane = page.locator(".projects-pane");
  const parent = pane.getByRole("button", { name: /Reference project/ });
  await expect(parent).toContainText("열린 작업 2건");
  await expect(parent.locator("time").first()).toHaveAttribute("datetime", "2099-12-01");
  const detail = pane.locator(".projects-detail");
  const openTasks = detail.getByRole("region", { name: "열린 작업" });
  await expect(openTasks.getByRole("button")).toHaveCount(2);
  await expect(openTasks).not.toContainText("Child task");
  const deadlines = detail.getByRole("region", { name: "다가오는 마감" });
  await expect(deadlines.getByRole("button").first()).toContainText("Parent task");
  await expect(deadlines).toContainText("Upcoming proposal");
  await expect(detail.getByRole("region", { name: "승인 대기" })).toContainText("Approval draft");
  await expect(detail.getByRole("region", { name: "증빙 연결 누락" })).toContainText("Unlinked receipt");
  await expect(detail).toContainText("최근 활동 2026-12-02");
  await expect(detail.getByRole("region", { name: "최근 문서" })).toContainText("Maru 용어집");

  await openTasks.getByRole("button", { name: "Shared task" }).click();
  await expect(page.locator(".task-row.selected")).toContainText("Shared task");
  await openMode(page, "프로젝트");
  await detail.getByRole("button", { name: /Project discussion/ }).click();
  await expect(page.locator(".meetings-list-row.active")).toContainText("Project discussion");
  await openMode(page, "프로젝트");
  await detail.getByRole("button", { name: /Approval draft/ }).click();
  await expect(page.locator(".document-tab.active")).toContainText("Maru 용어집");
});

test("explains an empty project registry", async ({ page }) => {
  await page.addInitScript(() => {
    window.__MARU_E2E_INVOKE__ = { list_workspace_projects: () => [], catalog_query: () => [] };
  });
  await page.goto("/");
  await openMode(page, "프로젝트");
  await expect(page.locator(".projects-pane")).toContainText("project-registry.yaml");
  await expect(page.locator(".projects-pane [role=alert]")).toHaveCount(0);
});

test("fits the detail cards in the narrow right workbench", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  await page.goto("/");
  await workspaceButton(page, "documents").click();
  await workspaceTab(page, "pkm").click();
  await openModeRight(page, "프로젝트");
  const detail = page.locator(".workbench-secondary-surface .projects-detail");
  await expect(detail.getByRole("region", { name: "열린 작업" })).toBeVisible();
  const { clientWidth, scrollWidth } = await detail.evaluate((el) => ({ clientWidth: el.clientWidth, scrollWidth: el.scrollWidth }));
  expect(scrollWidth).toBeLessThanOrEqual(clientWidth);
});
