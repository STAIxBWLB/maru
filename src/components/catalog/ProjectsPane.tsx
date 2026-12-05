import { useEffect, useMemo, useState } from "react";
import { scanProjectActivity, scanTaskNotes } from "../../lib/api";
import { catalogQuery } from "../../lib/catalog";
import { useTranslation } from "../../lib/i18n";
import { listWorkspaceProjects } from "../../lib/maruDir";
import type { ProjectTarget } from "../../lib/projectNavigation";
import {
  buildProjectTree,
  indexProjectCatalogSignals,
  recentProjectDocuments,
  createProjectTaskSelector,
  upcomingProjectDeadlines,
  type ProjectTreeNode,
} from "../../lib/projectsView";
import type { VaultEntry } from "../../lib/types";
import { Button } from "../ui/Button";
import { TextInput } from "../ui/Field";
import { CompactSelect, EmptyState, ModeHeader, ModeToolbar, StatusBanner } from "../ui/ModeChrome";
import "./projects.css";

export interface ProjectsPaneProps {
  workspaceRoot: string | null;
  entries: VaultEntry[];
  taskRoot?: string | null;
  onOpen?: (target: ProjectTarget) => void;
}

type Resource<T> = { value: T; error?: undefined } | { value?: undefined; error: string } | undefined;

function useProjectResource<T>(root: string | null, read: (root: string) => Promise<T>, refresh: number): Resource<T> {
  const [result, setResult] = useState<{ root: string; resource: Resource<T> }>();
  useEffect(() => {
    if (!root) return;
    let active = true;
    void read(root).then(
      (value) => { if (active) setResult({ root, resource: { value } }); },
      (error: unknown) => {
        if (active) setResult({ root, resource: { error: error instanceof Error ? error.message : String(error) } });
      },
    );
    return () => { active = false; };
  }, [root, read, refresh]);
  return result?.root === root ? result.resource : undefined;
}

const readProjects = (root: string) => listWorkspaceProjects(root, true);
const readActivity = (root: string) => scanProjectActivity(root, null, true);
const readSignals = (root: string) => catalogQuery({
  workspaceRoot: root, readOnlySnapshot: true, limit: 0,
  kinds: ["approval-in-flight", "deadline-due", "evidence-unlinked"],
});

export function ProjectsPane(props: ProjectsPaneProps) {
  return <ProjectsWorkspace key={props.workspaceRoot} {...props} />;
}

