// M1 Operations Catalog client-side types + Tauri command wrappers.
// Phase 3 scaffold — Rust commands ship in W1, UI consumes here.

import { invoke } from "@tauri-apps/api/core";
import { invokeE2EOverride } from "./e2eInvoke";

const isTauri = () => typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);

export type DocCategory =
  | "formal-report"
  | "admin-approval"
  | "evidence-cert"
  | "operations";

export type CatalogItemKind =
  | "deadline-due"
  | "approval-in-flight"
  | "evidence-unlinked"
  | "inbox-pending"
  | "task-due";

export const CATALOG_ATTENTION_SIGNALS = [
  { kind: "deadline-due", labelKey: "catalog.column.deadlines" },
  { kind: "approval-in-flight", labelKey: "catalog.column.approvals" },
  { kind: "evidence-unlinked", labelKey: "catalog.column.evidence" },
] as const;

export type CatalogAttentionKind = (typeof CATALOG_ATTENTION_SIGNALS)[number]["kind"];

export interface CatalogEntry {
  path: string;
  kind: CatalogItemKind;
  title: string;
  business_unit: string | null;
  category: DocCategory | null;
  deadline: string | null;
  approval_status: string | null;
  evidence_kind: string | null;
  last_updated: string;
}

export interface CatalogScanReport {
  scanned_at: string;
  entries_count: number;
  by_kind: Record<string, number>;
  bus_seen: string[];
  warnings: string[];
  elapsed_ms: number;
}

export interface CatalogDrilldownResponse {
  frontmatter_yaml: string | null;
  manifest_yaml: string | null;
  readme_excerpt: string | null;
  related_paths: string[];
}

export async function catalogScan(
  workspaceRoot: string,
  forceRefresh = false,
): Promise<CatalogScanReport> {
  const req = { workspace_root: workspaceRoot, force_refresh: forceRefresh };
  // Browser e2e seam (null in the Tauri shell or without a registered
  // handler) — same pattern as the api.ts command wrappers.
  const override = await invokeE2EOverride<CatalogScanReport>("catalog_scan", { req });
  if (override !== null) return override;
  return invoke<CatalogScanReport>("catalog_scan", { req });
}

export interface CatalogQueryParams {
  workspaceRoot: string;
  businessUnit?: string;
  category?: DocCategory;
  kinds?: CatalogItemKind[];
  limit?: number;
  readOnlySnapshot?: boolean;
}

export async function catalogQuery(params: CatalogQueryParams): Promise<CatalogEntry[]> {
  const req = {
    workspace_root: params.workspaceRoot,
    business_unit: params.businessUnit,
    category: params.category,
    kinds: params.kinds,
    limit: params.limit,
    ...(params.readOnlySnapshot ? { read_only_snapshot: true } : {}),
  };
  const override = await invokeE2EOverride<CatalogEntry[]>("catalog_query", { req });
  if (override !== null) return override;
  // Browser build (pnpm dev / Playwright): no backend, so report an empty catalog.
  if (!isTauri()) return [];
  return invoke<CatalogEntry[]>("catalog_query", { req });
}

export async function catalogDrilldown(
  workspaceRoot: string,
  entryPath: string,
): Promise<CatalogDrilldownResponse> {
  return invoke<CatalogDrilldownResponse>("catalog_drilldown", {
    req: { workspace_root: workspaceRoot, entry_path: entryPath },
  });
}
