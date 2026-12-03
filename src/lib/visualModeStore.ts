import { useEffect, useRef, useSyncExternalStore } from "react";

import type { DiagramActiveDocument, DiagramRecentDocument } from "../components/diagram/DiagramMode";
import {
  buildSiteViewOpenRequests,
  subscribeSiteViewOpenRequests,
  unroutedSiteViewOpenRequestId,
  type SiteViewOpenRequest,
} from "./siteView";
import { ACON_SITE_LAUNCH, LOCAL_CONSOLE_PLACEHOLDER_URL } from "./siteLaunch";
import { vaultProposalRoute } from "./reviewNavigation";
import { ACON_RESIDENT_CONNECTION } from "./sites";
import type { GraphOpenTarget } from "./settings";

export type VisualModeDomain = "diagram" | "graph" | "sites";

export interface DiagramModeSlice {
  workPath: string | null;
  activeDocument: DiagramActiveDocument | null;
  recentDocuments: DiagramRecentDocument[];
}

export interface GraphModeSlice {
  focusTarget: GraphOpenTarget | null;
  referenceFocus: {
    source: "editor" | "drafts" | "gap";
    docPath: string;
    docRoot: string;
    nodePaths: string[];
    steps: Array<{ paragraph: number; nodePaths: string[] }>;
    nonce: number;
  } | null;
  /** The reference walk's active leg, published by GraphCanvas so the focus
   *  document can highlight the citing paragraph. `paragraph` is the 0-based
   *  blank-line-separated block index in the raw document; -1 marks the
   *  single-leg fallback (no paragraph to highlight). null = no walk.
   *  Source-owned with referenceFocus: clearing the focus clears the walk. */
  referenceWalk: {
    paragraph: number;
    step: number;
    total: number;
    paused: boolean;
  } | null;
}

export interface SitesModeSlice {
  openedUrls: readonly SiteViewOpenRequest[];
}

interface VisualModeState {
  diagram: DiagramModeSlice;
  graph: GraphModeSlice;
  sites: SitesModeSlice;
}

const EMPTY_DIAGRAM_SLICE: DiagramModeSlice = {
  workPath: null,
  activeDocument: null,
  recentDocuments: [],
};

const INITIAL_STATE: VisualModeState = {
  diagram: EMPTY_DIAGRAM_SLICE,
  graph: { focusTarget: null, referenceFocus: null, referenceWalk: null },
  sites: { openedUrls: [] },
};

export interface VisualModeController {
  subscribe(domain: VisualModeDomain, listener: () => void): () => void;
  getDiagramSlice(): DiagramModeSlice;
  getGraphModeSlice(): GraphModeSlice;
  getSitesModeSlice(): SitesModeSlice;
  setDiagramActiveDocument(slice: DiagramModeSlice): void;
  setGraphFocusTarget(target: GraphOpenTarget | null): void;
  setGraphReferenceFocus(focus: GraphModeSlice["referenceFocus"]): void;
  setGraphReferenceWalk(walk: GraphModeSlice["referenceWalk"]): void;
  enqueueSiteUrls(urls: unknown): void;
  enqueueSiteEntry(siteId: string): void;
  enqueueVaultProposal(vaultId: string, proposalId: string): void;
  enqueueFamilyConsole(panel?: "askill"): void;
  acknowledgeSiteUrls(ids: readonly number[]): void;
}

/**
 * Visual surfaces have isolated subscriptions. The controller intentionally
 * publishes only the domain whose immutable slice changed, so a Diagram save
 * projection cannot re-execute Graph, Sites, or MainApp subscribers.
 */
