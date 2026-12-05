import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { openMode } from "./helpers/workspace";

const steps = [
  { name: "원본", title: "원본 선택", primary: "새 원본 만들기" },
  { name: "템플릿", title: "템플릿 선택", primary: "다음" },
  { name: "작성 지침", title: "작성 지침 선택", primary: "다음" },
  { name: "섹션", title: "본문 편집", primary: "본문 적용" },
  { name: "HWP 필드", title: "HWP 필드 채우기", primary: "필드 찾기" },
  { name: "내보내기", title: "문서 내보내기", primary: "내보내기" },
  { name: "패키지", title: "패키지 고정", primary: "패키지 고정" },
] as const;

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(colorScheme, () => {
    test.use({ colorScheme });

    for (const [width, height] of [[1440, 900], [1024, 700]] as const) {
      test(`renders the seven Korean Studio steps at ${width}x${height}`, async ({ page }) => {
        await page.setViewportSize({ width, height });
        await page.addInitScript(() => localStorage.setItem("maru:locale:v1", "ko"));
        await page.goto("/");
        await openMode(page, "스튜디오");
        const studio = page.locator(".studio-pane");
        const panel = studio.locator(".studio-step-panel");
        await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
        const directory = process.env.MARU_STUDIO_SCREENSHOTS_DIR;

        for (const [index, step] of steps.entries()) {
          await studio.locator(".studio-step-button").nth(index).click();
          await expect(studio.locator(".studio-step-button.active")).toContainText(step.name);
          await expect(panel.getByRole("heading", { name: step.title, exact: true })).toBeVisible();
          const primary = studio.locator(".button-primary:visible");
          await expect(primary).toHaveCount(1);
          await expect(primary).toHaveAccessibleName(step.primary);
          await expect(panel).not.toContainText(/M4|dispatch|Source 선택|Template 선택|Guideline 선택|Section 편집/);
          if (step.name === "섹션") {
            await expect(panel.getByRole("button", { name: "서식 편집" })).toBeVisible();
            await expect(panel.getByRole("button", { name: "원문 편집" })).toBeVisible();
          }
          if (step.name === "HWP 필드") await expect(panel.locator(".studio-hwp-status")).toContainText("상태: 대기");
          if (step.name === "내보내기") await expect(panel.getByRole("checkbox", { name: "PDF" })).toBeChecked();
          if (directory) {
            await page.screenshot({ path: join(directory, `${index + 1}-${colorScheme}-${width}x${height}.png`), animations: "disabled" });
          }
        }
      });
    }
  });
}

test("wraps a long active-document title before the Source action at 1024x700", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  const title = "연간업무계획".repeat(28);
  await page.addInitScript((documentTitle) => {
    localStorage.setItem("maru:locale:v1", "ko");
    window.__MARU_E2E_INVOKE__ = {
      read_document: ({ documentPath }) => {
        const path = String(documentPath);
        if (!path.endsWith("/maru-weekly-meeting.md")) return null;
        const body = `# ${documentTitle}`;
        return {
          path,
          relPath: "maru-weekly-meeting.md",
          title: documentTitle,
          content: body,
          body,
          meta: { type: "meeting" },
          fileKind: "md",
        };
      },
    };
  }, title);
  await page.goto("/");
  await openMode(page, "스튜디오");
  const studio = page.locator(".studio-pane");
  await expect(studio.getByPlaceholder("예: report, approval, evidence")).toBeVisible();
  const card = studio.locator(".studio-active-document");
  await expect(card.locator("strong")).toHaveText(title);
  const geometry = await card.evaluate((button) => {
    const heading = button.querySelector("strong")!;
    const action = button.querySelector(".studio-document-action")!;
    const headingRight = heading.getBoundingClientRect().right;
    const actionRect = action.getBoundingClientRect();
    return {
      titleOverflow: heading.scrollWidth - heading.clientWidth,
      cardOverflow: button.scrollWidth - button.clientWidth,
      overlap: headingRight - actionRect.left,
      actionOverflow: actionRect.right - button.getBoundingClientRect().right,
    };
  });
  for (const overflow of Object.values(geometry)) expect(overflow).toBeLessThanOrEqual(1);
});
