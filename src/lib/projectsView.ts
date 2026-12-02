import type { CatalogEntry } from "./catalog";
import { resolveTaskProject } from "./taskProjectLabels";
import { filterTasksByQuery, OPEN_TASK_STATUSES, resolveTaskEntryProjects, rowsToTaskEntries, type TaskEntry } from "./tasks";
import { rowsToMeetingEntries } from "./meetings";
import type { MeetingNoteRow, ProjectPickerEntry, TaskNoteRow, VaultEntry } from "./types";

export interface ProjectTreeNode {
  project: ProjectPickerEntry;
  children: ProjectTreeNode[];
}

function normalizePath(path: string): string {
  return path.replace(/\\/g, "/").replace(/^\.\/|\/+$/g, "");
}

function within(path: string, root: string): boolean {
  return !!root && (path === root || path.startsWith(`${root}/`));
}

function projectForPath(path: string, projects: readonly ProjectPickerEntry[]): ProjectPickerEntry | undefined {
  let closest: ProjectPickerEntry | undefined;
  let longest = 0;
  for (const project of projects) {
    const root = normalizePath(project.path);
    if (root.length > longest && within(path, root)) {
      closest = project;
      longest = root.length;
    }
  }
  return closest;
}

export function buildProjectTree(projects: readonly ProjectPickerEntry[]): ProjectTreeNode[] {
  const nodes = new Map(projects.map((project) => [project.id, { project, children: [] } as ProjectTreeNode]));
  const roots: ProjectTreeNode[] = [];
  for (const node of nodes.values()) {
    const path = normalizePath(node.project.path);
    const separator = path.lastIndexOf("/");
    const parentPath = separator < 0 ? "" : path.slice(0, separator);
    const parent = projectForPath(parentPath, projects);
    const siblings = parent ? nodes.get(parent.id)?.children : roots;
    siblings?.push(node);
  }
  return roots;
}

export function resolveProjectOpenTasks(
  rows: readonly TaskNoteRow[],
  projects: readonly ProjectPickerEntry[],
  projectId: string,
  today?: string,
) {
  return createProjectTaskSelector(rows, projects, today)(projectId);
}

export function createProjectTaskSelector(
  rows: readonly TaskNoteRow[],
  projects: readonly ProjectPickerEntry[],
  today?: string,
) {
  const entries = resolveTaskEntryProjects(rowsToTaskEntries([...rows]), projects);
  return (projectId: string) => filterTasksByQuery(entries, "", {
    projects: [resolveTaskProject(projectId, projects).key], statuses: OPEN_TASK_STATUSES, today,
  });
}

interface ProjectSignals {
  deadlines: CatalogEntry[];
  approvals: CatalogEntry[];
  missingEvidenceLinks: CatalogEntry[];
}

function emptyProjectSignals(): ProjectSignals {
  return { deadlines: [], approvals: [], missingEvidenceLinks: [] };
}

export function indexProjectCatalogSignals(
  entries: readonly CatalogEntry[],
  projects: readonly ProjectPickerEntry[],
  today: string,
) {
  const index = new Map(projects.map((project) => [project.id, emptyProjectSignals()]));
  for (const entry of entries) {
    const owner = projectForPath(normalizePath(entry.path), projects)?.id ?? entry.business_unit;
    if (!owner) continue;
    const signals = index.get(owner);
    if (!signals) continue;
    if (entry.deadline && entry.deadline >= today && entry.kind !== "inbox-pending" && entry.kind !== "task-due") signals.deadlines.push(entry);
    if (entry.kind === "approval-in-flight") signals.approvals.push(entry);
    if (entry.kind === "evidence-unlinked") signals.missingEvidenceLinks.push(entry);
  }
  for (const { deadlines } of index.values()) {
    deadlines.sort((a, b) => (a.deadline ?? "").localeCompare(b.deadline ?? "") || a.path.localeCompare(b.path));
  }
  return (projectId: string) => index.get(projectId) ?? emptyProjectSignals();
}

export type ProjectDeadline =
  | { kind: "task"; path: string; title: string; date: string }
  | { kind: "document"; path: string; title: string; date: string };

export function upcomingProjectDeadlines(
  tasks: readonly TaskEntry[],
  documents: readonly CatalogEntry[],
  today: string,
): ProjectDeadline[] {
  const deadlines: ProjectDeadline[] = [];
  for (const task of tasks) {
    if (task.due && task.due >= today) {
      deadlines.push({ kind: "task", path: task.relPath, title: task.title, date: task.due });
    }
  }
  for (const document of documents) {
    if (document.deadline && document.deadline >= today) {
      deadlines.push({ kind: "document", path: document.path, title: document.title, date: document.deadline });
    }
  }
  return deadlines.sort((a, b) => a.date.localeCompare(b.date) || a.path.localeCompare(b.path));
}

export function projectCatalogSignals(
  entries: readonly CatalogEntry[],
  projects: readonly ProjectPickerEntry[],
  projectId: string,
  today: string,
) {
  return indexProjectCatalogSignals(entries, projects, today)(projectId);
}

export function recentProjectDocuments(
  entries: readonly VaultEntry[],
  projectPath: string,
  limit = 10,
): VaultEntry[] {
  const root = normalizePath(projectPath);
  return entries.filter((entry) => within(normalizePath(entry.relPath), root))
    .sort((a, b) => (b.updatedAt ?? "").localeCompare(a.updatedAt ?? "") || a.relPath.localeCompare(b.relPath))
    .slice(0, limit);
}

export function recentProjectMeetings(
  rows: readonly MeetingNoteRow[],
  projects: readonly ProjectPickerEntry[],
  project: ProjectPickerEntry,
  limit = 10,
) {
  const matching = rows.filter((row) => {
    const owner = projectForPath(normalizePath(row.relPath), projects);
    if (owner) return owner.id === project.id;
    const raw = row.frontmatter.projects ?? row.frontmatter.project;
    const values = Array.isArray(raw) ? raw : [raw];
    return values.some((value) => typeof value === "string" &&
      resolveTaskProject(value, projects).key === resolveTaskProject(project.id, projects).key);
  });
  return rowsToMeetingEntries(matching).slice(0, limit);
}
