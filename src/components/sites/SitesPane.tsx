import { familyResidentStatus, type FamilyResidentState } from "../../lib/familyTools";
import { siteLaunchConnection, type SiteLaunchConnection } from "../../lib/siteLaunch";
import { getWorkspaceStoreState } from "../../lib/workspaceStore";
import {
  ArrowLeft,
  ArrowRight,
  Check,
  Copy,
  ExternalLink,
  Globe,
  KeyRound,
  Loader2,
  Plus,
  RotateCw,
  Star,
  X,
} from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { readSites, saveSites } from "../../lib/maruDir";
import { clipboardWriteText } from "../../lib/clipboard";
import { setError } from "../../lib/errorStore";
import { confirmDialog } from "../../lib/confirmDialog";
import { useTranslation } from "../../lib/i18n";
import {
  browserPasskeyRequestAuthorization,
  browserPasskeyStatus,
  type BrowserPasskeyStatus,
} from "../../lib/browserPasskeys";
import {
  browserTabLabel,
  closeBrowserTab,
  MAX_BROWSER_TABS,
  nextBrowserTabId,
  openBrowserTab,
  updateBrowserTab,
  type BrowserTab,
} from "../../lib/browserTabs";
import {
  ACON_RESIDENT_CONNECTION,
  ACON_SITE_LAUNCH,
  findSiteBookmark,
  isAconSite,
  newSiteId,
  nextSiteOrder,
  normalizeSiteUrl,
  parseSitesDocument,
  removeSite,
  resolveSiteEntry,
  serializeSitesDocument,
  shouldShowSiteView,
  siteViewBoundsFromRect,
  siteEntryUrl,
  touchSiteUsage,
  upsertSite,
  upsertSitesByProviderKey,
  type SiteEntry,
} from "../../lib/sites";
import {
  SITE_VIEW_CLOSE_ACTIVE_REQUEST_EVENT,
  siteViewBack,
  siteViewClose,
  siteViewForward,
  siteViewHide,
  siteViewNavigate,
  nextSiteViewOpenRequests,
  siteViewOpen,
  siteViewOpenExternal,
  siteViewOpenSafari,
  siteViewReload,
  siteViewSetBounds,
  siteViewShow,
  siteViewTabRuntime,
  subscribeSiteViewEvents,
  subscribeSiteViewOpenSettled,
  takeSiteViewOpenResult,
  type SiteViewOpenRequest,
} from "../../lib/siteView";
import { ImportExternalUisDialog } from "./ImportExternalUisDialog";
import { NewSiteDialog } from "./NewSiteDialog";
import { SitesSidebar } from "./SitesSidebar";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

const isTauriShell = () =>
  typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);

// Survives unmount (mode switches) but not app restart — pairs with the native
// webviews, which also stay alive (hidden) across mode switches.
let sessionTabs: BrowserTab[] = [];
let sessionActiveTabId: string | null = null;
const pendingOpens = new Map<string, {
  url: string; launch?: string | null; connection?: SiteLaunchConnection; workspacePath?: string | null;
}>();
const EMPTY_OPENED_URLS: readonly SiteViewOpenRequest[] = [];
const PASSKEY_UNSUPPORTED_NOTICE_KEY = "maru:sites:passkey-unsupported-shown";
const PASSKEY_UNSUPPORTED_NOTICE_MS = 5_000;

interface SitesPaneProps {
  /** True while any App-level in-DOM overlay covers the content area
   *  (command palette, dialogs, approval gate). The native webview cannot
   *  stack under DOM modals, so we hide it for the duration. */
  overlayOpen: boolean;
  onEmptyClose?: () => void;
  openedUrls?: readonly SiteViewOpenRequest[];
  onOpenedUrlsHandled?: (ids: readonly number[]) => void;
}

