import { expect, test } from "@playwright/test";
import type {} from "../src/lib/e2eInvoke";

test("an inherited Tasks path fits on grapheme boundaries as the row resizes", async ({ page }) => {
  // The accent is a separate combining mark. Both it and the ZWJ emoji
  // repeat near the tail so multiple cuts can land inside a cluster.
  const root = `/workspace/${"👩‍💻é".repeat(32)}/tasks`;
  await page.addInitScript((path) => {
    window.__MARU_E2E_INVOKE__ = {
      read_workspace_config: () => ({ task_management: { root: path } }),
    };
  }, root);
  await page.goto("/?window=settings&tab=tasks");
  const field = page.locator(".settings-overlay #tasks-settings-root");
  await field.fill("");
  await field.blur();
  await expect(field).toHaveAttribute("title", root);

  const samples = await field.evaluate(async (input: HTMLInputElement) => {
    await document.fonts.ready;
    const control = input.closest<HTMLElement>(".settings-row-control")!;
    const style = getComputedStyle(input);
    const context = document.createElement("canvas").getContext("2d")!;
    context.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
    const padding = parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
    const borders = input.offsetWidth - input.clientWidth;
    // End just above the width of ".../tasks", where a code-point cut
    // would also keep the accent stranded before the slash.
    const minWidth = Math.ceil(context.measureText(".../tasks").width + padding + borders) + 1;
    const rows = [];
    for (const extra of [320, 240, 160, 120, 88, 64, 48, 32, 24, 16, 8, 0]) {
      const width = minWidth + extra;
      // The flex input grows back if only its own width is set.
      control.style.width = `${width}px`;
      // Allow ResizeObserver and the React update to run between paints.
      await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
      rows.push({
        width,
        actual: input.offsetWidth,
        room: input.clientWidth - padding,
        measured: context.measureText(input.placeholder).width,
        shown: input.placeholder,
        title: input.title,
      });
    }
    return rows;
  });

  const boundaries = new Set(Array.from(
    new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(root),
    part => part.index,
  ));
  for (const sample of samples) {
    expect(sample.actual).toBe(sample.width);
    expect(sample.title).toBe(root);
    expect(sample.measured).toBeLessThanOrEqual(sample.room);
    expect(sample.shown.startsWith("...")).toBe(true);
    const suffix = sample.shown.slice(3);
    expect(root.endsWith(suffix)).toBe(true);
    expect(suffix).not.toMatch(/^[\p{Join_Control}\p{Mark}\p{Surrogate}]/u);
    expect(boundaries.has(root.length - suffix.length), sample.shown).toBe(true);
  }
  expect(new Set(samples.map(sample => sample.shown)).size).toBeGreaterThan(1);
});
