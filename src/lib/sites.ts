import { ACON_SITE_LAUNCH, LEGACY_ACON_SITE_LAUNCH, LOCAL_CONSOLE_PLACEHOLDER_URL } from "./siteLaunch";

// Pure helpers for Sites mode: registry document parsing, grouping,
// filtering, and native-webview visibility/bounds math.

export { ACON_SITE_LAUNCH } from "./siteLaunch";

// ── registry schema v2 (maru#667) ──

export type ExternalUiSourceKind = "family-tool" | "companion-web" | "workspace-site" | "external-web";
export type ExternalUiOpenPolicy = "embedded" | "system-browser" | "safari-passkey";
export type LauncherPresetId = "acon-local" | "ahub-all" | "ahub-workspace" | "vmem-ui";

export type ExternalUiConnection =
  | { kind: "static-url"; url: string; devUrl?: string | null; preferDev?: boolean }
  | { kind: "resident-loopback"; origin: string; route?: string | null; healthPath: "/healthz"; fallbackPreset?: LauncherPresetId | null }
  | { kind: "managed-launcher"; preset: LauncherPresetId; route?: string | null };

export const SITES_SCHEMA_VERSION = 2;
export const ACON_PROVIDER_KEY = "family:acon";
export const ACON_RESIDENT_CONNECTION: Extract<ExternalUiConnection, { kind: "resident-loopback" }> = {
  kind: "resident-loopback",
  origin: "http://127.0.0.1:8790",
  route: "/#/local/inbox",
  healthPath: "/healthz",
  fallbackPreset: "acon-local",
};

const SOURCE_KINDS: readonly ExternalUiSourceKind[] = ["family-tool", "companion-web", "workspace-site", "external-web"];
const OPEN_POLICIES: readonly ExternalUiOpenPolicy[] = ["embedded", "system-browser", "safari-passkey"];
const LAUNCHER_PRESETS: readonly LauncherPresetId[] = ["acon-local", "ahub-all", "ahub-workspace", "vmem-ui"];
const LEGACY_ACON_LAUNCHES = new Set([ACON_SITE_LAUNCH, LEGACY_ACON_SITE_LAUNCH]);

export interface SiteEntry {
  id: string;
  label: string;
  url: string;
  category: string | null;
  favicon: string | null;
  localPath: string | null;
  devUrl: string | null;
  order: number;
  createdAt: string | null;
  lastUsedAt: string | null;
  notes: string | null;
  /** Legacy launcher value derived for resident-loopback acon entries. Never written to disk. */
  launch?: string | null;
  connection?: ExternalUiConnection;
  openPolicy?: ExternalUiOpenPolicy;
  sourceKind?: ExternalUiSourceKind;
  providerKey?: string | null;
  pinned?: boolean;
}

export interface SitesDocument {
  version: 2;
  sites: SiteEntry[];
}

function readEnum<T extends string>(value: unknown, allowed: readonly T[]): T | undefined {
  return typeof value === "string" && (allowed as readonly string[]).includes(value) ? (value as T) : undefined;
}

function readConnection(value: unknown): ExternalUiConnection | undefined {
  if (!isRecord(value)) return undefined;
  const route = readString(value.route);
  switch (value.kind) {
    case "static-url": {
      const url = readString(value.url);
      if (!url) return undefined;
      return {
        kind: "static-url",
        url,
        ...(value.devUrl === undefined ? {} : { devUrl: readString(value.devUrl) }),
        ...(typeof value.preferDev === "boolean" ? { preferDev: value.preferDev } : {}),
      };
    }
    case "resident-loopback": {
      const origin = readString(value.origin);
      if (!origin) return undefined;
      const fallbackPreset = value.fallbackPreset === null ? null : readEnum(value.fallbackPreset, LAUNCHER_PRESETS);
      return {
        kind: "resident-loopback",
        origin,
        ...(value.route === undefined ? {} : { route }),
        healthPath: "/healthz",
        ...(fallbackPreset === undefined ? {} : { fallbackPreset }),
      };
    }
    case "managed-launcher": {
      const preset = readEnum(value.preset, LAUNCHER_PRESETS);
      if (!preset) return undefined;
      return { kind: "managed-launcher", preset, ...(value.route === undefined ? {} : { route }) };
    }
    default:
      return undefined;
  }
}