export function createVisualModeController(): VisualModeController {
  let state = INITIAL_STATE;
  let lastSiteRequestId = 0;
  const listeners: Record<VisualModeDomain, Set<() => void>> = {
    diagram: new Set(),
    graph: new Set(),
    sites: new Set(),
  };

  const notify = (domain: VisualModeDomain) => {
    for (const listener of listeners[domain]) listener();
  };

  return {
    subscribe(domain, listener) {
      listeners[domain].add(listener);
      return () => listeners[domain].delete(listener);
    },
    getDiagramSlice() {
      return state.diagram;
    },
    getGraphModeSlice() {
      return state.graph;
    },
    getSitesModeSlice() {
      return state.sites;
    },
    setDiagramActiveDocument(slice) {
      const current = state.diagram;
      if (
        current.workPath === slice.workPath &&
        current.activeDocument === slice.activeDocument &&
        current.recentDocuments === slice.recentDocuments
      ) {
        return;
      }
      state = { ...state, diagram: slice };
      notify("diagram");
    },
    setGraphFocusTarget(focusTarget) {
      if (state.graph.focusTarget === focusTarget) return;
      state = { ...state, graph: { ...state.graph, focusTarget } };
      notify("graph");
    },
    setGraphReferenceFocus(referenceFocus) {
      if (state.graph.referenceFocus === referenceFocus) return;
      // The walk belongs to the focus: a new (or cleared) focus invalidates it.
      state = { ...state, graph: { ...state.graph, referenceFocus, referenceWalk: null } };
      notify("graph");
    },
    setGraphReferenceWalk(referenceWalk) {
      if (state.graph.referenceWalk === referenceWalk) return;
      state = { ...state, graph: { ...state.graph, referenceWalk } };
      notify("graph");
    },
    enqueueVaultProposal(vaultId, proposalId) {
      const route = vaultProposalRoute(vaultId, proposalId);
      const request: SiteViewOpenRequest = {
        id: ++lastSiteRequestId,
        url: ACON_RESIDENT_CONNECTION.origin + route,
        connection: { ...ACON_RESIDENT_CONNECTION, route },
      };
      state = { ...state, sites: { openedUrls: [...state.sites.openedUrls, request] } };
      notify("sites");
    },
    enqueueFamilyConsole(panel) {
      const id = ++lastSiteRequestId;
      const request: SiteViewOpenRequest = panel
        ? { id, url: LOCAL_CONSOLE_PLACEHOLDER_URL, connection: { ...ACON_RESIDENT_CONNECTION, route: "/#/local/askill" } }
        : { id, url: LOCAL_CONSOLE_PLACEHOLDER_URL, launch: ACON_SITE_LAUNCH };
      state = { ...state, sites: { openedUrls: [...state.sites.openedUrls, request] } };
      notify("sites");
    },
    enqueueSiteEntry(siteId) {
      const id = ++lastSiteRequestId;
      state = { ...state, sites: { openedUrls: [...state.sites.openedUrls, { id, siteId }] } };
      notify("sites");
    },
    enqueueSiteUrls(urls) {
      const batch = buildSiteViewOpenRequests(urls, lastSiteRequestId);
      lastSiteRequestId = batch.nextId;
      if (batch.requests.length === 0) return;
      state = { ...state, sites: { openedUrls: [...state.sites.openedUrls, ...batch.requests] } };
      notify("sites");
    },
    acknowledgeSiteUrls(ids) {
      const handled = new Set(ids);
      const openedUrls = state.sites.openedUrls.filter((request) => !handled.has(request.id));
      if (openedUrls.length === state.sites.openedUrls.length) return;
      state = { ...state, sites: { openedUrls } };
      notify("sites");
    },
  };
}

export const visualModeController = createVisualModeController();

export function useDiagramModeSlice(): DiagramModeSlice {
  return useSyncExternalStore(
    (listener) => visualModeController.subscribe("diagram", listener),
    () => visualModeController.getDiagramSlice(),
    () => EMPTY_DIAGRAM_SLICE,
  );
}

export function useGraphModeSlice(): GraphModeSlice {
  return useSyncExternalStore(
    (listener) => visualModeController.subscribe("graph", listener),
    () => visualModeController.getGraphModeSlice(),
    () => INITIAL_STATE.graph,
  );
}

export function useSitesModeSlice(): SitesModeSlice {
  return useSyncExternalStore(
    (listener) => visualModeController.subscribe("sites", listener),
    () => visualModeController.getSitesModeSlice(),
    () => INITIAL_STATE.sites,
  );
}

/** Keeps native URL-event subscription and one-shot routing outside MainApp. */
export function SitesOpenRequestBridge({
  booting,
  visibleMode,
  rightWorkbenchMode,
  openPrimary,
  openRight,
}: {
  booting: boolean;
  visibleMode: string;
  rightWorkbenchMode: string | null;
  openPrimary(mode: "sites"): void;
  openRight(mode: "sites"): void;
}) {
  const { openedUrls } = useSitesModeSlice();
  const routedRequestId = useRef(0);

  useEffect(() => {
    if (booting) return;
    return subscribeSiteViewOpenRequests(visualModeController.enqueueSiteUrls);
  }, [booting]);

  useEffect(() => {
    if (booting) return;
    const requestId = unroutedSiteViewOpenRequestId(openedUrls, routedRequestId.current);
    if (requestId === null) return;
    const opensConsole = openedUrls.some((request) =>
      request.id > routedRequestId.current && (request.connection || request.launch));
    routedRequestId.current = requestId;
    // Explicit console actions reveal the primary surface unless Sites is
    // already mounted on the right. External URLs and bookmarks keep split routing.
    if (visibleMode === "pkm" && !opensConsole) {
      if (rightWorkbenchMode !== "sites") openRight("sites");
      return;
    }
    if (visibleMode !== "sites" && !(visibleMode === "pkm" && rightWorkbenchMode === "sites")) {
      openPrimary("sites");
    }
  }, [booting, openedUrls, openPrimary, openRight, rightWorkbenchMode, visibleMode]);

  return null;
}
