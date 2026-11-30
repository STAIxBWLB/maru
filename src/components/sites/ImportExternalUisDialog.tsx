import * as Tabs from "@radix-ui/react-tabs";
import { familyToolsStatus, type FamilyUiCandidate } from "../../lib/familyTools";
import { LOCAL_CONSOLE_PLACEHOLDER_URL } from "../../lib/siteLaunch";
import { Loader2, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { scanWorkSites } from "../../lib/maruDir";
import { useTranslation } from "../../lib/i18n";
import {
  ACON_RESIDENT_CONNECTION,
  candidateToSite,
  newSiteId,
  normalizeSiteUrl,
  parseSiteCandidates,
  type SiteCandidate,
  type SiteEntry,
} from "../../lib/sites";
import { Button } from "../ui/Button";
import {
  DialogSurface,
  DialogSurfaceClose,
  DialogSurfaceTitle,
} from "../ui/DialogSurface";

const DEFAULT_SCAN_DIR = "~/workspace/work/sites";
const COMPANION_SCAN_DIR = "~/workspace/work/dev";

function providerKeyForPath(path: string): string {
  return `workspace:${path}`;
}

function familyCandidateToSite(candidate: FamilyUiCandidate, order: number): SiteEntry {
  const url = candidate.connection.kind === "resident-loopback"
    ? candidate.connection.origin + (candidate.connection.route ?? "/")
    : LOCAL_CONSOLE_PLACEHOLDER_URL;
  return {
    id: newSiteId(),
    label: candidate.label,
    url,
    devUrl: null,
    category: null,
    favicon: null,
    localPath: null,
    order,
    createdAt: new Date().toISOString(),
    lastUsedAt: null,
    notes: null,
    connection: candidate.connection,
    openPolicy: "embedded",
    sourceKind: "family-tool",
    providerKey: candidate.providerKey,
  };
}

interface CandidateRow {
  candidate: SiteCandidate;
  selected: boolean;
  label: string;
  url: string;
  alreadyAdded: boolean;
  sourceKind: "workspace-site" | "companion-web";
}

interface ImportExternalUisDialogProps {
  open: boolean;
  existingSites: SiteEntry[];
  nextOrder: number;
  onClose: () => void;
  onImport: (entries: SiteEntry[]) => void;
}

export function ImportExternalUisDialog({
  open,
  existingSites,
  nextOrder,
  onClose,
  onImport,
}: ImportExternalUisDialogProps) {
  const { t } = useTranslation();
  const [source, setSource] = useState("workspace");
  const [familyRows, setFamilyRows] = useState<FamilyUiCandidate[]>([]);
  const [selectedFamily, setSelectedFamily] = useState<Set<string>>(new Set());
  const [familyLoading, setFamilyLoading] = useState(false);
  const [familyLoaded, setFamilyLoaded] = useState(false);
  const [familyError, setFamilyError] = useState<string | null>(null);
  const [dir, setDir] = useState(DEFAULT_SCAN_DIR);
  const [scanning, setScanning] = useState(false);
  const [scanned, setScanned] = useState(false);
  const [rows, setRows] = useState<CandidateRow[]>([]);
  const scanGeneration = useRef(0);
  const [error, setError] = useState<string | null>(null);

  const existingUrls = useMemo(() => {
    const urls = new Set<string>();
    for (const site of existingSites) {
      const normalized = normalizeSiteUrl(site.url);
      if (normalized && !site.providerKey && !site.launch && site.connection?.kind !== "managed-launcher") urls.add(normalized);
    }
    return urls;
  }, [existingSites]);

  useEffect(() => {
    if (open) return;
    scanGeneration.current++;
    setSource("workspace");
    setFamilyLoaded(false);
    setScanning(false);
    setRows([]);
    setScanned(false);
    setError(null);
  }, [open]);

  useEffect(() => {
    if (!open || source !== "family") return;
    let active = true;
    setFamilyLoading(true);
    setFamilyLoaded(false);
    setFamilyError(null);
    void familyToolsStatus().then((tools) => {
      if (!active) return;
      const legacyInbox = existingSites.some((site) => site.providerKey === "family:acon"
        && site.connection?.kind === "resident-loopback"
        && site.connection.origin === ACON_RESIDENT_CONNECTION.origin
        && site.connection.route === ACON_RESIDENT_CONNECTION.route);
      const candidates = tools.flatMap((tool) => tool.uiCandidates ?? []).map((candidate) =>
        legacyInbox && candidate.providerKey === "family:acon:inbox"
          ? { ...candidate, providerKey: "family:acon" }
          : candidate,
      );
      setFamilyRows(candidates);
      setSelectedFamily(new Set(candidates.map((candidate) => candidate.providerKey)));
      setFamilyLoaded(true);
    }).catch((cause: unknown) => {
      if (active) setFamilyError(String(cause));
    }).finally(() => {
      if (active) setFamilyLoading(false);
    });
    return () => { active = false; };
  }, [existingSites, open, source]);

  const scan = async () => {
    const generation = ++scanGeneration.current;
    setScanning(true);
    setError(null);
    try {
      const path = dir.trim();
      const roots = path === DEFAULT_SCAN_DIR ? [path, COMPANION_SCAN_DIR] : [path];
      const results = await Promise.allSettled(roots.map(scanWorkSites));
      if (generation !== scanGeneration.current) return;
      const candidates: CandidateRow[] = [];
      for (const [index, result] of results.entries()) {
        if (result.status === "rejected") {
          setError(String(result.reason));
          continue;
        }
        for (const candidate of parseSiteCandidates(result.value)) {
          const url = candidate.url ?? candidate.devUrl ?? "";
          const normalized = normalizeSiteUrl(url);
          if (index === 1 && !normalized) continue;
          const alreadyAdded = normalized !== null && existingUrls.has(normalized);
          const existing = existingSites.find((site) => site.providerKey === providerKeyForPath(candidate.localPath));
          candidates.push({
            candidate,
            selected: !alreadyAdded && normalized !== null,
            label: existing?.label ?? candidate.label,
            url,
            alreadyAdded,
            sourceKind: index === 0 ? "workspace-site" : "companion-web",
          });
        }
      }
      setRows(candidates);
      setScanned(true);
    } finally {
      if (generation === scanGeneration.current) setScanning(false);
    }
  };

  const updateRow = (index: number, patch: Partial<CandidateRow>) => {
    setRows((current) =>
      current.map((row, i) => (i === index ? { ...row, ...patch } : row)),
    );
  };

  const selectedRows = rows.filter(
    (row) => row.selected && !row.alreadyAdded && normalizeSiteUrl(row.url) !== null,
  );

  const count = source === "family" ? (familyLoaded ? selectedFamily.size : 0) : selectedRows.length;

  const submit = () => {
    let order = nextOrder;
    if (source === "family") {
      onImport(familyRows.filter((candidate) => selectedFamily.has(candidate.providerKey))
        .map((candidate, index) => familyCandidateToSite({
          ...candidate,
          label: existingSites.find((site) => site.providerKey === candidate.providerKey)?.label ?? candidate.label,
        }, nextOrder + index)));
      onClose();
      return;
    }
    const entries: SiteEntry[] = [];
    for (const row of selectedRows) {
      const entry = candidateToSite(row.candidate, { label: row.label, url: row.url }, order);
      if (entry) {
        const providerKey = providerKeyForPath(row.candidate.localPath);
        const previous = existingSites.find((site) => site.providerKey === providerKey)?.connection;
        entries.push({
          ...entry,
          sourceKind: row.sourceKind,
          providerKey,
          connection: {
            kind: "static-url",
            url: entry.url,
            devUrl: entry.devUrl,
            ...(previous?.kind === "static-url" && previous.preferDev && entry.devUrl ? { preferDev: true } : {}),
          },
        });
        order += 1;
      }
    }
    if (entries.length > 0) onImport(entries);
    onClose();
  };

  return (
    <DialogSurface
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
      className="sites-import-dialog task-new-dialog"
    >
        <header>
          <div>
            <DialogSurfaceTitle>{t("sites.import.title")}</DialogSurfaceTitle>
            <p>{t("sites.import.description")}</p>
          </div>
          <DialogSurfaceClose>
            <button
              type="button"
              className="icon-button"
              title={t("app.close")}
              aria-label={t("app.close")}
            >
              <X size={16} />
            </button>
          </DialogSurfaceClose>
        </header>
        <Tabs.Root value={source} onValueChange={setSource}>
          <Tabs.List aria-label={t("sites.import.title")}>
            <Tabs.Trigger className={`button button-sm ${source === "workspace" ? "button-primary" : "button-ghost"}`} value="workspace">{t("sites.import.workspace")}</Tabs.Trigger>
            <Tabs.Trigger className={`button button-sm ${source === "family" ? "button-primary" : "button-ghost"}`} value="family">{t("sites.import.family")}</Tabs.Trigger>
          </Tabs.List>
          <Tabs.Content value="family" className="settings-form">
            {familyLoading && <p role="status">{t("family.loading")}</p>}
            {familyError && <div role="alert" className="inbox-error">{familyError}</div>}
            {familyLoaded && familyRows.length === 0 && <p>{t("sites.import.noFamily")}</p>}
            {familyLoaded && familyRows.map((candidate) => (
              <label key={candidate.providerKey}>
                <input type="checkbox" checked={selectedFamily.has(candidate.providerKey)} onChange={(event) => {
                  const checked = event.target.checked;
                  setSelectedFamily((current) => {
                    const next = new Set(current);
                    if (checked) next.add(candidate.providerKey);
                    else next.delete(candidate.providerKey);
                    return next;
                  });
                }} />
                {candidate.label}
                {existingSites.some((site) => site.providerKey === candidate.providerKey) ? ` · ${t("sites.import.alreadyAdded")}` : ""}
              </label>
            ))}
          </Tabs.Content>
          <Tabs.Content value="workspace" className="settings-form">
            {error ? <div className="inbox-error">{error}</div> : null}
            <label className="field">
              <span>{t("sites.import.dir")}</span>
              <input value={dir} onChange={(event) => setDir(event.target.value)} />
            </label>
            <Button size="sm" disabled={scanning || !dir.trim()} onClick={() => void scan()}>
              {scanning ? (
                <>
                  <Loader2 size={13} className="spin" /> {t("sites.import.scanning")}
                </>
              ) : (
                t("sites.import.scan")
              )}
            </Button>

            {scanned && rows.length === 0 ? (
              <div className="sites-empty-hint">{t("sites.import.noCandidates")}</div>
            ) : null}

            {rows.length > 0 ? (
              <div className="sites-import-candidates">
                {rows.map((row, index) => (
                  <div
                    key={row.candidate.localPath}
                    className={
                      row.alreadyAdded
                        ? "sites-import-candidate already-added"
                        : "sites-import-candidate"
                    }
                  >
                    <input
                      type="checkbox"
                      aria-label={row.label}
                      checked={row.selected && !row.alreadyAdded}
                      disabled={row.alreadyAdded}
                      onChange={(event) => updateRow(index, { selected: event.target.checked })}
                    />
                    <input
                      type="text"
                      value={row.label}
                      aria-label={t("sites.import.field.label")}
                      disabled={row.alreadyAdded}
                      onChange={(event) => updateRow(index, { label: event.target.value })}
                    />
                    <input
                      type="text"
                      value={row.url}
                      aria-label={t("sites.import.field.url")}
                      disabled={row.alreadyAdded}
                      placeholder="https://"
                      onChange={(event) => updateRow(index, { url: event.target.value })}
                    />
                    <span className="sites-import-candidate-meta">
                      {row.candidate.localPath}
                      {row.candidate.devUrl ? ` · dev: ${row.candidate.devUrl}` : ""}
                      {row.alreadyAdded ? ` · ${t("sites.import.alreadyAdded")}` : ""}
                    </span>
                  </div>
                ))}
              </div>
            ) : null}
          </Tabs.Content>
        </Tabs.Root>
        <footer>
          <Button size="sm" variant="ghost" onClick={onClose}>
            {t("dialog.cancel")}
          </Button>
          <Button
            size="sm"
            variant="primary"
            disabled={count === 0}
            onClick={submit}
          >
            {t("sites.import.addSelected", { count: String(count) })}
          </Button>
        </footer>
    </DialogSurface>
  );
}
