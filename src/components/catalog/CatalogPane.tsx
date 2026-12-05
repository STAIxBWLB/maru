// M1 Operations Catalog UI pane.
// Spec: plan §M1 — 3-column layout (마감 임박 / 결재 진행 / 미연결 증빙).
//
// W1: render skeleton.
// W3: load entries via Tauri commands.
// W4: drilldown dialog + notify watcher auto-refresh.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  CatalogAttentionKind,
  CatalogEntry,
  CatalogItemKind,
  CatalogScanReport,
  DocCategory,
} from "../../lib/catalog";
import { catalogQuery, catalogScan } from "../../lib/catalog";
import { useTranslation } from "../../lib/i18n";
import {
  CompactSelect,
  EmptyState,
  ModeHeader,
  SegmentedControl,
  StatusBanner,
} from "../ui/ModeChrome";
import { DrilldownDialog } from "./DrilldownDialog";

interface CatalogPaneProps {
  workspaceRoot: string | null;
  onReveal?: (path: string) => void;
  signal?: CatalogAttentionKind;
  onOpenProjects?: () => void;
}

const ALL_CATEGORIES: { value: DocCategory | "all"; labelKey: string }[] = [
  { value: "all", labelKey: "catalog.category.all" },
  { value: "formal-report", labelKey: "catalog.category.formalReport" },
  { value: "admin-approval", labelKey: "catalog.category.adminApproval" },
  { value: "evidence-cert", labelKey: "catalog.category.evidenceCert" },
  { value: "operations", labelKey: "catalog.category.operations" },
];

export function CatalogPane({ workspaceRoot, onReveal, signal, onOpenProjects }: CatalogPaneProps) {
  const { t } = useTranslation();
  const [report, setReport] = useState<CatalogScanReport | null>(null);
  const [entries, setEntries] = useState<CatalogEntry[]>([]);
  const [selectedBu, setSelectedBu] = useState<string>("all");
  const [selectedCategory, setSelectedCategory] = useState<DocCategory | "all">("all");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [drilldownEntry, setDrilldownEntry] = useState<CatalogEntry | null>(null);
  const refreshTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const refresh = useCallback(
    async (force = false): Promise<void> => {
      if (!workspaceRoot) return;
      setLoading(true);
      setError(null);
      try {
        const report = await catalogScan(workspaceRoot, force);
        setReport(report);
        const list = await catalogQuery({ workspaceRoot, kinds: signal ? [signal] : undefined });
        setEntries(list);
      } catch (e) {
        setError(String(e));
      } finally {
        setLoading(false);
      }
    },
    [signal, workspaceRoot],
  );

  useEffect(() => {
    if (!workspaceRoot) return;
    let cancelled = false;
    void refresh(false).catch(() => {
      /* refresh sets error */
    });
    // Start the notify watcher; debounce-coalesced refreshes hop through
    // catalog://refresh and we re-run the cheap query.
    void invoke<boolean>("catalog_watcher_start", { workspaceRoot }).catch((err) => {
      // Watcher failures are non-fatal; UI still works via manual refresh.
      console.warn("catalog_watcher_start failed", err);
    });

    const unlistenPromise = listen("catalog://refresh", () => {
      if (cancelled) return;
      // Debounce front-end so a burst of fs events results in one scan call.
      if (refreshTimerRef.current) clearTimeout(refreshTimerRef.current);
      refreshTimerRef.current = setTimeout(() => {
        // The watcher fired because the workspace changed, so this must rescan
        // rather than accept the cached index. Bursts are already coalesced by
        // the backend debounce and the 300ms timer above.
        void refresh(true).catch(() => {
          /* swallowed; reporter already set */
        });
      }, 300);
    }).catch(() => undefined);

    return () => {
      cancelled = true;
      if (refreshTimerRef.current) clearTimeout(refreshTimerRef.current);
      void invoke("catalog_watcher_stop").catch(() => undefined);
      void unlistenPromise.then((un) => un?.()).catch(() => undefined);
    };
  }, [workspaceRoot, refresh]);

  const filtered = useMemo(() => {
    return entries.filter((e) => {
      if (signal && e.kind !== signal) return false;
      if (selectedBu !== "all" && e.business_unit !== selectedBu) return false;
      if (selectedCategory !== "all" && e.category !== selectedCategory) return false;
      return true;
    });
  }, [entries, selectedBu, selectedCategory, signal]);

  const columns = [
    { kind: "deadline-due", title: "catalog.column.deadlines", entries: filtered.filter((e) => e.kind === "deadline-due" || e.kind === "task-due") },
    { kind: "approval-in-flight", title: "catalog.column.approvals", entries: filtered.filter((e) => e.kind === "approval-in-flight") },
    { kind: "evidence-unlinked", title: "catalog.column.evidence", entries: filtered.filter((e) => e.kind === "evidence-unlinked" || e.kind === "inbox-pending") },
  ] as const;

  if (!workspaceRoot) {
    return (
      <div className="catalog-pane catalog-pane--empty">
        <EmptyState title={t("catalog.noWorkspace")} />
      </div>
    );
  }

  return (
    <div className="catalog-pane">
      <ModeHeader
        className="catalog-pane__topbar"
        title={t("catalog.title")}
        actions={(
          <div className="catalog-pane__filters">
            {onOpenProjects ? (
              <button type="button" className="secondary-button" onClick={onOpenProjects}>
                {t("mode.catalog")}
              </button>
            ) : null}
            <CompactSelect
            value={selectedBu}
            onChange={(e) => setSelectedBu(e.target.value)}
            aria-label={t("catalog.bu.selectAria")}
            >
              <option value="all">{t("catalog.bu.all")}</option>
              {(report?.bus_seen ?? []).map((bu) => (
                <option key={bu} value={bu}>
                  {bu}
                </option>
              ))}
            </CompactSelect>
            <SegmentedControl
              className="catalog-pane__category-chips"
              value={selectedCategory}
              label={t("catalog.title")}
              options={ALL_CATEGORIES.map((category) => ({
                value: category.value,
                label: t(category.labelKey),
              }))}
              onChange={setSelectedCategory}
            />
          </div>
        )}
      />

      {loading && (
        <StatusBanner className="catalog-pane__status">
          {t("catalog.loading")}
        </StatusBanner>
      )}
      {error && (
        <StatusBanner className="catalog-pane__error" tone="danger">
          {t("catalog.error", { message: error })}
        </StatusBanner>
      )}

      <div className={signal ? "catalog-pane__columns catalog-pane__columns--signal" : "catalog-pane__columns"}>
        {columns.filter((column) => !signal || signal === column.kind).map((column) => (
          <CatalogColumn
            key={column.kind}
            title={t(column.title)}
            entries={column.entries}
            kind={column.kind}
            onSelect={setDrilldownEntry}
          />
        ))}
      </div>

      {report && (
        <footer className="catalog-pane__footer">
          {t("catalog.footer.summary", {
            time: report.scanned_at,
            count: report.entries_count,
            buCount: report.bus_seen.length,
          })}
          {report.warnings.length > 0 && (
            <span className="catalog-pane__warnings">
              {" "}
              {t("catalog.footer.warnings", { count: report.warnings.length })}
            </span>
          )}
        </footer>
      )}

      <DrilldownDialog
        workspaceRoot={workspaceRoot}
        entry={drilldownEntry}
        onClose={() => setDrilldownEntry(null)}
        onReveal={onReveal}
      />
    </div>
  );
}