function ProjectsWorkspace({ workspaceRoot, entries, taskRoot, onOpen }: ProjectsPaneProps) {
  const { t } = useTranslation();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("");
  const [refresh, setRefresh] = useState(0);
  const projects = useProjectResource(workspaceRoot, readProjects, refresh);
  const taskLoader = useMemo(() => (root: string) => scanTaskNotes(root, taskRoot), [taskRoot]);
  const tasks = useProjectResource(workspaceRoot, taskLoader, refresh);
  const activity = useProjectResource(workspaceRoot, readActivity, refresh);
  const signals = useProjectResource(workspaceRoot, readSignals, refresh);
  const registry = projects?.value;
  const today = localDay();
  const tree = useMemo(() => buildProjectTree(registry ?? []), [registry]);
  const terms = query.trim().toLocaleLowerCase();
  const matches = (node: ProjectTreeNode) => (!status || node.project.status === status) &&
    (!terms || [node.project.name, node.project.id, node.project.path].some((text) => text.toLocaleLowerCase().includes(terms)));
  const visible = (node: ProjectTreeNode): boolean => matches(node) || node.children.some(visible);
  const visibleProjects = registry?.filter((project) => matches({ project, children: [] })) ?? [];
  const selected = visibleProjects.find(({ id }) => id === selectedId) ?? visibleProjects[0];
  const projectTaskRows = useMemo(() => createProjectTaskSelector(tasks?.value ?? [], registry ?? [], today), [tasks, registry, today]);
  const projectSignals = useMemo(() => indexProjectCatalogSignals(signals?.value ?? [], registry ?? [], today), [signals, registry, today]);
  const projectActivity = (id: string) => activity?.value?.rows.find((row) => row.id === id);

  const renderNode = (node: ProjectTreeNode) => {
    if (!visible(node)) return null;
    const { project, children } = node;
    const current = projectActivity(project.id);
    const openTasks = projectTaskRows(project.id);
    const deadline = upcomingProjectDeadlines(openTasks, projectSignals(project.id).deadlines, today)[0]?.date;
    return (
      <li key={project.id}>
        <button type="button" aria-current={project.id === selected?.id || undefined}
          disabled={!matches(node)} onClick={() => setSelectedId(project.id)}>
          <span className="projects-row-main">
            <strong>{project.name}</strong>
            <span className={`projects-status-chip ${statusTone(project.status)}`}>{project.status}</span>
          </span>
          <span className="projects-row-meta">
            {tasks?.value && <span className="projects-row-count">{t("projects.openCount", { count: openTasks.length })}</span>}
            {deadline && <time dateTime={deadline}>{deadline}</time>}
            {current?.lastActivityAt && <time dateTime={current.lastActivityAt}>{current.lastActivityAt.slice(0, 10)}</time>}
          </span>
        </button>
        {children.some(visible) && <ul>{children.map(renderNode)}</ul>}
      </li>
    );
  };

  const fileTarget = (relPath: string): ProjectTarget => {
    const entry = entries.find((candidate) => candidate.relPath === relPath);
    return entry ? { mode: "pkm", entry } : { mode: "files", relPath };
  };
  const selectedSignals = selected ? projectSignals(selected.id) : null;
  const selectedTasks = selected ? projectTaskRows(selected.id) : [];
  const selectedActivity = selected ? projectActivity(selected.id) : null;
  const loadErrors = [tasks?.error, activity?.error, signals?.error].filter((error): error is string => Boolean(error));
  return (
    <section className="catalog-pane projects-pane">
      <ModeHeader className="projects-header" title={t("mode.catalog")}
        actions={workspaceRoot ? <Button size="sm" onClick={() => setRefresh((value) => value + 1)}>{t("projects.refresh")}</Button> : null} />
      {!workspaceRoot ? <EmptyState className="projects-empty" title={t("catalog.noWorkspace")} />
        : !projects ? <EmptyState className="projects-empty" role="status" title={t("projects.loading")} />
        : projects.error ? <div className="projects-empty"><StatusBanner tone="danger">{t("projects.error", { error: projects.error })}</StatusBanner></div>
        : !registry?.length ? <EmptyState className="projects-empty" title={t("projects.noRegistry")} />
        : <div className="projects-body">
          <aside className="projects-list">
            <ModeToolbar className="projects-toolbar">
              <TextInput type="search" aria-label={t("projects.search")} placeholder={t("projects.search")}
                value={query} onChange={(event) => setQuery(event.target.value)} />
              <CompactSelect aria-label={t("projects.status")} value={status} onChange={(event) => setStatus(event.target.value)}>
                <option value="">{t("projects.allStatuses")}</option>
                {[...new Set(registry.map((project) => project.status))].sort().map((value) => <option key={value}>{value}</option>)}
              </CompactSelect>
            </ModeToolbar>
            <ul className="projects-tree">{tree.map(renderNode)}</ul>
            {!selected && <EmptyState title={t("projects.noMatches")} />}
          </aside>
          {selected && selectedSignals && (
            <article className="projects-detail" aria-label={selected.name}>
              <header className="projects-detail-header">
                <h3>{selected.name}</h3>
                <span className={`projects-status-chip ${statusTone(selected.status)}`}>{selected.status}</span>
                <p className="projects-detail-path">{selected.path}</p>
                {(selectedActivity?.lastActivityAt || selectedActivity?.lastMeetingDay) && (
                  <p className="projects-detail-meta">
                    {selectedActivity?.lastActivityAt && <span>{t("projects.lastActivity", { date: selectedActivity.lastActivityAt.slice(0, 10) })}</span>}
                    {selectedActivity?.lastMeetingDay && <span>{t("projects.lastMeeting", { date: selectedActivity.lastMeetingDay })}</span>}
                  </p>
                )}
              </header>
              {loadErrors.length > 0 && (
                <StatusBanner tone="danger">{t("projects.error", { error: [...new Set(loadErrors)].join("; ") })}</StatusBanner>
              )}
              <div className="projects-sections">
              <ProjectSection title={t("projects.tasks")} resource={tasks}
                rows={selectedTasks.map((row) => ({
                  id: row.relPath, title: row.title, detail: row.due,
                  target: { mode: "tasks", relPath: row.relPath },
                }))} onOpen={onOpen} />
              <ProjectSection title={t("projects.deadlines")} resource={signals ?? tasks}
                rows={upcomingProjectDeadlines(selectedTasks, selectedSignals.deadlines, today).map((row) => ({
                  id: `${row.kind}:${row.path}`, title: row.title, detail: row.date,
                  target: row.kind === "task" ? { mode: "tasks", relPath: row.path } : fileTarget(row.path),
                }))} onOpen={onOpen} />
              <ProjectSection title={t("projects.approvals")} resource={signals}
                rows={selectedSignals.approvals.map((row) => ({ id: row.path, title: row.title, detail: row.approval_status, target: fileTarget(row.path) }))} onOpen={onOpen} />
              <ProjectSection title={t("projects.evidence")} resource={signals}
                rows={selectedSignals.missingEvidenceLinks.map((row) => ({ id: row.path, title: row.title, target: fileTarget(row.path) }))} onOpen={onOpen} />
              <ProjectSection title={t("projects.meetings")} resource={activity}
                rows={(selectedActivity?.recentMeetings ?? []).map((row) => ({
                  id: row.relPath, title: row.title, detail: row.day, target: { mode: "meetings", relPath: row.relPath },
                }))} onOpen={onOpen} />
              <ProjectSection title={t("projects.documents")} resource={{ value: entries }}
                rows={recentProjectDocuments(entries, selected.path).map((entry) => ({
                  id: entry.relPath, title: entry.title, detail: entry.updatedAt?.slice(0, 10), target: { mode: "pkm", entry },
                }))} onOpen={onOpen} />
              </div>
            </article>
          )}
        </div>}
    </section>
  );
}

