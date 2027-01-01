// A `read_today_notes` answer for screen tests. Which note an item means is
// tested in Rust; here a row answers to its taskId, its path and the earlier
// paths that the test gives it.

import type { TodayItemNote, TodayNote, TodayNotes } from "../today";
import type { TaskNoteRow } from "../types";

export const FIXTURE_DAY = "2026-07-21";

export type FixtureRow = TaskNoteRow & { earlierPaths?: string[] };

export function todayNotes(
  rows: FixtureRow[],
  overrides: Partial<Pick<TodayNotes, "completed" | "items" | "logError">> = {},
): TodayNotes {
  const notes = rows.map((row): TodayNote => {
    const { status, done } = row.frontmatter;
    return {
      ...row,
      status: done || status === "done" ? "done" : status === "cancelled" ? "cancelled" : "active",
      earlierPaths: row.earlierPaths ?? [],
    };
  });
  const items: Record<string, TodayItemNote> = {};
  const name = (id: unknown, note: TodayNote) => {
    if (typeof id !== "string") return;
    items[id] = { state: note.status === "active" ? "open" : "closed", note };
  };
  for (const note of notes) for (const id of [note.relPath, note.frontmatter.taskId]) name(id, note);
  for (const note of notes) for (const id of note.earlierPaths) name(id, note);
  return {
    logicalDay: FIXTURE_DAY,
    completed: notes
      .filter((note) => note.frontmatter.done === FIXTURE_DAY)
      .map((note) => ({
        title: String(note.frontmatter.title ?? note.relPath),
        ...(note.frontmatter.completedAt ? { completedAt: String(note.frontmatter.completedAt) } : {}),
        note,
      })),
    ...overrides,
    items: { ...items, ...overrides.items },
  };
}