interface CatalogColumnProps {
  title: string;
  entries: CatalogEntry[];
  kind: CatalogItemKind;
  onSelect: (entry: CatalogEntry) => void;
}

function CatalogColumn({ title, entries, kind: _kind, onSelect }: CatalogColumnProps) {
  const { t } = useTranslation();
  return (
    <section className="catalog-column">
      <h3>
        {title} <span className="catalog-column__count">({entries.length})</span>
      </h3>
      {entries.length === 0 ? (
        <p className="catalog-column__empty">{t("catalog.column.empty")}</p>
      ) : (
        <ul className="catalog-column__list">
          {entries.map((e) => (
            <li key={e.path} className="catalog-entry">
              <button
                type="button"
                className="catalog-entry__button"
                onClick={() => onSelect(e)}
                aria-label={t("catalog.entry.detailAria", { title: e.title || e.path })}
              >
                <div className="catalog-entry__title" title={e.title || e.path}>
                  {e.title || e.path}
                </div>
                <div className="catalog-entry__meta">
                  {e.business_unit && (
                    <span className="catalog-entry__bu">{e.business_unit}</span>
                  )}
                  {e.deadline && <span className="catalog-entry__deadline">~{e.deadline}</span>}
                  {e.approval_status && (
                    <span className="catalog-entry__status">{e.approval_status}</span>
                  )}
                  {e.evidence_kind && (
                    <span className="catalog-entry__evidence">{e.evidence_kind}</span>
                  )}
                </div>
                <div className="catalog-entry__path" title={e.path}>
                  {e.path}
                </div>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