export function SitesPane({
  overlayOpen,
  onEmptyClose,
  openedUrls = EMPTY_OPENED_URLS,
  onOpenedUrlsHandled,
}: SitesPaneProps) {
  const { t } = useTranslation();
  const tauri = useMemo(isTauriShell, []);

  const [sites, setSites] = useState<SiteEntry[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [residentState, setResidentState] = useState<FamilyResidentState>();
  const hasDefaultResident = sites.some((site) => site.connection?.kind === "resident-loopback"
    && site.connection.origin === ACON_RESIDENT_CONNECTION.origin
    && (site.providerKey === "family:acon" || site.providerKey?.startsWith("family:acon:")));
  const [query, setQuery] = useState("");
  const [categoryFilter, setCategoryFilter] = useState("all");
  const [tabs, setTabs] = useState<BrowserTab[]>(sessionTabs);
  const [activeTabId, setActiveTabId] = useState<string | null>(sessionActiveTabId);
  const [addressDraft, setAddressDraft] = useState("");
  const [addressFocused, setAddressFocused] = useState(false);
  const [copied, setCopied] = useState(false);
  const [newSiteOpen, setNewSiteOpen] = useState(false);
  const [editSite, setEditSite] = useState<SiteEntry | null>(null);
  const [importOpen, setImportOpen] = useState(false);
  const [passkeyStatus, setPasskeyStatus] = useState<BrowserPasskeyStatus | null>(null);
  const [passkeyLoading, setPasskeyLoading] = useState(tauri);
  const [passkeyAction, setPasskeyAction] = useState<"enable" | "safari" | null>(null);
  const [passkeyError, setPasskeyError] = useState<string | null>(null);
  const [unsupportedNoticeVisible, setUnsupportedNoticeVisible] = useState(false);

  const mountedRef = useRef(false);
  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);

  const surfaceRef = useRef<HTMLDivElement | null>(null);
  const rafRef = useRef<number | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const desiredVisibleRef = useRef(false);
  const activeTabRef = useRef<string | null>(activeTabId);
  const pendingOpenRef = useRef(pendingOpens);
  const handledOpenedUrlIdsRef = useRef(new Set<number>());
  const unsupportedNoticeClaimedRef = useRef(false);

  const activeTab = useMemo(
    () => tabs.find((tab) => tab.id === activeTabId) ?? null,
    [tabs, activeTabId],
  );
  activeTabRef.current = activeTabId;
  sessionTabs = tabs;
  sessionActiveTabId = activeTabId;

  const localDialogOpen = newSiteOpen || editSite !== null || importOpen;
  const showView =
    tauri &&
    shouldShowSiteView({
      hasActiveSite: Boolean(activeTab),
      overlayOpen,
      localDialogOpen,
    });
  const residentRequest = useRef(0);
  const checkResident = useCallback(() => {
    if (!tauri || !hasDefaultResident || !mountedRef.current) return;
    const request = residentRequest.current + 1;
    residentRequest.current = request;
    void familyResidentStatus().then((state) => {
      if (mountedRef.current && residentRequest.current === request) setResidentState(state);
    }).catch(() => {
      if (mountedRef.current && residentRequest.current === request) setResidentState(undefined);
    });
  }, [hasDefaultResident, tauri]);

  useEffect(() => {
    if (!tauri || !hasDefaultResident || overlayOpen || localDialogOpen) return;
    const checkVisible = () => {
      if (document.visibilityState === "visible") checkResident();
    };
    checkVisible();
    window.addEventListener("focus", checkVisible);
    document.addEventListener("visibilitychange", checkVisible);
    return () => {
      residentRequest.current++;
      window.removeEventListener("focus", checkVisible);
      document.removeEventListener("visibilitychange", checkVisible);
    };
  }, [checkResident, hasDefaultResident, localDialogOpen, overlayOpen, tauri]);

  // Render-time mirror so rAF/observer callbacks never see a stale closure.
  desiredVisibleRef.current = showView;

  const reportError = useCallback(
    (err: unknown) => setError(err instanceof Error ? err.message : String(err)),
    [],
  );

  // Status inspection is safe on mount. Authorization is intentionally never
  // requested here: macOS prompts only after the explicit Enable click below.
  useEffect(() => {
    let cancelled = false;
    setPasskeyLoading(true);
    void browserPasskeyStatus()
      .then((status) => {
        if (!cancelled) setPasskeyStatus(status);
      })
      .catch((err) => {
        if (!cancelled) {
          const message = err instanceof Error ? err.message : String(err);
          setPasskeyError(`${t("sites.passkeys.statusFailed")} ${message}`);
        }
      })
      .finally(() => {
        if (!cancelled) setPasskeyLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [t]);

  // ── rAF-batched bounds/visibility sync for the active tab. Every layout
  // source (observer, window resize, visibility flips) funnels through here,
  // so a burst of events collapses into one invoke pass per frame.
  const scheduleSync = useCallback(() => {
    if (rafRef.current !== null) return;
    rafRef.current = window.requestAnimationFrame(() => {
      rafRef.current = null;
      const tabId = activeTabRef.current;
      if (!tabId) return;
      const el = surfaceRef.current;
      const bounds = el ? siteViewBoundsFromRect(el.getBoundingClientRect()) : null;
      // Collapsed placeholder (terminal maximized → display:none) or any
      // overlay/dialog → hide. Bounds-before-show prevents stale-rect flash.
      if (!desiredVisibleRef.current || !bounds) {
        void siteViewHide().catch(() => undefined);
        return;
      }
      if (pendingOpenRef.current.has(tabId)) {
        const request = pendingOpenRef.current.get(tabId);
        if (!request) return;
        pendingOpenRef.current.delete(tabId);
        const opening = request.connection
          ? siteViewOpen(tabId, request.url, bounds, request.launch, request.connection, request.workspacePath)
          : request.launch == null
            ? siteViewOpen(tabId, request.url, bounds)
            : siteViewOpen(tabId, request.url, bounds, request.launch);
        // Settlement (including failures) is delivered to the current pane.
        void opening.catch(() => undefined).then(() => {
          if (request.connection?.kind === "resident-loopback"
            && request.connection.origin === ACON_RESIDENT_CONNECTION.origin) checkResident();
        });
        return;
      }
      if (!siteViewTabRuntime(tabId)) return;
      void siteViewSetBounds(tabId, bounds)
        .then(() => siteViewShow(tabId))
        .catch(reportError);
    });
  }, [checkResident, reportError]);

  // Reconcile completions with the currently mounted pane, including opens
  // started before a mode switch. Failed relaunches restore the old runtime
  // hidden; the same sync shows it again using the current visibility intent.
  useEffect(() => {
    const settle = (tabId: string) => {
      if (!mountedRef.current) return;
      const result = takeSiteViewOpenResult(tabId);
      if (!result) return;
      setTabs((current) => updateBrowserTab(current, tabId, {
        ...(result.url ? { url: result.url } : {}),
        loading: result.loading,
      }));
      if (result.error !== undefined) reportError(result.error);
      scheduleSync();
    };
    const unsubscribe = subscribeSiteViewOpenSettled(settle);
    if (mountedRef.current) {
      setTabs((current) => {
        let changed = false;
        const next = current.map((tab) => {
          const loading = siteViewTabRuntime(tab.id)?.pageLoading;
          if (typeof loading !== "boolean" || loading === tab.loading) return tab;
          changed = true;
          return { ...tab, loading };
        });
        return changed ? next : current;
      });
      // Actual open results remain authoritative, including failure cleanup.
      for (const tab of sessionTabs) settle(tab.id);
    }
    return unsubscribe;
  }, [reportError, scheduleSync]);

  // ── load the registry once (StrictMode-safe via cancelled flag)
  useEffect(() => {
    let cancelled = false;
    void readSites()
      .then((value) => {
        if (cancelled) return;
        setSites(parseSitesDocument(value).sites);
        setLoaded(true);
      })
      .catch((err) => {
        if (cancelled) return;
        setLoaded(true);
        reportError(err);
      });
    return () => {
      cancelled = true;
    };
  }, [reportError]);

  // ── Rust → main-webview navigation events, attributed per tab
  useEffect(() => {
    return subscribeSiteViewEvents({
      onNavigated: ({ tabId, url }) =>
        setTabs((current) => updateBrowserTab(current, tabId, { url })),
      onPageLoad: ({ tabId, state }) =>
        setTabs((current) =>
          updateBrowserTab(current, tabId, { loading: state === "started" }),
        ),
      onTitleChanged: ({ tabId, title }) =>
        setTabs((current) =>
          updateBrowserTab(current, tabId, { title: title.trim() || null }),
        ),
    });
  }, []);

  // ── layout observation: placeholder resize + window resize
  useEffect(() => {
    const el = surfaceRef.current;
    if (!el || !tauri) return;
    const observer = new ResizeObserver(scheduleSync);
    observer.observe(el);
    window.addEventListener("resize", scheduleSync);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", scheduleSync);
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [scheduleSync, tauri]);

  // ── single effect driving show/hide from state (overlay, dialogs, tab)
  useEffect(() => {
    if (showView) scheduleSync();
    else void siteViewHide().catch(() => undefined);
  }, [showView, scheduleSync, activeTabId]);

  // ── unmount (mode switch away): hide but keep the webviews alive so the
  // session is restored instantly when the user comes back.
  useEffect(() => {
    return () => {
      void siteViewHide().catch(() => undefined);
    };
  }, []);

  // ── the address bar mirrors the active tab unless the user is editing it
  useEffect(() => {
    if (addressFocused) return;
    setAddressDraft(activeTab?.url ?? "");
  }, [activeTab?.url, addressFocused]);

  // ── persistence
  const persistSites = useCallback(
    (next: SiteEntry[]) => {
      const document = serializeSitesDocument(next);
      setSites(parseSitesDocument(document).sites);
      void saveSites(document).catch(reportError);
    },
    [reportError],
  );

  /** Load a URL into a tab, creating the native webview on first use. */
  const loadInTab = useCallback(
    (tabId: string, url: string, launch?: string | null, connection?: SiteLaunchConnection) => {
      if (!tauri) return;
      if (!url) {
        pendingOpenRef.current.delete(tabId);
        return;
      }
      if (launch == null && connection == null && siteViewTabRuntime(tabId)) {
        void siteViewNavigate(tabId, url).then(scheduleSync).catch(reportError);
        return;
      }
      // Defer first open until the measured surface has non-zero bounds.
      // Mode switches and React commits can otherwise race the first click.
      const { registry, explorerVisibility } = getWorkspaceStoreState();
      const workspacePath = registry.activeByVisibility[explorerVisibility];
      pendingOpenRef.current.set(tabId, { url, launch, connection, workspacePath });
      if (activeTabRef.current === tabId) void siteViewHide().catch(reportError);
      scheduleSync();
    },
    [reportError, scheduleSync, tauri],
  );

  const openInNewTab = useCallback(
    (url: string, siteId: string | null, launch?: string | null, connection?: SiteLaunchConnection): boolean => {
      if (tabs.length >= MAX_BROWSER_TABS) {
        setError(t("sites.tabs.limit"));
        return false;
      }
      setTabs((current) => {
        const id = nextBrowserTabId(current);
        const result = openBrowserTab(current, {
          id,
          url,
          title: null,
          loading: tauri && Boolean(url),
          siteId,
          ephemeralLaunch: launch != null || connection != null,
        });
        if (!result.opened) {
          setError(t("sites.tabs.limit"));
          return current;
        }
        setActiveTabId(id);
        activeTabRef.current = id;
        loadInTab(id, url, launch, connection);
        return result.tabs;
      });
      return true;
    },
    [loadInTab, t, tabs.length, tauri],
  );

  const activateTab = useCallback(
    (tabId: string) => {
      setActiveTabId(tabId);
      activeTabRef.current = tabId;
      scheduleSync();
    },
    [scheduleSync],
  );

  const closeTab = useCallback(
    (tabId: string) => {
      pendingOpenRef.current.delete(tabId);
      setTabs((current) => {
        const result = closeBrowserTab(current, tabId, activeTabRef.current);
        setActiveTabId(result.activeId);
        activeTabRef.current = result.activeId;
        return result.tabs;
      });
      void siteViewClose(tabId).catch(reportError);
    },
    [reportError],
  );

  useEffect(() => {
    const closeActiveTab = () => {
      const tabId = activeTabRef.current;
      if (tabId) closeTab(tabId);
      else onEmptyClose?.();
    };
    window.addEventListener(SITE_VIEW_CLOSE_ACTIVE_REQUEST_EVENT, closeActiveTab);
    return () =>
      window.removeEventListener(SITE_VIEW_CLOSE_ACTIVE_REQUEST_EVENT, closeActiveTab);
  }, [closeTab, onEmptyClose]);

  // ── user actions
  const openSite = useCallback(
    (site: SiteEntry, inNewTab = false): boolean => {
      if (!isAconSite(site)) persistSites(touchSiteUsage(sites, site.id));
      const { url, connection: resolvedConnection } = resolveSiteEntry(site);
      const defaultResident = site.connection?.kind === "resident-loopback"
        && site.connection.origin === ACON_RESIDENT_CONNECTION.origin;
      if (site.openPolicy === "system-browser" || site.openPolicy === "safari-passkey") {
        if (site.connection?.kind === "managed-launcher" || !normalizeSiteUrl(url)) {
          setError(t("sites.policy.urlRequired"));
          return true;
        }
        const open = site.openPolicy === "safari-passkey" ? siteViewOpenSafari : siteViewOpenExternal;
        void open(url).catch(reportError).then(() => {
          if (defaultResident) checkResident();
        });
        return true;
      }
      const connection = siteLaunchConnection(resolvedConnection);
      const ephemeral = site.launch != null || connection != null;
      if (inNewTab) return openInNewTab(url, site.id, site.launch, connection);
      const existing = tabs.find((tab) => tab.siteId === site.id);
      if (existing) {
        activateTab(existing.id);
        const runtime = siteViewTabRuntime(existing.id);
        const changedLaunch = (runtime?.launch ?? null) !== (site.launch ?? null)
          || JSON.stringify(runtime?.connection) !== JSON.stringify(connection);
        if ((!existing.loading && (!runtime || changedLaunch)) || (!ephemeral && existing.url !== url)) {
          setTabs((current) => updateBrowserTab(current, existing.id, { url, loading: tauri, ...(ephemeral ? { ephemeralLaunch: true } : {}) }));
          loadInTab(existing.id, url, site.launch, connection);
        } else if (defaultResident) {
          checkResident();
        }
        return true;
      }
      // Reuse the active tab when it is still the empty starting tab.
      if (activeTab && !activeTab.siteId && !activeTab.url) {
        setTabs((current) =>
          updateBrowserTab(current, activeTab.id, { url, siteId: site.id, loading: tauri, ...(ephemeral ? { ephemeralLaunch: true } : {}) }),
        );
        loadInTab(activeTab.id, url, site.launch, connection);
        return true;
      }
      return openInNewTab(url, site.id, site.launch, connection);
    },
    [activateTab, activeTab, checkResident, loadInTab, openInNewTab, persistSites, reportError, sites, t, tabs, tauri],
  );

  // App owns the launch/open-event queue. Each accepted URL becomes a new
  // browser tab here, then the exact batch is acknowledged back to App.
  useEffect(() => {
    const pendingIds = new Set(openedUrls.map((request) => request.id));
    for (const id of handledOpenedUrlIdsRef.current) {
      if (!pendingIds.has(id)) handledOpenedUrlIdsRef.current.delete(id);
    }
    const reservedSlots = [...handledOpenedUrlIdsRef.current].filter((id) =>
      pendingIds.has(id),
    ).length;
    const availableSlots = Math.max(0, MAX_BROWSER_TABS - tabs.length - reservedSlots);
    const handledIds: number[] = [];
    const candidates = nextSiteViewOpenRequests(
      openedUrls.filter((request) => request.siteId === undefined),
      handledOpenedUrlIdsRef.current,
      availableSlots,
    );
    for (const request of candidates) {
      const normalized = normalizeSiteUrl(request.url ?? "");
      if (!normalized) continue;
      const connection = request.connection ?? (request.launch === ACON_SITE_LAUNCH
        ? ACON_RESIDENT_CONNECTION : undefined);
      const resolved = isAconSite({ connection })
        ? resolveSiteEntry({ url: normalized, connection })
        : {
            url: connection?.kind === "resident-loopback" && connection.origin === normalized && connection.route
              ? normalized + connection.route : normalized,
            connection,
          };
      if (!openInNewTab(resolved.url, null, request.launch, siteLaunchConnection(resolved.connection))) continue;
      handledOpenedUrlIdsRef.current.add(request.id);
      handledIds.push(request.id);
    }
    if (loaded) {
      // Bookmark jumps may select an existing tab or open an external browser,
      // so a full tab strip must not block those requests.
      const request = openedUrls.find((item) => item.siteId !== undefined && !handledOpenedUrlIdsRef.current.has(item.id));
      if (request) {
        const site = sites.find((item) => item.id === request.siteId);
        const fits = tabs.length + reservedSlots + handledIds.length < MAX_BROWSER_TABS;
        const needsTab = site && (!site.openPolicy || site.openPolicy === "embedded")
          && !tabs.some((tab) => tab.siteId === site.id || (!tab.siteId && !tab.url && tab.id === activeTabId));
        if ((!needsTab || fits) && (!site || openSite(site))) {
          handledOpenedUrlIdsRef.current.add(request.id);
          handledIds.push(request.id);
        }
      }
    }
    if (handledIds.length > 0) onOpenedUrlsHandled?.(handledIds);
  }, [activeTabId, loaded, onOpenedUrlsHandled, openInNewTab, openedUrls, openSite, sites, tabs]);

  const submitAddress = useCallback(() => {
    const normalized = normalizeSiteUrl(addressDraft);
    if (!normalized) {
      setError(t("sites.address.invalid"));
      return;
    }
    setError(null);
    if (activeTab) {
      setTabs((current) =>
        updateBrowserTab(current, activeTab.id, {
          url: normalized,
          siteId: null,
          loading: tauri,
        }),
      );
      loadInTab(activeTab.id, normalized);
    } else {
      openInNewTab(normalized, null);
    }
  }, [activeTab, addressDraft, loadInTab, openInNewTab, t, tauri]);

  const deleteSite = useCallback(
    async (site: SiteEntry) => {
      if (!(await confirmDialog(t("sites.delete.confirm")))) return;
      persistSites(removeSite(sites, site.id));
      setTabs((current) =>
        current.map((tab) => (tab.siteId === site.id ? { ...tab, siteId: null } : tab)),
      );
    },
    [persistSites, sites, t],
  );

  const handleSaveSite = useCallback(
    (entry: SiteEntry) => {
      persistSites(upsertSite(sites, entry));
      const tab = tabs.find((item) => item.siteId === entry.id);
      const previous = sites.find((site) => site.id === entry.id);
      if (!tab) return;
      const bindingChanged = (previous?.launch ?? null) !== (entry.launch ?? null)
        || JSON.stringify(siteLaunchConnection(previous?.connection)) !== JSON.stringify(siteLaunchConnection(entry.connection))
        || (entry.openPolicy ?? "embedded") !== (previous?.openPolicy ?? "embedded");
      if (bindingChanged) {
        setTabs((current) => updateBrowserTab(current, tab.id, { siteId: null }));
        return;
      }
      const url = siteEntryUrl(entry);
      if (entry.launch == null && !siteLaunchConnection(entry.connection)
        && (entry.openPolicy ?? "embedded") === "embedded"
        && previous && siteEntryUrl(previous) !== url) {
        setTabs((current) => updateBrowserTab(current, tab.id, { url }));
        loadInTab(tab.id, url);
      }
    },
    [loadInTab, persistSites, sites, tabs],
  );

  const toggleSiteEnvironment = (site: SiteEntry) => {
    const connection = site.connection;
    if (connection?.kind === "static-url" && connection.devUrl) {
      handleSaveSite({ ...site, connection: { ...connection, preferDev: !connection.preferDev } });
    }
  };

  const handleImport = useCallback(
    (entries: SiteEntry[]) => {
      persistSites(upsertSitesByProviderKey(sites, entries));
    },
    [persistSites, sites],
  );

  const currentBookmark = activeTab?.url && !activeTab.ephemeralLaunch
    ? findSiteBookmark(sites, activeTab.url, activeTab.siteId)
    : undefined;

  /** Save the current page as a bookmark, or jump to the existing one. */
  const bookmarkCurrent = useCallback(() => {
    if (!activeTab?.url || activeTab.ephemeralLaunch) return;
    if (currentBookmark) {
      setEditSite(currentBookmark);
      return;
    }
    const entry: SiteEntry = {
      id: newSiteId(),
      label: activeTab.title?.trim() || new URL(activeTab.url).host,
      url: activeTab.url,
      category: null,
      favicon: null,
      localPath: null,
      devUrl: null,
      order: nextSiteOrder(sites),
      createdAt: new Date().toISOString(),
      lastUsedAt: null,
      notes: null,
    };
    persistSites(upsertSite(sites, entry));
    setTabs((current) => updateBrowserTab(current, activeTab.id, { siteId: entry.id }));
  }, [activeTab, currentBookmark, persistSites, sites]);

  const copyUrl = useCallback(() => {
    const url = activeTab?.url;
    if (!url || activeTab?.ephemeralLaunch) return;
    void clipboardWriteText(url)
      .then(() => {
        setCopied(true);
        if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = window.setTimeout(() => setCopied(false), 1500);
      })
      .catch(reportError);
  }, [activeTab, reportError]);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
    };
  }, []);

  const openExternal = useCallback(
    (url?: string) => {
      const target = url ?? activeTab?.url;
      if (!target) return;
      void siteViewOpenExternal(target).catch(reportError);
    },
    [activeTab, reportError],
  );

  const requestPasskeyAuthorization = useCallback(() => {
    setPasskeyAction("enable");
    setPasskeyError(null);
    void browserPasskeyRequestAuthorization()
      .then(setPasskeyStatus)
      .catch((err) => {
        const message = err instanceof Error ? err.message : String(err);
        setPasskeyError(`${t("sites.passkeys.requestFailed")} ${message}`);
        setPasskeyStatus((current) => ({
          supported: current?.supported ?? false,
          authorization: "unknown",
          requiresManagedEntitlement: current?.requiresManagedEntitlement ?? true,
        }));
      })
      .finally(() => setPasskeyAction(null));
  }, [t]);

  const openInSafari = useCallback(() => {
    if (!activeTab?.url) return;
    setPasskeyAction("safari");
    setPasskeyError(null);
    void siteViewOpenSafari(activeTab.url)
      .catch((err) => {
        const message = err instanceof Error ? err.message : String(err);
        setPasskeyError(`${t("sites.passkeys.safariFailed")} ${message}`);
      })
      .finally(() => setPasskeyAction(null));
  }, [activeTab?.url, t]);

  const activeSite = sites.find((site) => site.id === activeTab?.siteId);
  const activeConnection = activeSite?.connection;
  const navDisabled = !tauri || !activeTab || !siteViewTabRuntime(activeTab.id);
  const bookmarked = currentBookmark !== undefined;
  const passkeyAuthorization = passkeyStatus?.authorization ?? "unknown";
  const transientUnsupportedStatus =
    !passkeyLoading &&
    passkeyError === null &&
    passkeyAuthorization === "unsupported" &&
    passkeyStatus?.requiresManagedEntitlement === true;

  // The default macOS build intentionally lacks the managed entitlement. Show
  // that diagnostic once per window session, then reclaim the vertical space.
  // Actionable states (Enable, authorized reload, denied/unknown Safari
  // fallback, and errors) remain visible until the user acts.
  useEffect(() => {
    if (!transientUnsupportedStatus) return;

    if (!unsupportedNoticeClaimedRef.current) {
      try {
        if (window.sessionStorage.getItem(PASSKEY_UNSUPPORTED_NOTICE_KEY) === "1") return;
        window.sessionStorage.setItem(PASSKEY_UNSUPPORTED_NOTICE_KEY, "1");
      } catch {
        // A locked-down webview can reject storage; still show once per mount.
      }
      unsupportedNoticeClaimedRef.current = true;
    }

    setUnsupportedNoticeVisible(true);
    const timer = window.setTimeout(
      () => setUnsupportedNoticeVisible(false),
      PASSKEY_UNSUPPORTED_NOTICE_MS,
    );
    return () => window.clearTimeout(timer);
  }, [transientUnsupportedStatus]);

  const showPasskeyStatus =
    tauri &&
    (passkeyError !== null ||
      (passkeyStatus?.requiresManagedEntitlement === true &&
        (!transientUnsupportedStatus || unsupportedNoticeVisible)));
  const passkeyMessage = passkeyLoading
    ? t("sites.passkeys.checking")
    : passkeyAuthorization === "authorized"
      ? t("sites.passkeys.authorized")
      : passkeyAuthorization === "notDetermined"
        ? t("sites.passkeys.notDetermined")
        : passkeyAuthorization === "denied"
          ? t("sites.passkeys.denied")
          : passkeyAuthorization === "unsupported"
            ? t("sites.passkeys.unsupported")
            : t("sites.passkeys.unknown");

  return (
    <main className="sites-pane">
      <SitesSidebar
        sites={sites}
        query={query}
        categoryFilter={categoryFilter}
        activeSiteId={activeTab?.siteId ?? null}
        loaded={loaded}
        onQueryChange={setQuery}
        onCategoryFilterChange={setCategoryFilter}
        onSelect={openSite}
        residentState={residentState}
        onTogglePin={(site) => handleSaveSite({ ...site, pinned: !site.pinned })}
        onToggleDev={toggleSiteEnvironment}
        onOpenInNewTab={(site) => openSite(site, true)}
        onOpenExternal={(site) => openExternal(resolveSiteEntry(site).url)}
        onCopyUrl={(site) => void clipboardWriteText(siteEntryUrl(site)).catch(reportError)}
        onReorder={(next) => persistSites(next)}
        onAdd={() => setNewSiteOpen(true)}
        onEdit={setEditSite}
        onDelete={deleteSite}
        onImport={() => setImportOpen(true)}
      />

      <section className="sites-browser">
        <div className="sites-tabstrip" role="tablist" aria-label={t("sites.tabs.label")}>
          {tabs.map((tab) => (
            <div
              key={tab.id}
              className={tab.id === activeTabId ? "sites-tab active" : "sites-tab"}
            >
              <button
                type="button"
                role="tab"
                aria-selected={tab.id === activeTabId}
                onClick={() => activateTab(tab.id)}
                title={tab.url}
              >
                {tab.loading ? (
                  <Loader2 size={12} className="spin" />
                ) : (
                  <Globe size={12} strokeWidth={1.8} />
                )}
                <span>{browserTabLabel(tab, t("sites.tabs.untitled"))}</span>
              </button>
              <button
                type="button"
                className="sites-tab-close"
                onClick={() => closeTab(tab.id)}
                title={t("sites.tabs.close")}
                aria-label={t("sites.tabs.close")}
              >
                <X size={11} />
              </button>
            </div>
          ))}
          <button
            type="button"
            className="icon-button sites-tab-new"
            onClick={() => openInNewTab("", null)}
            title={t("sites.tabs.new")}
            aria-label={t("sites.tabs.new")}
          >
            <Plus size={14} />
          </button>
        </div>

        <div className="sites-toolbar">
          <button
            type="button"
            className="icon-button"
            disabled={navDisabled}
            onClick={() => activeTab && void siteViewBack(activeTab.id).catch(reportError)}
            title={t("sites.toolbar.back")}
            aria-label={t("sites.toolbar.back")}
          >
            <ArrowLeft size={15} />
          </button>
          <button
            type="button"
            className="icon-button"
            disabled={navDisabled}
            onClick={() =>
              activeTab && void siteViewForward(activeTab.id).catch(reportError)
            }
            title={t("sites.toolbar.forward")}
            aria-label={t("sites.toolbar.forward")}
          >
            <ArrowRight size={15} />
          </button>
          <button
            type="button"
            className="icon-button"
            disabled={navDisabled}
            onClick={() =>
              activeTab && void siteViewReload(activeTab.id).catch(reportError)
            }
            title={t("sites.toolbar.reload")}
            aria-label={t("sites.toolbar.reload")}
          >
            <RotateCw size={15} />
          </button>

          <label className="sites-url">
            {activeTab?.loading ? (
              <Loader2 size={13} className="spin" />
            ) : (
              <Globe size={13} strokeWidth={1.8} />
            )}
            <input
              value={addressDraft}
              spellCheck={false}
              autoCapitalize="off"
              autoCorrect="off"
              placeholder={t("sites.address.placeholder")}
              aria-label={t("sites.address.label")}
              onChange={(event) => setAddressDraft(event.target.value)}
              onFocus={(event) => {
                setAddressFocused(true);
                event.currentTarget.select();
              }}
              onBlur={() => {
                setAddressFocused(false);
                setAddressDraft(activeTab?.url ?? "");
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  event.currentTarget.blur();
                  submitAddress();
                }
                if (event.key === "Escape") {
                  event.preventDefault();
                  setAddressDraft(activeTab?.url ?? "");
                  event.currentTarget.blur();
                }
              }}
            />
          </label>

          {activeSite && activeConnection?.kind === "static-url" && activeConnection.devUrl && (
            <button
              type="button"
              className="button button-ghost button-sm"
              aria-label={t("sites.toggleEnvironment")}
              aria-pressed={Boolean(activeConnection.preferDev)}
              onClick={() => toggleSiteEnvironment(activeSite)}
            >
              {t(activeConnection.preferDev ? "sites.environment.dev" : "sites.environment.prod")}
            </button>
          )}
          <button
            type="button"
            className={bookmarked ? "icon-button active" : "icon-button"}
            disabled={!activeTab?.url || activeTab.ephemeralLaunch}
            onClick={bookmarkCurrent}
            title={bookmarked ? t("sites.bookmark.edit") : t("sites.bookmark.add")}
            aria-label={bookmarked ? t("sites.bookmark.edit") : t("sites.bookmark.add")}
          >
            <Star size={15} />
          </button>
          <button
            type="button"
            className="icon-button"
            disabled={!activeTab?.url || activeTab.ephemeralLaunch}
            onClick={copyUrl}
            title={copied ? t("sites.toolbar.copied") : t("sites.toolbar.copyUrl")}
            aria-label={t("sites.toolbar.copyUrl")}
          >
            {copied ? <Check size={15} /> : <Copy size={15} />}
          </button>
          <button
            type="button"
            className="icon-button"
            disabled={!activeTab?.url || activeTab.ephemeralLaunch}
            onClick={() => openExternal()}
            title={t("sites.toolbar.openExternal")}
            aria-label={t("sites.toolbar.openExternal")}
          >
            <ExternalLink size={15} />
          </button>
        </div>

        <div
          className={
            showPasskeyStatus
              ? `sites-passkey-status ${passkeyAuthorization}`
              : "sites-passkey-status empty"
          }
          role={passkeyError ? "alert" : "status"}
          aria-live="polite"
          aria-hidden={showPasskeyStatus ? undefined : true}
        >
          {showPasskeyStatus ? (
            <>
              {passkeyLoading ? (
                <Loader2 size={14} className="spin" aria-hidden="true" />
              ) : (
                <KeyRound size={14} aria-hidden="true" />
              )}
              <div className="sites-passkey-copy">
                <strong>{t("sites.passkeys.title")}</strong>
                <span>{passkeyError ?? passkeyMessage}</span>
              </div>
              <div className="sites-passkey-actions">
                {!passkeyLoading && passkeyAuthorization === "notDetermined" ? (
                  <button
                    type="button"
                    className="button button-primary button-sm"
                    disabled={passkeyAction !== null}
                    onClick={requestPasskeyAuthorization}
                  >
                    {passkeyAction === "enable"
                      ? t("sites.passkeys.enabling")
                      : t("sites.passkeys.enable")}
                  </button>
                ) : null}
                {!passkeyLoading && passkeyAuthorization === "authorized" && activeTab ? (
                  <button
                    type="button"
                    className="button button-secondary button-sm"
                    disabled={navDisabled}
                    onClick={() => void siteViewReload(activeTab.id).catch(reportError)}
                  >
                    {t("sites.passkeys.reload")}
                  </button>
                ) : null}
                {!passkeyLoading &&
                ["denied", "unsupported", "unknown"].includes(passkeyAuthorization) &&
                activeTab?.url ? (
                  <button
                    type="button"
                    className="button button-secondary button-sm"
                    disabled={passkeyAction !== null}
                    onClick={openInSafari}
                  >
                    {passkeyAction === "safari"
                      ? t("sites.passkeys.openingSafari")
                      : t("sites.passkeys.openSafari")}
                  </button>
                ) : null}
              </div>
            </>
          ) : null}
        </div>

        {/* Measured spacer — the native child webview floats over this rect. */}
        <div className="sites-surface" ref={surfaceRef}>
          {!activeTab ? (
            <div className="sites-surface-hint">
              <Globe size={28} strokeWidth={1.6} />
              <p>{t("sites.placeholder.selectSite")}</p>
            </div>
          ) : !activeTab.url ? (
            <div className="sites-surface-hint">
              <Globe size={28} strokeWidth={1.6} />
              <p>{t("sites.placeholder.enterAddress")}</p>
            </div>
          ) : !tauri ? (
            <div className="sites-surface-hint">
              <Globe size={28} strokeWidth={1.6} />
              <p>{t("sites.placeholder.browserDev")}</p>
              <a href={activeTab.url} target="_blank" rel="noreferrer">
                {activeTab.url}
              </a>
            </div>
          ) : null}
        </div>
      </section>

      <NewSiteDialog
        open={newSiteOpen || editSite !== null}
        initial={editSite}
        nextOrder={nextSiteOrder(sites)}
        onClose={() => {
          setNewSiteOpen(false);
          setEditSite(null);
        }}
        onSave={handleSaveSite}
      />
      <ImportExternalUisDialog
        open={importOpen}
        existingSites={sites}
        nextOrder={nextSiteOrder(sites)}
        onClose={() => setImportOpen(false)}
        onImport={handleImport}
      />
    </main>
  );
}