function isAconResident(connection: ExternalUiConnection | undefined): boolean {
  return connection?.kind === "resident-loopback" && connection.fallbackPreset === "acon-local";
}

export interface SiteCandidate {
  dirName: string;
  label: string;
  localPath: string;
  url: string | null;
  devUrl: string | null;
  source: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readString(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

function readNumber(value: unknown, fallback: number): number {
  const num = typeof value === "number" ? value : Number(value);
  return Number.isFinite(num) ? num : fallback;
}

export function newSiteId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `site-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

/** Tolerant parse of `{version, sites}` — garbage in, empty document out;
 *  rows missing a url are dropped, everything else gets defaults. */
export function parseSitesDocument(value: unknown): SitesDocument {
  if (!isRecord(value)) return { version: SITES_SCHEMA_VERSION, sites: [] };
  const rawSites = Array.isArray(value.sites) ? value.sites : [];
  const sites: SiteEntry[] = [];
  // Mirrors sites.rs: only one entry may hold the family:acon key.
  let aconKeyFree = !rawSites.some((raw) => isRecord(raw) && raw.providerKey === ACON_PROVIDER_KEY);
  for (const raw of rawSites) {
    if (!isRecord(raw)) continue;
    let connection = readConnection(raw.connection);
    const rawLaunch = typeof raw.launch === "string" ? raw.launch.trim() : raw.launch;
    const legacyAcon = typeof rawLaunch === "string" && LEGACY_ACON_LAUNCHES.has(rawLaunch);
    if (legacyAcon && !isAconResident(connection)) connection = { ...ACON_RESIDENT_CONNECTION };
    const aconResident = isAconResident(connection);
    const url =
      (connection?.kind === "static-url" ? connection.url : null) ??
      readString(raw.url) ??
      (connection?.kind === "resident-loopback" ? connection.origin + (connection.route ?? "") : null) ??
      (connection?.kind === "managed-launcher" ? LOCAL_CONSOLE_PLACEHOLDER_URL : null) ??
      (raw.launch || aconResident ? LOCAL_CONSOLE_PLACEHOLDER_URL : null);
    if (!url) continue;
    const devUrl = connection?.kind === "static-url" ? connection.devUrl ?? null : readString(raw.devUrl);
    if (!connection) connection = { kind: "static-url", url, ...(devUrl ? { devUrl } : {}) };
    const launch: string | null | undefined = aconResident && (raw.launch == null || legacyAcon)
      ? ACON_SITE_LAUNCH
      : raw.launch === undefined || raw.launch === null
        ? raw.launch
        : typeof raw.launch === "string" && raw.launch.trim()
          ? raw.launch
          : "invalid launch configuration";
    const sourceKind = readEnum(raw.sourceKind, SOURCE_KINDS) ?? (aconResident ? "family-tool" : "external-web");
    const providerKey = readString(raw.providerKey) ?? (legacyAcon && aconKeyFree ? ACON_PROVIDER_KEY : null);
    if (providerKey === ACON_PROVIDER_KEY) aconKeyFree = false;
    sites.push({
      id: readString(raw.id) ?? newSiteId(),
      label: readString(raw.label) ?? url,
      url,
      category: readString(raw.category),
      favicon: readString(raw.favicon),
      localPath: readString(raw.localPath),
      devUrl,
      order: readNumber(raw.order, sites.length),
      createdAt: readString(raw.createdAt),
      lastUsedAt: readString(raw.lastUsedAt),
      notes: typeof raw.notes === "string" && raw.notes.trim() ? raw.notes : null,
      ...(launch === undefined ? {} : { launch }),
      connection,
      openPolicy: readEnum(raw.openPolicy, OPEN_POLICIES) ?? "embedded",
      sourceKind,
      providerKey,
      ...(typeof raw.pinned === "boolean" ? { pinned: raw.pinned } : {}),
    });
  }
  return { version: SITES_SCHEMA_VERSION, sites: sortSites(sites) };
}

/** Disk shape of one entry. The editor still edits `url`/`devUrl`/`launch`,
 *  so the connection is re-derived from them here: an acon launch becomes
 *  the resident connection, a cleared launch falls back to static-url, and
 *  a static-url follows the edited url. Other connections are kept. An
 *  unrecognized launch string is passed through so Rust refuses it. */
function toDiskEntry(site: SiteEntry, aconKeyFree: boolean): Record<string, unknown> {
  const { launch, connection: current, ...rest } = site;
  const trimmedLaunch = typeof launch === "string" ? launch.trim() : null;
  let connection: ExternalUiConnection;
  if (trimmedLaunch && LEGACY_ACON_LAUNCHES.has(trimmedLaunch)) {
    connection = isAconResident(current) && current ? current : { ...ACON_RESIDENT_CONNECTION };
  } else if (current === undefined || (launch === null && isAconResident(current))) {
    connection = {
      kind: "static-url",
      url: site.url,
      ...(site.devUrl ? { devUrl: site.devUrl } : {}),
      ...(current?.kind === "static-url" && current.preferDev !== undefined ? { preferDev: current.preferDev } : {}),
    };
  } else {
    connection = current;
  }
  const entry: Record<string, unknown> = { ...rest, connection };
  if (trimmedLaunch && !LEGACY_ACON_LAUNCHES.has(trimmedLaunch)) entry.launch = launch;
  if (isAconResident(connection)) {
    entry.sourceKind = site.sourceKind ?? "family-tool";
    if (!site.providerKey && aconKeyFree) entry.providerKey = ACON_PROVIDER_KEY;
  } else if (launch === null && site.providerKey === ACON_PROVIDER_KEY) {
    // The entry stopped being the acon console; release its key.
    entry.providerKey = null;
    if (site.sourceKind === "family-tool") entry.sourceKind = "external-web";
  }
  return entry;
}

export function serializeSitesDocument(sites: SiteEntry[]): { version: 2; sites: Record<string, unknown>[] } {
  const sorted = sortSites(sites);
  let aconKeyFree = !sorted.some((site) => site.providerKey === ACON_PROVIDER_KEY && isAconResident(site.connection));
  const disk = sorted.map((site) => {
    const entry = toDiskEntry(site, aconKeyFree);
    if (entry.providerKey === ACON_PROVIDER_KEY) aconKeyFree = false;
    return entry;
  });
  return { version: SITES_SCHEMA_VERSION, sites: disk };
}

export function sortSites(sites: SiteEntry[]): SiteEntry[] {
  return [...sites].sort(
    (a, b) =>
      a.order - b.order || a.label.localeCompare(b.label) || a.id.localeCompare(b.id),
  );
}

export interface SiteCategoryGroup {
  /** null → uncategorized (always last); render label via i18n. */
  category: string | null;
  sites: SiteEntry[];
}

export function groupSitesByCategory(sites: SiteEntry[]): SiteCategoryGroup[] {
  const byCategory = new Map<string, SiteEntry[]>();
  const uncategorized: SiteEntry[] = [];
  for (const site of sortSites(sites)) {
    if (site.category === null) {
      uncategorized.push(site);
      continue;
    }
    const bucket = byCategory.get(site.category);
    if (bucket) bucket.push(site);
    else byCategory.set(site.category, [site]);
  }
  const groups: SiteCategoryGroup[] = [...byCategory.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([category, grouped]) => ({ category, sites: grouped }));
  if (uncategorized.length > 0) groups.push({ category: null, sites: uncategorized });
  return groups;
}

export function filterSitesByQuery(sites: SiteEntry[], query: string): SiteEntry[] {
  const q = query.trim().toLowerCase();
  if (!q) return sites;
  return sites.filter((site) =>
    [site.label, site.url, site.category ?? "", site.devUrl ?? "", site.notes ?? ""].some(
      (field) => field.toLowerCase().includes(q),
    ),
  );
}

export function faviconUrlFor(site: Pick<SiteEntry, "favicon" | "url" | "launch">): string | null {
  if (site.favicon) return site.favicon;
  if (site.launch != null) return null; // No probe of a launch-only placeholder.
  try {
    return `${new URL(site.url).origin}/favicon.ico`;
  } catch {
    return null;
  }
}

/** "example.com/x/" and "https://Example.com/x" compare equal. */
export function normalizeSiteUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const withScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed)
    ? trimmed
    : `https://${trimmed}`;
  try {
    const url = new URL(withScheme);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    const path = url.pathname.replace(/\/+$/, "");
    return `${url.protocol}//${url.host.toLowerCase()}${path}${url.search}`;
  } catch {
    return null;
  }
}

export function siteEntryUrl(site: Pick<SiteEntry, "url" | "connection">): string {
  const connection = site.connection;
  if (connection?.kind === "static-url") {
    return (connection.preferDev && connection.devUrl) || connection.url;
  }
  if (connection?.kind === "resident-loopback") {
    return connection.origin + (connection.route ?? "/");
  }
  return site.url;
}

export function isAconSite(site: Pick<SiteEntry, "connection" | "providerKey">): boolean {
  return site.providerKey === ACON_PROVIDER_KEY || isAconResident(site.connection);
}

function withMaruPalette(target: string): string {
  const hashIndex = target.indexOf("#");
  const base = hashIndex === -1 ? target : target.slice(0, hashIndex);
  const hash = hashIndex === -1 ? "" : target.slice(hashIndex);
  const queryIndex = base.indexOf("?");
  if (queryIndex !== -1 && new URLSearchParams(base.slice(queryIndex)).has("palette")) {
    return target;
  }
  const separator = queryIndex === -1 ? "?" : queryIndex === base.length - 1 ? "" : "&";
  return base + separator + "palette=maru" + hash;
}

export function resolveSiteEntry(
  site: Pick<SiteEntry, "url" | "connection" | "providerKey">,
): { url: string; connection?: ExternalUiConnection } {
  const url = siteEntryUrl(site);
  const { connection } = site;
  if (!isAconSite(site)) return { url, connection };
  if (!connection || connection.kind === "static-url") {
    return { url: withMaruPalette(url), connection };
  }
  const defaultRoute = connection.kind === "managed-launcher" && connection.preset === "acon-local"
    ? ACON_RESIDENT_CONNECTION.route ?? "/"
    : "/";
  const route = withMaruPalette(connection.route ?? defaultRoute);
  return {
    url: connection.kind === "resident-loopback" ? connection.origin + route : url,
    connection: { ...connection, route },
  };
}

export function findSiteBookmark(sites: readonly SiteEntry[], url: string, siteId: string | null): SiteEntry | undefined {
  const canonical = (value: string) => {
    try {
      return new URL(value).href;
    } catch {
      return value;
    }
  };
  const target = canonical(url);
  const matches = (site: SiteEntry) => canonical(site.url) === target || canonical(siteEntryUrl(site)) === target;
  return sites.find((site) => site.id === siteId && matches(site)) ?? sites.find(matches);
}

export function upsertSite(sites: SiteEntry[], entry: SiteEntry): SiteEntry[] {
  const index = sites.findIndex((site) => site.id === entry.id);
  if (index === -1) return sortSites([...sites, entry]);
  const next = [...sites];
  next[index] = entry;
  return sortSites(next);
}

/** Idempotent bulk-registration upsert: an entry with a `providerKey`
 *  replaces the existing entry with the same key (keeping its id, order,
 *  category, pin and usage so user arrangement survives a re-sync); an entry
 *  without one falls back to id matching. Repeated runs never duplicate. */
export function upsertSiteByProviderKey(sites: SiteEntry[], entry: SiteEntry): SiteEntry[] {
  const key = entry.providerKey?.trim() || null;
  if (!key) return upsertSite(sites, entry);
  const index = sites.findIndex((site) => site.providerKey === key);
  if (index === -1) return upsertSite(sites, { ...entry, providerKey: key });
  const existing = sites[index];
  const merged: SiteEntry = {
    ...entry,
    id: existing.id,
    order: existing.order,
    category: existing.category,
    createdAt: existing.createdAt ?? entry.createdAt,
    lastUsedAt: existing.lastUsedAt,
    notes: existing.notes ?? entry.notes,
    ...(existing.openPolicy !== undefined ? { openPolicy: existing.openPolicy } : {}),
    ...(existing.pinned !== undefined ? { pinned: existing.pinned } : {}),
    providerKey: key,
  };
  const next = sites.filter((site, i) => i === index || site.providerKey !== key);
  next[next.indexOf(existing)] = merged;
  return sortSites(next);
}

export function upsertSitesByProviderKey(sites: SiteEntry[], entries: SiteEntry[]): SiteEntry[] {
  return entries.reduce(upsertSiteByProviderKey, sites);
}

export function removeSite(sites: SiteEntry[], id: string): SiteEntry[] {
  return sites.filter((site) => site.id !== id);
}

/** Move `draggedId` to `targetId`'s slot and renumber `order` so the new
 *  sequence survives the sort in `sortSites`. Reordering across categories
 *  also adopts the target's category, which is how a drag between groups
 *  reads to the user. */
export function reorderSites(
  sites: SiteEntry[],
  draggedId: string,
  targetId: string,
): SiteEntry[] {
  const from = sites.findIndex((site) => site.id === draggedId);
  const to = sites.findIndex((site) => site.id === targetId);
  if (from === -1 || to === -1 || from === to) return sites;
  const next = [...sites];
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, { ...moved, category: sites[to].category });
  return next.map((site, index) => ({ ...site, order: index }));
}

