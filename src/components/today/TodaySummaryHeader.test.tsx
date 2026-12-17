// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { scanTaskNotes } from "../../lib/api";
import { catalogScan } from "../../lib/catalog";
import { LocaleContext, t } from "../../lib/i18n";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import type { TaskNoteRow, VaultEntry } from "../../lib/types";
import { TodaySummaryHeader } from "./TodaySummaryHeader";

vi.mock("../../lib/api", () => ({ scanTaskNotes: vi.fn() }));
vi.mock("../../lib/catalog", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../lib/catalog")>(),
  catalogScan: vi.fn(),
}));

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

function task(title: string, due: string | null, bucket: TaskNoteRow["bucket"] = "active"): TaskNoteRow {
  const fileName = `${title}.md`;
  return {
    revision: "displayed-revision",
    path: `/work/tasks/${fileName}`,
    relPath: `tasks/${fileName}`,
    fileName,
    bucket,
    sizeBytes: 25,
    updatedAt: null,
    frontmatter: { title, due, status: bucket === "backlog" ? "backlog" : "active" },
  };
}

it("uses the Tasks and Catalog filters for all chips and limits recents", async () => {
  vi.mocked(scanTaskNotes).mockResolvedValue([
    task("Due", "2026-12-05"),
    task("Overdue", "2026-12-04"),
    task("Waiting", null, "backlog"),
  ]);
  vi.mocked(catalogScan).mockResolvedValue({
    scanned_at: "",
    entries_count: 7,
    by_kind: { "deadline-due": 1, "approval-in-flight": 2, "evidence-unlinked": 3, "task-due": 1 },
    bus_seen: [],
    warnings: [],
    elapsed_ms: 0,
  });
  const recents = ["Brief", "Memo"].map((title) => ({ title, path: `/work/${title}.md` }) as VaultEntry);
  const onOpenTaskFilter = vi.fn();
  const onOpenCatalogKind = vi.fn();
  const onOpenDocument = vi.fn();
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(
      <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key, args) => t("en", key, args) }}>
        <TodaySummaryHeader
          workPath="/work"
          taskRoot="tasks"
          tasksEnabled
          logicalDay="2026-12-05"
          listRows={1}
          recentEntries={recents}
          onOpenTaskFilter={onOpenTaskFilter}
          onOpenCatalogKind={onOpenCatalogKind}
          onOpenDocument={onOpenDocument}
        />
      </LocaleContext.Provider>,
    ));
    expect(scanTaskNotes).toHaveBeenCalledExactlyOnceWith("/work", "tasks");
    expect(catalogScan).toHaveBeenCalledExactlyOnceWith("/work", false);
    const chips = [...container.querySelectorAll<HTMLButtonElement>(".today-summary-chips button")];
    expect(chips.map((chip) => chip.querySelector("strong")?.textContent)).toEqual(["1", "1", "1", "1", "2", "3"]);
    for (const chip of chips) chip.click();
    expect(onOpenTaskFilter.mock.calls).toEqual([["today"], ["overdue"], ["backlog"]]);
    expect(onOpenCatalogKind.mock.calls).toEqual([["deadline-due"], ["approval-in-flight"], ["evidence-unlinked"]]);
    const recentButtons = [...container.querySelectorAll<HTMLButtonElement>(".today-summary-recents button")];
    expect(recentButtons.map((button) => button.textContent)).toEqual(["Brief"]);
    recentButtons[0].click();
    expect(onOpenDocument).toHaveBeenCalledExactlyOnceWith(recents[0]);
  } finally {
    await unmountReactRoot(root);
    container.remove();
  }
});
