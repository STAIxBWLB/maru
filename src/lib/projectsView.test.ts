import { describe, expect, it } from "vitest";
import type { CatalogEntry } from "./catalog";
import { buildProjectTree, projectCatalogSignals, recentProjectDocuments, resolveProjectOpenTasks, upcomingProjectDeadlines } from "./projectsView";
import { filterTasksByQuery, resolveTaskEntryProjects, rowsToTaskEntries } from "./tasks";
import type { ProjectPickerEntry, TaskNoteRow, VaultEntry } from "./types";

const projects: ProjectPickerEntry[] = [
  { id: "parent", path: "projects/parent", name: "Parent", status: "active", vaultNote: "portfolio/parent.md" },
  { id: "child", path: "projects/parent/child", name: "Child", status: "active" },
  { id: "neighbor", path: "projects/parent-archive", name: "Neighbor", status: "complete" },
];

function task(name: string, projects: string[], due?: string, bucket: TaskNoteRow["bucket"] = "active"): TaskNoteRow {
  const relPath = `tasks/${bucket}/${name}.md`;
  return { revision: "displayed-revision", relPath, path: `/work/${relPath}`, fileName: `${name}.md`, bucket, sizeBytes: 0, updatedAt: null,
    frontmatter: { title: name, projects, due } };
}

describe("projects view joins", () => {
  it("nests registered paths and keeps Tasks project filters exact", () => {
    expect(buildProjectTree(projects).map(({ project, children }) =>
      [project.id, children.map(({ project }) => project.id)])).toEqual([["parent", ["child"]], ["neighbor", []]]);
    const rows = [
      task("parent-only", ["[[portfolio/parent|Alias]]"], "2026-12-11"),
      task("child-only", ["child"]),
      task("shared", ["parent", "child"]),
      task("archive", ["parent"], undefined, "archive"),
      task("backlog", ["parent"], undefined, "backlog"),
    ];
    const resolved = resolveTaskEntryProjects(rowsToTaskEntries(rows), projects);
    const filter = { statuses: ["active", "in-progress"] as const, projects: ["registry:parent"] };
    const tasksView = [
      ...filterTasksByQuery(resolved, "", { ...filter, due: "scheduled" }),
      ...filterTasksByQuery(resolved, "", { ...filter, due: "unscheduled" }),
    ];
    expect(resolveProjectOpenTasks(rows, projects, "parent")).toEqual(tasksView);
    expect(tasksView.map(({ title }) => title)).toEqual(["parent-only", "shared"]);
    expect(resolveProjectOpenTasks(rows, projects, "child").map(({ title }) => title)).toEqual(["child-only", "shared"]);
  });

  it("keeps approvals and evidence signals distinct and excludes child and inbox rows", () => {
    const signal = (path: string, kind: CatalogEntry["kind"], deadline: string | null = null): CatalogEntry =>
      ({ path, kind, title: path, business_unit: "parent", category: null, deadline, approval_status: null, evidence_kind: null, last_updated: "" });
    const approvals = signal("projects/parent/approval.md", "approval-in-flight", "2026-12-10");
    const missing = signal("projects/parent/receipt.pdf", "evidence-unlinked");
    const deadline = signal("projects/parent/earlier.md", "deadline-due", "2026-12-04");
    expect(projectCatalogSignals([
      approvals, missing, deadline,
      signal("projects/parent/child/approval.md", "approval-in-flight"),
      signal("inbox/item", "inbox-pending"),
    ], projects, "parent", "2026-12-02")).toEqual({
      deadlines: [deadline, approvals], approvals: [approvals], missingEvidenceLinks: [missing],
    });
  });

  it("combines open task and document dates without trusting catalog task rows", () => {
    const rows = [
      task("Upcoming", ["parent"], "2099-12-02"),
      task("Completed", ["parent"], "2099-12-01", "archive"),
      task("Child only", ["child"], "2099-12-01"),
      task("Overdue", ["parent"], "2025-01-01"),
    ];
    const catalog = (kind: CatalogEntry["kind"], title: string): CatalogEntry => ({
      path: `projects/parent/${title}.md`, kind, title, business_unit: "parent", category: null,
      deadline: "2099-12-03", approval_status: null, evidence_kind: null, last_updated: "",
    });
    const today = "2026-12-02";
    const signals = projectCatalogSignals([catalog("deadline-due", "Proposal"), catalog("task-due", "Stale task")], projects, "parent", today);
    expect(upcomingProjectDeadlines(resolveProjectOpenTasks(rows, projects, "parent", today), signals.deadlines, today)
      .map(({ kind, title }) => [kind, title])).toEqual([["task", "Upcoming"], ["document", "Proposal"]]);
  });

  it("orders existing document index entries by recency and respects path boundaries", () => {
    const doc = (relPath: string, updatedAt: string | null): VaultEntry =>
      ({ relPath, path: `/work/${relPath}`, title: relPath, updatedAt, frontmatter: {}, wordCount: 0, snippet: "", fileKind: "markdown", versionCount: 0 });
    const newest = doc("projects/parent/child/recent.md", "2026-12-02T00:00Z");
    const older = doc("projects/parent/older.md", "2026-12-01T00:00Z");
    expect(recentProjectDocuments([older, doc("projects/parent-archive/unrelated.md", null), newest],
      "projects/parent/", 1)).toEqual([newest]);
  });
});