/** Maps a registry status to an existing semantic chip tone. */
function statusTone(status: string): string {
  if (status === "active") return "is-active";
  if (status === "paused" || status === "on-hold" || status === "hold") return "is-paused";
  return "is-neutral";
}

interface DetailRow {
  id: string;
  title: string;
  detail?: string | null;
  target: ProjectTarget;
}
function ProjectSection({ title, rows, resource, onOpen }: {
  title: string; rows: DetailRow[]; resource: Resource<unknown>; onOpen?: (target: ProjectTarget) => void;
}) {
  const { t } = useTranslation();
  return (
    <section className="projects-section" aria-label={title}>
      <h4>
        <span>{title}</span>
        {resource?.value !== undefined && <span className="projects-section-count">{rows.length}</span>}
      </h4>
      {!resource ? <EmptyState className="projects-section-empty" role="status" title={t("projects.loading")} />
        : resource.error ? null
        : !rows.length ? <EmptyState className="projects-section-empty" title={t("projects.noItems")} /> : null}
      {rows.length > 0 && <ul>{rows.map((row) => <li key={row.id}>
          <button type="button" className="projects-item" onClick={() => onOpen?.(row.target)}>
            <span>{row.title}</span>{row.detail && <small>{row.detail}</small>}
          </button>
        </li>)}</ul>}
    </section>
  );
}

function localDay() {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
}
