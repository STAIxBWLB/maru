import { expect, test } from "@playwright/test";

test("batches local surface activations from both windows", async ({ context, page }) => {
  const batches: { workPath: string; increments: { day: string; surface: string; count: number }[] }[] = [];
  await context.exposeBinding("captureUsage", (_source, batch: (typeof batches)[number]) => {
    batches.push(batch);
  });
  await context.addInitScript(() => {
    const captureUsage = (window as unknown as { captureUsage(args: unknown): Promise<void> }).captureUsage;
    window.__MARU_E2E_INVOKE__ = { usage_record: (args) => captureUsage(args) };
  });

  for (const window of [page, await context.newPage()]) {
    await window.clock.setFixedTime(new Date(2026, 11, 2, 12));
    await window.goto("/");
    await window.locator(".activity-rail").getByRole("button", { name: "파일", exact: true }).click();
    await expect(window.locator(".files-workbench")).toBeVisible();
  }

  const fileOpens = () => batches.flatMap((batch) => batch.increments)
    .filter((entry) => entry.surface === "files");
  await expect.poll(() => fileOpens()).toEqual([
    { day: "2026-12-02", surface: "files", count: 1 },
    { day: "2026-12-02", surface: "files", count: 1 },
  ]);
  expect(new Set(batches.filter((batch) => batch.increments.some((entry) => entry.surface === "files"))
    .map((batch) => batch.workPath)).size).toBe(1);
});
