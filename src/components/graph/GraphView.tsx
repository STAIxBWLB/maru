import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  VaultGraphSurface, type GraphClientLayout, type GraphNodeMark, type GraphNoteTarget, type Theme,
} from "@staix/vault-mem-ui/graph-client";
import "@staix/vault-mem-ui/panel.css";
import bundledWorkerUrl from "../../lib/graph/layout.worker.ts?worker&url";
import { vaultGraphLayoutRead, vaultGraphLayoutSave, type GraphLayoutCache } from "../../lib/api";
import { createDebouncedSaver } from "../../lib/debouncedSave";
import { isInEditable, matchesShortcut } from "../../lib/diagram/shortcuts";
import { useTeardownFlush } from "../../lib/teardownSave";
import { graphSuspendGraceMs, useGraphSurfaceVisible, useSuspendedAfter } from "../../lib/graphSurfaceVisibility";
import { createMaruGraphHost, type GraphStatus } from "../../lib/graph/maruGraphHost";
import { graphNodeMatchesLocalTarget } from "../../lib/graph/target";
import { sanitizePositions } from "../../lib/graph/positions";
import { useTranslation } from "../../lib/i18n";
import { resolveReferenceNodeIds, type KgRefStep } from "../../lib/kgRefs";
import type { FavoriteKind, GraphOpenTarget, GraphSettingsV3, GraphSource } from "../../lib/settings";
import type { VaultEntry } from "../../lib/types";
import { visualModeController } from "../../lib/visualModeStore";
import type { FavoriteTarget } from "../FavoritesSection";
import { useGraphLayoutVisibility } from "./useGraphLayoutVisibility";
import "./graph.css";

interface GraphViewProps {
  workspacePath: string | null;
  entries: VaultEntry[];
  focusTarget: GraphOpenTarget | null;
  onFocusTargetChange: (target: GraphOpenTarget | null) => void;
  onOpenEntry: (entry: VaultEntry) => void;
  onGraphChanged?: (workspacePath: string) => void;
  onCreateNote: (target: string) => void;
  graphSettings: GraphSettingsV3;
  onGraphSettingsChange: (next: GraphSettingsV3) => void;
  isFavorite: (kind: FavoriteKind, relPath: string) => boolean;
  onToggleFavorite: (target: FavoriteTarget) => void;
  /** KG reference-focus mode (kg_refs Phase 4): vault-relative node paths the
   *  active document references + a nonce re-arming focus. */
  referenceFocus?: {
    /** Owner controls which selection changes clear the focus. */
    source: "editor" | "drafts" | "gap";
    docPath: string;
    /** Root the nodePaths are relative to — the document's workspace, which is
     *  not necessarily the graph's data path. */
    docRoot: string;
    nodePaths: string[];
    /** Grouped by citing paragraph, in document order. */
    steps: KgRefStep[];
    nonce: number;
  } | null;
  onExitReferenceFocus?: () => void;
}

// Vite dev serves the provider's prebuilt worker. The production bundle
// contains only the layout module, with a fixed URL (vite.config.ts).
const layoutWorkerUrl = import.meta.env.DEV
  ? "/node_modules/@staix/vault-mem-ui/dist/panel.js"
  : bundledWorkerUrl;
const SAVE_DEBOUNCE_MS = 1500;

function currentTheme(preference: GraphSettingsV3["display"]["theme"]): Theme {
  const resolved = preference === "app" ? document.documentElement.dataset.theme : preference;
  return { mode: resolved === "dark" ? "dark" : "light" };
}

const EMPTY: GraphStatus["notes"] = [];

