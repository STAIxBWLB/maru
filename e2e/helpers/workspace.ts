import type { Page } from "@playwright/test";
import { rightWorkbenchLabel } from "./platform";

/** Route existing mode-specific tests through the workspace navigation. */
const modes = {
  "오늘": ["today", "today"],
  "대시보드": ["today", "dashboard"],
  "인박스": ["intake", "inbox"],
  "회의록": ["intake", "meetings"],
  "메시지": ["intake", "comms"],
  "태스크": ["work", "tasks"],
  "카탈로그": ["work", "catalog"],
  "문서": ["documents", "pkm"],
  "파일": ["documents", "files"],
  "스크래치패드": ["documents", "scratchpad"],
  "아이디어": ["documents", "drafts"],
  "그래프": ["knowledge", "graph"],
  "다이어그램": ["knowledge", "diagram"],
} as const;

export type WorkspaceModeLabel = keyof typeof modes | "스튜디오" | "사이트" | "E2E 플로우";

export const workspaceModeLabels: readonly Exclude<WorkspaceModeLabel, "E2E 플로우">[] = [
  ...(Object.keys(modes) as (keyof typeof modes)[]),
  "스튜디오",
  "사이트",
];

export function workspaceButton(page: Page, workspace: string) {
  return page.locator(`.activity-rail button[data-workspace-id="${workspace}"]`);
}

export function workspaceTab(page: Page, mode: string) {
  return page.locator(`[role="tab"][data-mode-id="${mode}"]`);
}

export async function openMode(page: Page, label: WorkspaceModeLabel, timeout?: number) {
  if (label === "E2E 플로우") {
    await page.locator(".activity-rail").getByRole("button", { name: label, exact: true }).click({ timeout });
    return;
  }
  if (label === "스튜디오" || label === "사이트") {
    await workspaceButton(page, label === "스튜디오" ? "official" : "hub").click({ timeout });
    return;
  }
  const [workspace, mode] = modes[label];
  const tab = workspaceTab(page, mode);
  if (!(await tab.isVisible())) await workspaceButton(page, workspace).click({ timeout });
  await tab.click({ timeout });
}

export async function openModeRight(page: Page, label: WorkspaceModeLabel) {
  if (label !== "스튜디오" && label !== "사이트" && label !== "E2E 플로우") {
    const [workspace] = modes[label];
    const picker = page.locator(`.activity-rail button[data-workspace-right="${workspace}"]`);
    if (await picker.getAttribute("aria-expanded") === "false") await picker.click();
  }
  await page
    .locator(".activity-rail")
    .getByRole("button", { name: await rightWorkbenchLabel(page, label), exact: true })
    .click();
}
