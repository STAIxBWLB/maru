import { format } from "date-fns";
import { useEffect, useId, useMemo, useState } from "react";
import { scanTaskNotes } from "../../lib/api";
import {
  CATALOG_ATTENTION_SIGNALS,
  catalogScan,
  type CatalogAttentionKind,
  type CatalogScanReport,
} from "../../lib/catalog";
import { useTranslation } from "../../lib/i18n";
import {
  filterTasksByQuery,
  rowsToTaskEntries,
  taskScheduleFilters,
  type TaskAttentionFilter,
  type TaskEntry,
} from "../../lib/tasks";
import type { VaultEntry } from "../../lib/types";

export interface TodaySummaryLinks {
  listRows: number;
  recentEntries: readonly VaultEntry[];
  onOpenTaskFilter: (view: TaskAttentionFilter) => void;
  onOpenCatalogKind: (kind: CatalogAttentionKind) => void;
  onOpenDocument: (entry: VaultEntry) => void;
}

interface TodaySummaryHeaderProps extends TodaySummaryLinks {
  workPath: string | null;
  taskRoot: string | null;
  tasksEnabled: boolean;
  logicalDay?: string | null;
  refreshRequestEpoch?: number;
}

const TASK_ATTENTION = [
  { view: "today", labelKey: "today.summary.dueToday" },
  { view: "overdue", labelKey: "tasks.filter.overdue" },
  { view: "backlog", labelKey: "today.summary.waiting" },
] as const;

type Source<T> = { value: T; error?: never } | { error: string; value?: never };

export function TodaySummaryHeader({
  workPath,
  taskRoot,
  tasksEnabled,
  logicalDay,
  refreshRequestEpoch = 0,
  listRows,
  recentEntries,
  onOpenTaskFilter,
  onOpenCatalogKind,
  onOpenDocument,
}: TodaySummaryHeaderProps) {
  const { t } = useTranslation();
  const attentionId = useId();
  const recentId = useId();
  const [tasks, setTasks] = useState<Source<TaskEntry[]> | null>(null);
  const [catalog, setCatalog] = useState<Source<CatalogScanReport> | null>(null);
  const [retry, setRetry] = useState(0);
  const [initialRefreshEpoch] = useState(refreshRequestEpoch);
  const today = logicalDay ?? format(new Date(), "yyyy-MM-dd");

  useEffect(() => {
    if (!workPath || !tasksEnabled) return;
    let cancelled = false;
    void scanTaskNotes(workPath, taskRoot).then((rows) => {
      if (!cancelled) setTasks({ value: rowsToTaskEntries(rows) });
    }).catch((error: unknown) => {
      if (!cancelled) setTasks({ error: String(error) });
    });
    return () => { cancelled = true; };
  }, [workPath, taskRoot, tasksEnabled, refreshRequestEpoch, retry]);

  useEffect(() => {
    if (!workPath) return;
    let cancelled = false;
    void catalogScan(workPath, retry > 0 || refreshRequestEpoch > initialRefreshEpoch).then((report) => {
      if (!cancelled) setCatalog({ value: report });
    }).catch((error: unknown) => {
      if (!cancelled) setCatalog({ error: String(error) });
    });
    return () => { cancelled = true; };
  }, [workPath, refreshRequestEpoch, initialRefreshEpoch, retry]);

  const recents = recentEntries.slice(0, listRows);
  const taskEntries = tasks?.value;
  const taskChips = useMemo(() => taskEntries ? TASK_ATTENTION.map((item) => ({
    ...item,
    count: filterTasksByQuery(taskEntries, "", { ...taskScheduleFilters(item.view), today }).length,
  })) : [], [taskEntries, today]);
  const catalogReport = catalog?.value;
  const failed = (tasksEnabled && tasks?.error !== undefined) || catalog?.error !== undefined;

  return (
    <header className="today-summary">
      {workPath ? (
        <section aria-labelledby={attentionId}>
          <h2 id={attentionId}>{t("today.summary.attention")}</h2>
          <div className="today-summary-chips">
            {tasksEnabled ? taskChips.map(({ view, labelKey, count }) => (
              <button key={view} type="button" onClick={() => onOpenTaskFilter(view)}>
                {t(labelKey)} <strong>{count}</strong>
              </button>
            )) : null}
            {catalogReport ? CATALOG_ATTENTION_SIGNALS.map(({ kind, labelKey }) => (
              <button key={kind} type="button" onClick={() => onOpenCatalogKind(kind)}>
                {t(labelKey)} <strong>{catalogReport.by_kind[kind] ?? 0}</strong>
              </button>
            )) : null}
          </div>
          {failed ? (
            <div className="today-summary-status" role="status">
              {tasksEnabled && tasks?.error !== undefined ? (
                <p>{t("today.summary.tasksFailed", { reason: tasks.error })}</p>
              ) : null}
              {catalog?.error !== undefined ? <p>{t("today.summary.catalogFailed", { reason: catalog.error })}</p> : null}
              <button type="button" onClick={() => {
                setTasks(null);
                setCatalog(null);
                setRetry((value) => value + 1);
              }}>
                {t("today.summary.retry")}
              </button>
            </div>
          ) : null}
        </section>
      ) : null}
      <section aria-labelledby={recentId}>
        <h2 id={recentId}>{t("today.summary.recents")}</h2>
        {recents.length > 0 ? (
          <ul className="today-summary-recents">
            {recents.map((entry) => (
              <li key={entry.path}>
                <button title={entry.path} type="button" onClick={() => onOpenDocument(entry)}>
                  {entry.title}
                </button>
              </li>
            ))}
          </ul>
        ) : <p className="muted">{t("today.summary.noRecents")}</p>}
      </section>
    </header>
  );
}