export function GraphView(props: GraphViewProps) {
  const { workspacePath, graphSettings, entries, referenceFocus, focusTarget, isFavorite } = props;
  const { source, display } = graphSettings;
  const { t } = useTranslation();
  const root = useRef<HTMLDivElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const [mount, setMount] = useState<HTMLDivElement | null>(null);
  const [status, setStatus] = useState<GraphStatus | null>(null);
  const [selectionVersion, setSelectionVersion] = useState<number | null>(null);
  const [layout, setLayout] = useState<GraphClientLayout>();
  const [sized, setSized] = useState(false);
  const visible = useGraphSurfaceVisible();
  useGraphLayoutVisibility(mount, visible);
  const suspended = useSuspendedAfter(!visible, useMemo(graphSuspendGraceMs, []));
  const [search, setSearch] = useState(false);
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState<{ target: GraphNoteTarget; key: number } | null>(null);
  const [step, setStep] = useState(0);
  const [paused, setPaused] = useState(false);

  useEffect(() => {
    // Keep focus in a neighboring editor or terminal if it is still in use.
    if (!isInEditable(document.activeElement)) root.current?.focus({ preventScroll: true });
  }, []);

  useLayoutEffect(() => {
    if (!mount) return;
    if (typeof ResizeObserver === "undefined") { setSized(true); return; }
    const observer = new ResizeObserver(([box]) => {
      if (box.contentRect.width > 0 && box.contentRect.height > 0) {
        setSized(true);
        observer.disconnect();
      }
    });
    observer.observe(mount);
    return () => observer.disconnect();
  }, [mount]);

  // GraphModeAdapter keys this component by source + resolved root. Keep a
  // stable client store across watcher deltas, favorite changes and theme flips.
  const [initial] = useState(() => ({ entries, theme: currentTheme(display.theme) }));
  const changed = useRef(props.onGraphChanged);
  useLayoutEffect(() => { changed.current = props.onGraphChanged; });
  const host = useMemo(() => mount && workspacePath ? createMaruGraphHost({
    mount, workspacePath, source, ...initial, onStatus: setStatus,
    onGraphChanged: path => changed.current?.(path),
  }) : null, [mount, workspacePath, source, initial]);
  useEffect(() => { if (visible) host?.updateEntries(entries); }, [host, entries, visible]);
  useEffect(() => {
    if (!host) return;
    const update = () => host.updateTheme(currentTheme(display.theme));
    update();
    if (display.theme !== "app") return;
    const observer = new MutationObserver(update);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => observer.disconnect();
  }, [host, display.theme]);

  useEffect(() => {
    if (!workspacePath) return;
    let active = true;
    void vaultGraphLayoutRead(workspacePath).then(cache => {
      if (active) setLayout({
        positions: sanitizePositions(cache?.positions ?? {}),
        pinnedIds: Array.isArray(cache?.pinnedIds) ? cache.pinnedIds : [],
      });
    });
    return () => { active = false; };
  }, [workspacePath]);
  const saver = useMemo(() => workspacePath
    ? createDebouncedSaver<GraphLayoutCache>(payload => vaultGraphLayoutSave(workspacePath, payload), SAVE_DEBOUNCE_MS)
    : null, [workspacePath]);
  useTeardownFlush(saver, payload => workspacePath
    ? { workPath: workspacePath, filePath: ".maru/cache/graph-layout.json", content: JSON.stringify(payload) }
    : null, t);

  const notes = status?.notes ?? EMPTY;
  const byPath = useMemo(() => new Map(entries.map(entry => [entry.relPath, entry])), [entries]);
  const open = (note: GraphNoteTarget) => {
    const entry = byPath.get(note.path);
    if (entry) props.onOpenEntry(entry);
    else if (!note.path) {
      const missing = notes.find(row => row.id === note.id && !row.path);
      if (missing) props.onCreateNote(missing.label);
    }
  };
  const local = focusTarget?.source === source ? focusTarget.localTarget : null;
  const focused = local && notes.find(note => {
    const entry = byPath.get(note.path);
    return entry && graphNodeMatchesLocalTarget(entry, local);
  });
  // A new handoff can point at the same note. Use request identity, never
  // a label or a basename, so collisions and repeated clicks both work.
  const [request, setRequest] = useState({ local, key: 0 });
  if (request.local !== local) {
    setRequest({ local, key: request.key + 1 });
    setPicked(null);
  }

  const refs = useMemo(() => {
    if (!referenceFocus) return null;
    const nodes = notes.map(n => ({ id: n.id, relPath: n.path || null }));
    const resolve = (paths: string[]) =>
      resolveReferenceNodeIds(nodes, paths, referenceFocus.docRoot, workspacePath);
    const ids = resolve(referenceFocus.nodePaths);
    const steps = referenceFocus.steps.map(s => ({ paragraph: s.paragraph, ids: resolve(s.nodePaths) }))
      .filter(s => s.ids.size);
    return { ids, steps };
  }, [referenceFocus, notes, workspacePath]);
  const total = refs?.steps.length ?? 0;
  const leg = refs?.steps[step];
  const highlighted = leg?.ids ?? refs?.ids;
  const goToStep = useCallback((next: number) => {
    setPicked(null);
    setStep(next);
  }, []);
  useEffect(() => {
    goToStep(0);
    setPaused(false);
  }, [referenceFocus, goToStep]);
  useEffect(() => {
    if (!leg || total < 2) return;
    visualModeController.setGraphReferenceWalk({ step, total, paragraph: leg.paragraph, paused });
    const timer = !paused && step + 1 < total ? window.setTimeout(() => {
      goToStep(step + 1);
      if (step + 2 === total) setPaused(true);
    }, 2400) : undefined;
    return () => {
      window.clearTimeout(timer);
      visualModeController.setGraphReferenceWalk(null);
    };
  }, [leg, step, total, paused, goToStep]);
  const reference = highlighted && notes.find(n => highlighted.has(n.id));
  // The last page can arrive before the client replaces its canvas. Keep the
  // old selection's key until the client reports its reset, or the outgoing
  // canvas consumes the new key. Clearing within one graph keeps the same key.
  const version = selectionVersion ?? status?.graphVersion;
  const pick = picked && notes.find(n => picked.target.path
    ? n.path === picked.target.path : !n.path && n.id === picked.target.id);
  const focus = pick ? { target: pick, key: `pick:${version}:${picked.key}` }
    : reference ? { target: reference, key: `ref:${version}:${referenceFocus?.nonce}:${step}:${reference.id}` }
    : focused ? { target: focused, key: `local:${version}:${request.key}:${focused.id}` } : null;
  const marks = useMemo(() => {
    const result = new Map<string, GraphNodeMark>();
    for (const note of notes) {
      const favorite = note.path && isFavorite("file", note.path);
      const marked = highlighted?.has(note.id);
      if (favorite || marked) result.set(note.id, {
        badge: (favorite ? "★ " : "") + (marked ? "◆ " : ""),
        label: [favorite && t("favorites.title"), marked && t("graph.focus.active")].filter(Boolean).join(", "),
      });
    }
    return result;
  }, [notes, isFavorite, highlighted, t]);
  const matches = useMemo(() => {
    const term = query.trim().toLowerCase();
    return term ? notes.filter(n => (n.label + " " + n.path).toLowerCase().includes(term)).slice(0, 20) : [];
  }, [query, notes]);
  const changeSource = (next: GraphSource) => {
    if (next === source) return;
    props.onFocusTargetChange(null);
    props.onExitReferenceFocus?.();
    props.onGraphSettingsChange({ ...graphSettings, source: next });
  };
  return (
    <div className="graph-view" ref={root} tabIndex={-1} data-testid="graph-mode" data-graph-theme={display.theme}
      onKeyDown={event => {
        if (event.nativeEvent.isComposing) return;
        // The client clears its own canvas selection and prevents default
        // on Escape. The enclosing focus bar and walk still need to exit.
        if (event.key === "Escape" && !event.metaKey && !event.ctrlKey && !event.altKey) {
          if (search) {
            event.preventDefault();
            event.stopPropagation();
            setSearch(false);
            root.current?.focus({ preventScroll: true });
            return;
          }
          setPicked(null);
          if (referenceFocus) props.onExitReferenceFocus?.();
          if (local) props.onFocusTargetChange(null);
          return;
        }
        if (event.defaultPrevented) return;
        if (matchesShortcut(event.nativeEvent, { key: "f", mod: true, shift: false, alt: false }) ||
            (event.key === "/" && !event.metaKey && !event.ctrlKey && !event.altKey && !isInEditable(event.target))) {
          event.preventDefault();
          event.stopPropagation();
          setSearch(true);
          searchInput.current?.focus();
        }
      }}>
      <div className="graph-host-bar" data-testid="graph-toolbar">
        <div role="group" aria-label={t("graph.source.label")}>
          {(["vault", "workspace"] as const).map(key => (
            <button type="button" key={key} aria-pressed={key === source} data-testid={`graph-source-${key}`}
              onClick={() => changeSource(key)}>{t(`graph.source.${key}`)}</button>
          ))}
        </div>
        <button type="button" data-testid="graph-search-toggle" aria-expanded={search}
          onClick={() => setSearch(!search)}>{t("graph.searchPlaceholder")}</button>
        <button type="button" onClick={() => host?.refresh()}>{t("graph.overlay.refresh")}</button>
        {status && status.mode !== "vault" && <span role="status" data-testid="graph-read-only">
          {t(status.mode === "workspace" ? "graph.readOnly.workspace" : "graph.readOnly.vault")}
        </span>}
        {status?.overlayFailed && <span role="status">{t("graph.hint.noEnrichment")}</span>}
      </div>
      {search && <div className="graph-host-search">
        <input ref={searchInput} type="search" data-testid="graph-search" aria-label={t("graph.searchPlaceholder")} autoFocus
          placeholder={t("graph.searchPlaceholder")} value={query} onChange={event => setQuery(event.target.value)} />
        {matches.map(note => <button type="button" key={note.id} onClick={() => {
          setPicked({ target: note, key: performance.now() });
          setSearch(false);
          mount?.querySelector<HTMLElement>('[role="application"]')?.focus();
        }}>{note.label}</button>)}
      </div>}
      {local && <div className="graph-host-bar" data-testid="graph-focus-bar">
        {focused ? focused.label : t("graph.focus.missing")}
        <button type="button" onClick={() => props.onFocusTargetChange(null)}>{t("graph.focus.exit")}</button>
      </div>}
      {refs && <div className="graph-host-bar" data-testid="graph-ref-focus-bar" data-ref-focus-empty={refs.ids.size ? undefined : "true"}>
        {refs.ids.size ? t("kgref.focusBar", { count: String(refs.ids.size) }) : t("kgref.focusBarEmpty")}
        {total > 1 && <div data-testid="graph-ref-walk">
          <button type="button" data-testid="graph-ref-walk-prev" disabled={!step} onClick={() => { goToStep(step - 1); setPaused(true); }}>{t("kgref.walk.prev")}</button>
          <button type="button" data-testid="graph-ref-walk-play" onClick={() => {
            if (paused && step === total - 1) goToStep(0);
            setPaused(!paused);
          }}>{t(paused ? "kgref.walk.play" : "kgref.walk.pause")}</button>
          <button type="button" data-testid="graph-ref-walk-next" disabled={step >= total - 1} onClick={() => { goToStep(step + 1); setPaused(true); }}>{t("kgref.walk.next")}</button>
          <span data-testid="graph-ref-walk-label">{t("kgref.walk.step", { step: String(step + 1), total: String(total) })}</span>
        </div>}
        <button type="button" data-testid="graph-ref-focus-exit" onClick={props.onExitReferenceFocus}>{t("graph.focus.exit")}</button>
      </div>}
      <div className="graph-client" ref={setMount}>
        {suspended ? <div data-testid="graph-canvas-suspended" /> : host && layout && sized &&
          <VaultGraphSurface
            host={host}
            layoutWorkerUrl={layoutWorkerUrl}
            initialLayout={layout}
            onLayoutSave={next => {
              setLayout(next);
              saver?.schedule({ ...next, positions: sanitizePositions(next.positions), version: 2 });
            }}
            onOpenNote={open}
            onSelectionChange={target => setSelectionVersion(target ? status?.graphVersion ?? null : null)}
            focus={focus}
            marks={marks}
            inspectorActions={target => {
              if (!target.path) return <button className="vmem-button" type="button"
                onClick={() => open(target)}>{t("graph.createNote")}</button>;
              const entry = byPath.get(target.path);
              if (!entry) return null;
              const starred = isFavorite("file", entry.relPath);
              return <button type="button" className="vmem-button" aria-pressed={starred} data-testid="graph-favorite"
                onClick={() => props.onToggleFavorite({ kind: "file", relPath: entry.relPath, label: entry.title })}>
                {t(starred ? "graph.menu.unfavorite" : "graph.menu.favorite")}
              </button>;
            }}
          />}
      </div>
    </div>
  );
}