export function touchSiteUsage(
  sites: SiteEntry[],
  id: string,
  when: Date = new Date(),
): SiteEntry[] {
  return sites.map((site) =>
    site.id === id ? { ...site, lastUsedAt: when.toISOString() } : site,
  );
}

export function nextSiteOrder(sites: SiteEntry[]): number {
  return sites.reduce((max, site) => Math.max(max, site.order), -1) + 1;
}

// ── auto-import candidates ──

export function parseSiteCandidates(value: unknown): SiteCandidate[] {
  if (!Array.isArray(value)) return [];
  const candidates: SiteCandidate[] = [];
  for (const raw of value) {
    if (!isRecord(raw)) continue;
    const dirName = readString(raw.dirName);
    const localPath = readString(raw.localPath);
    if (!dirName || !localPath) continue;
    candidates.push({
      dirName,
      label: readString(raw.label) ?? dirName,
      localPath,
      url: readString(raw.url),
      devUrl: readString(raw.devUrl),
      source: readString(raw.source) ?? "scan",
    });
  }
  return candidates;
}

export function candidateToSite(
  candidate: SiteCandidate,
  overrides: { label?: string; url?: string },
  order: number,
): SiteEntry | null {
  const url = normalizeSiteUrl(overrides.url ?? candidate.url ?? candidate.devUrl ?? "");
  if (!url) return null;
  return {
    id: newSiteId(),
    label: (overrides.label ?? candidate.label).trim() || candidate.dirName,
    url,
    category: null,
    favicon: null,
    localPath: candidate.localPath,
    devUrl: candidate.devUrl,
    order,
    createdAt: new Date().toISOString(),
    lastUsedAt: null,
    notes: null,
  };
}

// ── native webview visibility / bounds math ──

export interface SiteViewBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export const MIN_SITE_VIEW_SIZE = 2;

/** Rounded logical-px bounds from a DOMRect, or null when the placeholder is
 *  collapsed (display:none under terminal-maximized → 0×0 rect). */
export function siteViewBoundsFromRect(rect: {
  x: number;
  y: number;
  width: number;
  height: number;
}): SiteViewBounds | null {
  if (rect.width < MIN_SITE_VIEW_SIZE || rect.height < MIN_SITE_VIEW_SIZE) return null;
  return {
    x: Math.round(rect.x),
    y: Math.round(rect.y),
    width: Math.round(rect.width),
    height: Math.round(rect.height),
  };
}

/** Single source of truth for "should the native webview be visible". */
export function shouldShowSiteView(args: {
  hasActiveSite: boolean;
  overlayOpen: boolean;
  localDialogOpen: boolean;
}): boolean {
  return args.hasActiveSite && !args.overlayOpen && !args.localDialogOpen;
}
