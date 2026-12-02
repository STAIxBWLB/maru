import type { CatalogEntry } from "./catalog";
import { resolveTaskProject } from "./taskProjectLabels";
import { filterTasksByQuery, OPEN_TASK_STATUSES, resolveTaskEntryProjects, rowsToTaskEntries } from "./tasks";
import type { ProjectPickerEntry, TaskNoteRow, VaultEntry } from "./types";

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
  const projectKey = resolveTaskProject(projectId, projects).key;
  const entries = resolveTaskEntryProjects(rowsToTaskEntries([...rows]), projects);
  return filterTasksByQuery(entries, "", { projects: [projectKey], statuses: OPEN_TASK_STATUSES, today });
}

export function projectCatalogSignals(
  entries: readonly CatalogEntry[],
  projects: readonly ProjectPickerEntry[],
  projectId: string,
  today: string,
) {
  const matching = entries.filter((entry) => {
    const owner = projectForPath(normalizePath(entry.path), projects);
    return owner ? owner.id === projectId : entry.business_unit === projectId;
  });
  return {
    deadlines: matching.filter((entry) => entry.deadline && entry.deadline >= today)
      .sort((a, b) => (a.deadline ?? "").localeCompare(b.deadline ?? "") || a.path.localeCompare(b.path)),
    approvals: matching.filter((entry) => entry.kind === "approval-in-flight"),
    missingEvidenceLinks: matching.filter((entry) => entry.kind === "evidence-unlinked"),
  };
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
