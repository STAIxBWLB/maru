import {
  ChevronDown,
  ChevronUp,
  Code2,
  FileText,
  Maximize2,
  Minimize2,
  PanelBottom,
  PanelLeftClose,
  PanelLeftOpen,
  PanelRight,
  Palette,
  Plus,
  Search,
  SquareTerminal,
  Waypoints,
  X,
} from "lucide-react";
import type React from "react";
import { useSurfaceOpen } from "../lib/usageLog";
import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  terminalAvailable,
  terminalAck,
  terminalClear,
  terminalCopySelection,
  terminalInputBatch,
  terminalKill,
  terminalRequestFull,
  terminalResize,
  terminalSearch,
  terminalSelection,
  terminalSetVisibility,
  terminalScroll,
  terminalSpawn,
  terminalText,
  createTerminalSessionHandle,
  decodeTerminalWireFrame,
  type TerminalInputCommand,
  type TerminalSessionHandle,
  type TerminalSpawnHandle,
  type TerminalStreamMessage,
  type TerminalSelectionCommand,
  type TerminalSearchDirection,
  type TerminalSearchMatch,
} from "../lib/api";
import { isAgentKind } from "../lib/agentCapabilities";
import { clipboardReadText, clipboardWriteText } from "../lib/clipboard";
import { useTranslation } from "../lib/i18n";
import { recordShellSurfaceRender } from "../lib/shellSurfaceRenderProbe";
import {
  dispatchTerminalPanelTabs,
  setTerminalPanelError,
  useTerminalActiveContextSlice,
  useTerminalErrorSlice,
  useTerminalLayoutSlice,
  useTerminalRequestSlice,
  useTerminalTabsSlice,
  type TerminalPanelScope,
} from "../lib/terminalPanelStore";
import { GraphSurfaceVisibilityContext, graphPanelMounted } from "../lib/graphSurfaceVisibility";
import { getTerminalRuntimeController } from "../lib/terminalRuntimeController";
import type { TerminalPanelCommands } from "../lib/terminalSurfaceAdapter";
import type {
  MaruSettings,
  TerminalTheme,
  ToolPanelSurface,
} from "../lib/settings";
import { terminalShortcutActionForEvent } from "../lib/terminalShortcuts";
import { TerminalInputPump } from "../lib/terminalInputPump";
import {
  NativeTerminalView,
  type NativeTerminalViewHandle,
  cancelTerminalPressFixup,
} from "./NativeTerminalView";
import {
  activeItemMention,
  buildAgentResumeArgs,
  buildMaruContextEnv,
  buildTerminalLaunchArgs,
  createTerminalTab,
  createTerminalTask,
  describeActiveContextChip,
  isRelaunchableTab,
  mergeMaruTerminalEnv,
  pathMention,
  persistTerminalState,
  resolveExistingLaunchTaskId,
  selectTerminalSplitLeftTabId,
  selectTerminalTabByIndex,
  shouldSuppressTerminalHoverMouseEvent,
  shouldCloseTerminalSplitAfterTabClose,
  shouldAutoLaunchTerminal,
  tabsForTask,
  TERMINAL_LAUNCHERS,
  terminalCommandPreview,
  terminalHookEventToStatus,
  terminalTabStatus,
  terminalTaskStatus,
  type AttachMentionStyle,
  type TerminalKind,
} from "../lib/terminal";

interface TerminalPanelProps {
  scope: TerminalPanelScope;
  commands: TerminalPanelCommands;
  graphNode: React.ReactNode;
}

export interface TerminalLaunchRequest {
  kind: TerminalKind;
  nonce: number;
  title?: string | null;
  cwd?: string | null;
  command?: string | null;
  extraArgs?: string[] | null;
  extraEnv?: Record<string, string> | null;
  /** False when the request already owns a complete provider argv. */
  prependContextArgs?: boolean;
  taskId?: string | null;
  /** Force a brand-new task (sidebar "+"), ignoring the active task. */
  forceNewTask?: boolean;
}

/** Imperative surface so App can attach files to a focused agent session. */
export interface TerminalPanelHandle {
  hasFocusedAgent: () => boolean;
  hasFocus: () => boolean;
  closeFocusedSurface: () => boolean;
  attachActiveItem: () => boolean;
  attachPath: (relPath: string | null, absPath: string | null) => boolean;
}

interface TerminalStatusEvent {
  sessionId: string;
  status: string;
  agentSessionId?: string | null;
}

export interface TerminalFocusState {
  open: boolean;
  searchOpen: boolean;
  renamingTaskId: string | null;
}

export interface TerminalStreamCursor {
  generation: string;
  lastSeq: number;
}

export function terminalFrameDisposition(
  current: TerminalStreamCursor | null | undefined,
  generation: string,
  seq: number,
  prevSeq: number,
  patch: boolean,
): "apply" | "duplicate" | "resync" {
  if (current?.generation === generation && seq <= current.lastSeq) return "duplicate";
  if (patch && (!current || current.generation !== generation || current.lastSeq !== prevSeq)) {
    return "resync";
  }
  return "apply";
}

const MIN_HEIGHT = 160;
const MAX_HEIGHT = 520;
// Right-dock floor: below 390px the header's first row can no longer hold the
// surface tabs together with the theme control and the window buttons, and
// they wrap off onto a row of their own. Measured, plus a little headroom.
const MIN_WIDTH = 400;
const MIN_MAIN_WIDTH = 360;

export function shouldFocusTerminalInput(state: TerminalFocusState): boolean {
  return state.open && !state.searchOpen && state.renamingTaskId === null;
}

/** Decides the window-activation focus repair. `ownsFocus` (the activating
 *  click already DOM-focused this terminal's textarea) must repair even with
 *  no seeded tab: on first-ever first-mouse activation the textarea is
 *  DOM-focused but key-dead, and treating it as "someone else has focus"
 *  is exactly the bug. Without ownership, keep the strict no-steal rules. */
export function terminalActivationFocusAction(args: {
  seededTabId: string | null;
  focusedTabId: string | null;
  ownsFocus: boolean;
  activeElementIsBody: boolean;
  focusState: TerminalFocusState;
}): "refocus" | "none" {
  if (!args.focusedTabId) return "none";
  if (!shouldFocusTerminalInput(args.focusState)) return "none";
  if (!args.ownsFocus) {
    if (args.seededTabId !== args.focusedTabId) return "none";
    if (!args.activeElementIsBody) return "none";
  }
  return "refocus";
}

export function cancelTerminalLayoutRefresh(
  rafRef: React.MutableRefObject<number | null>,
  cancelAnimationFrameFn: (handle: number) => void = window.cancelAnimationFrame,
): boolean {
  if (rafRef.current == null) return false;
  cancelAnimationFrameFn(rafRef.current);
  rafRef.current = null;
  return true;
}

export function refreshFocusedTerminal(
  handle: NativeTerminalViewHandle | null | undefined,
  state: TerminalFocusState,
): boolean {
  if (!handle || !state.open) return false;
  handle.refreshLayout({ focus: false });
  if (shouldFocusTerminalInput(state)) handle.focus();
  return true;
}

export function resolveTerminalCommand(
  kind: TerminalKind,
  requestCommand: string | null | undefined,
  launcherCommand: string | null | undefined,
  commandOverrides: MaruSettings["ai"]["commandOverrides"],
): string | null {
  return (
    requestCommand ??
    launcherCommand ??
    (kind === "shell" ? null : commandOverrides[kind]) ??
    null
  );
}

function pathBaseName(value: string | null): string | null {
  if (!value) return null;
  const trimmed = value.replace(/[/\\]+$/, "");
  const idx = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return idx >= 0 ? trimmed.slice(idx + 1) : trimmed;
}

function isTextEditingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.closest(".native-terminal-view")) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName.toLowerCase();
  return tag === "input" || tag === "textarea" || tag === "select";
}

export const TerminalPanel = memo(
  forwardRef<TerminalPanelHandle, TerminalPanelProps>(function TerminalPanel(
    {
      scope,
      commands,
      graphNode,
    },
    ref,
  ) {
    recordShellSurfaceRender("TerminalPanel");
    const { t } = useTranslation();
    const state = useTerminalTabsSlice();
    const layout = useTerminalLayoutSlice();
    const activeContext = useTerminalActiveContextSlice();
    const launchRequest = useTerminalRequestSlice();
    const error = useTerminalErrorSlice();
    const dispatch = useCallback(dispatchTerminalPanelTabs, []);
    const settings = commands.getSettings();
    const { cwd } = scope;
    const {
      open,
      height,
      dock,
      width,
      splitOpen,
      splitRatio,
      maximized,
      activeSurface,
      terminalTheme: _terminalTheme,
      graphTheme,
    } = layout;
    const {
      onOpenChange,
      onHeightChange,
      onDockChange,
      onWidthChange,
      onSplitOpenChange,
      onSplitRatioChange,
      onMaximizedChange,
      onSurfaceChange,
      onTerminalThemeChange,
      onGraphThemeChange,
    } = commands;
    void _terminalTheme;
    // Process-scoped owner for native resources. The existing per-instance refs
    // below continue to provide component-local render interaction until their
    // lifecycle registrations have completed; no controller object is exposed
    // through the observable terminal state.
    const runtimeController = getTerminalRuntimeController();
    void runtimeController;
    const [draftHeight, setDraftHeight] = useState(height);
    const [draftWidth, setDraftWidth] = useState(width);
    const [draftSplitRatio, setDraftSplitRatio] = useState(splitRatio);
    const [rightTabId, setRightTabId] = useState<string | null>(null);
    const [focusedGroup, setFocusedGroup] = useState<"left" | "right">("left");
    const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
    const [renamingTaskId, setRenamingTaskId] = useState<string | null>(null);
    const setError = useCallback(setTerminalPanelError, []);
    const handlesRef = useRef(runtimeController.registry<NativeTerminalViewHandle>("native-view-handles"));
    const terminalPanelRootRef = useRef<HTMLElement | null>(null);
    const terminalBodyRef = useRef<HTMLDivElement | null>(null);
    const searchInputRef = useRef<HTMLInputElement | null>(null);
    const sessionByTabRef = useRef(runtimeController.registry<string>("session-by-tab"));
    const tabBySessionRef = useRef(runtimeController.registry<string>("tab-by-session"));
    const handleBySessionRef = useRef(runtimeController.registry<TerminalSessionHandle>("session-handles"));
    const channelsBySessionRef = useRef(runtimeController.registry<TerminalSpawnHandle["channel"]>("channels"));
    const streamSeqBySessionRef = useRef(runtimeController.registry<{ generation: string; lastSeq: number }>("stream-cursors"));
    const pendingFramesRef = useRef(runtimeController.registry<TerminalStreamMessage[]>("pending-frames"));
    const visibilityBySessionRef = useRef(runtimeController.registry<boolean>("visibility"));
    // Bumped (paced) when a visibility send fails, re-running the visibility
    // effect: a ref delete alone never re-triggers it, and a hidden->visible
    // send that stays lost parks the backend frame emitter until refocus.
    const [visibilityRetryNonce, setVisibilityRetryNonce] = useState(0);
    const inputPumpsRef = useRef(runtimeController.registry<TerminalInputPump>("input-pumps"));
    const cancelledSessionsRef = useRef(runtimeController.registrySet("cancelled-sessions"));
    const disposedRef = useRef(runtimeController.isDisposed);
    const handleRefCallbacksRef = useRef(runtimeController.registry<(handle: NativeTerminalViewHandle | null) => void>("native-handle-callbacks"));
    // One stable handler object per session so NativeTerminalView's memo() can
    // bail out — inline closures here would re-render every grid on any state
    // change. Pruned when the session ends.
    const sessionHandlersRef = useRef(runtimeController.registry<{
          onInput: (command: TerminalInputCommand) => void;
          onResize: (cols: number, rows: number) => void;
          onScroll: (delta: number) => void;
          onFocusOwnership: () => void;
          onSelection: (command: TerminalSelectionCommand) => Promise<void>;
          onCopySelection: () => Promise<string>;
          onContextCopy: () => void;
          onContextPaste: () => void;
          onContextSelectAll: () => void;
          onContextFind: () => void;
          onContextClear: () => void;
          canForwardMouse: () => boolean;
        }>("session-handlers"));
    // Whether each session's program has requested a mouse mode; lets us stop
    // suppressing hover so TUIs (claude/codex) receive it.
    const mouseModesBySessionRef = useRef(runtimeController.registry<boolean>("mouse-modes"));
    const [searchOpen, setSearchOpen] = useState(false);
    const [searchQuery, setSearchQuery] = useState("");
    const [searchCaseSensitive, setSearchCaseSensitive] = useState(false);
    const [searchMatchesBySession, setSearchMatchesBySession] = useState<
      Record<string, TerminalSearchMatch | null>
    >({});
    const [graphMounted, setGraphMounted] = useState(activeSurface === "graph");
    const [resizeReadySessions, setResizeReadySessions] = useState<Record<string, true>>({});
    const seqRef = useRef(1);
    const taskSeqRef = useRef(1);
    const autoLaunchRef = useRef(false);
    const handledLaunchRequestRef = useRef<number | null>(null);
    const focusedTabIdRef = useRef<string | null>(null);
    const lastActualFocusTabRef = useRef<string | null>(null);
    const restoreFocusTabRef = useRef<string | null>(null);
    const appActiveRef = useRef(
      typeof document === "undefined" ? true : document.hasFocus(),
    );
    const suppressTerminalMouseUntilRef = useRef(0);
    // Lifecycle of a pointer gesture that began while the app was inactive:
    // "down" while pressed, "done" once released. Lets restore() skip arming
    // the mouse grace when native activation lands after the activating
    // click's pointerup — arming then would eat a fast second TUI click.
    const inactiveGestureRef = useRef<"none" | "down" | "done">("none");
    const layoutRefreshRafRef = useRef<number | null>(null);
    const terminalVisible = open && activeSurface === "terminal";
    useSurfaceOpen(cwd, terminalVisible ? "terminal" : null);
    const terminalFocusStateRef = useRef<TerminalFocusState>({
      open: terminalVisible,
      searchOpen,
      renamingTaskId,
    });

    // Keep-alive spans surface toggles while the panel is open (preserves
    // graph layout state); a closed panel releases the graph node even while
    // Graph is still the selected surface (#327). While open but hidden, the
    // context below lets GraphView stop layout and suspend its renderer.
    useEffect(() => {
      setGraphMounted((prev) => graphPanelMounted(prev, open, activeSurface));
    }, [activeSurface, open]);
    const graphVisible = open && activeSurface === "graph";
    useSurfaceOpen(cwd, graphVisible ? "panel:graph" : null);

    // Surface activation moves focus into the graph root so its focus-scoped
    // shortcuts work without requiring a canvas click first (the keep-alive
    // above means GraphView's own mount-focus only fires once per mount).
    const graphHostRef = useRef<HTMLDivElement | null>(null);
    useEffect(() => {
      if (!open || activeSurface !== "graph") return;
      const active = document.activeElement;
      if (
        active instanceof HTMLElement &&
        (active.isContentEditable ||
          ["INPUT", "TEXTAREA", "SELECT"].includes(active.tagName))
      ) {
        return;
      }
      graphHostRef.current
        ?.querySelector<HTMLElement>(".graph-view")
        ?.focus({ preventScroll: true });
    }, [open, activeSurface]);

    const injectContext = settings.terminal.injectActiveContext ?? true;
    const attachStyle: AttachMentionStyle = settings.terminal.attachMentionStyle ?? "mention";

    const activeTaskId = state.activeTaskId;
    const activeTaskTabs = useMemo(
      () => tabsForTask(state, activeTaskId),
      [state, activeTaskId],
    );
    const activeTask = state.tasks.find((task) => task.id === activeTaskId) ?? null;
    const activeTab = activeTaskTabs.find((tab) => tab.id === state.activeTabId) ?? null;
    const rightTab = activeTaskTabs.find((tab) => tab.id === rightTabId) ?? null;
    const splitLeftTabId = selectTerminalSplitLeftTabId(
      activeTaskTabs,
      state.activeTabId,
      rightTabId,
    );
    const splitLeftTab = activeTaskTabs.find((tab) => tab.id === splitLeftTabId) ?? null;
    const canRunTerminal = useMemo(() => terminalAvailable(), []);
    const headerCwd = activeTask?.cwd ?? cwd;

    // WKWebView can leave the window's key first-responder detached from the
    // webview after a first-mouse activation, and no DOM focus() call can
    // repair that — the textarea looks focused but receives no keys. Asking
    // the native window to re-assert focus re-arms the responder at the
    // AppKit level. CAUTION: setFocus resolving can reset the webview's DOM
    // focus (observed as a textarea blur right after the call), so callers
    // MUST re-assert DOM focus after the returned promise settles, and this
    // must never run on ordinary in-app clicks where the window is already
    // key — there it only destroys the focus the click just established.
    const nativeWindowRefocus = useCallback((): Promise<void> => {
      if (!canRunTerminal) return Promise.resolve();
      return import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) => getCurrentWindow().setFocus())
        .catch(() => {});
    }, [canRunTerminal]);

    useEffect(() => {
      setDraftHeight(height);
    }, [height]);

    useEffect(() => {
      setDraftWidth(width);
    }, [width]);

    useEffect(() => {
      setDraftSplitRatio(splitRatio);
    }, [splitRatio]);

    const applyStreamFrame = useCallback(
      (
        message: Extract<TerminalStreamMessage, { kind: "frame" }>,
        handle: NativeTerminalViewHandle,
      ) => {
        const { sessionId, generation, seq, prevSeq } = message;
        const frame = decodeTerminalWireFrame(message.frame);
        const sessionHandle = handleBySessionRef.current.get(sessionId);
        if (sessionHandle && sessionHandle.generation !== generation) return;
        const messageHandle = sessionHandle ?? createTerminalSessionHandle(sessionId, generation);
        const current = streamSeqBySessionRef.current.get(sessionId);
        const disposition = terminalFrameDisposition(
          current,
          generation,
          seq,
          prevSeq,
          Boolean(frame.dirtyRows),
        );
        if (disposition === "duplicate") {
          void terminalAck(messageHandle, seq).catch(() => {});
          return;
        }
        const applied = disposition === "apply" && handle.applyFrame(frame);
        // Ack regardless (credit is about delivery, not application), but only
        // advance the cursor on a frame that actually landed. Otherwise a
        // dropped patch followed by a failed requestFull would let the next
        // patch look contiguous and paper over the missing rows for good.
        if (applied) streamSeqBySessionRef.current.set(sessionId, { generation, lastSeq: seq });
        void terminalAck(messageHandle, seq).catch(() => {});
        if (!applied) {
          void terminalRequestFull(messageHandle).catch(() => {});
          return;
        }
        const mouse = frame.mouse;
        mouseModesBySessionRef.current.set(
          sessionId,
          Boolean(mouse && (mouse.click || mouse.motion || mouse.drag)),
        );
        const tabId = tabBySessionRef.current.get(sessionId);
        if (tabId && tabId !== focusedTabIdRef.current) {
          dispatch({ type: "markAttention", sessionId });
        }
      },
      [dispatch],
    );

    const handleTerminalStreamMessage = useCallback(
      (message: TerminalStreamMessage) => {
        if (disposedRef.current) {
          if (message.kind === "frame") {
            void terminalAck(
              handleBySessionRef.current.get(message.sessionId) ??
                createTerminalSessionHandle(message.sessionId, message.generation),
              message.seq,
            ).catch(() => {});
          }
          return;
        }
        const cancelled = cancelledSessionsRef.current.has(message.sessionId);
        if (cancelled && message.kind === "frame") {
          void terminalAck(
            handleBySessionRef.current.get(message.sessionId) ??
              createTerminalSessionHandle(message.sessionId, message.generation),
            message.seq,
          ).catch(() => {});
          return;
        }
        if (cancelled && message.kind === "fault") return;
        const sessionHandle = handleBySessionRef.current.get(message.sessionId);
        if (sessionHandle && sessionHandle.generation !== message.generation) return;
        if (message.kind === "frame") {
          const tabId = tabBySessionRef.current.get(message.sessionId);
          const handle = tabId ? handlesRef.current.get(tabId) : null;
          if (!handle) {
            const pending = pendingFramesRef.current.get(message.sessionId) ?? [];
            pending.push(message);
            pendingFramesRef.current.set(message.sessionId, pending.slice(-2));
            // Ack even while buffered: the backend only allows two unacked
            // frames, so withholding acks here stalls the emitter permanently
            // if the handle attaches late. A seq gap resyncs via requestFull.
            void terminalAck(
              sessionHandle ?? createTerminalSessionHandle(message.sessionId, message.generation),
              message.seq,
            ).catch(() => {});
            return;
          }
          applyStreamFrame(message, handle);
          return;
        }
        if (message.kind === "fault") {
          setError(message.message);
          return;
        }

        const tabId = tabBySessionRef.current.get(message.sessionId);
        if (tabId) sessionByTabRef.current.delete(tabId);
        tabBySessionRef.current.delete(message.sessionId);
        handleBySessionRef.current.delete(message.sessionId);
        channelsBySessionRef.current.delete(message.sessionId);
        streamSeqBySessionRef.current.delete(message.sessionId);
        pendingFramesRef.current.delete(message.sessionId);
        visibilityBySessionRef.current.delete(message.sessionId);
        inputPumpsRef.current.get(message.sessionId)?.fail();
        inputPumpsRef.current.delete(message.sessionId);
        cancelledSessionsRef.current.delete(message.sessionId);
        sessionHandlersRef.current.delete(message.sessionId);
        mouseModesBySessionRef.current.delete(message.sessionId);
        setResizeReadySessions((current) => {
          const next = { ...current };
          delete next[message.sessionId];
          return next;
        });
        if (!cancelled) {
          dispatch({
            type: "exit",
            sessionId: message.sessionId,
            exitCode: message.exitCode,
          });
        }
      },
      [applyStreamFrame, dispatch, setError],
    );

    useEffect(() => {
      if (!canRunTerminal) return;
      let disposed = false;
      const statusPromise = import("@tauri-apps/api/event").then(({ listen }) =>
        listen<TerminalStatusEvent>("terminal://status", (event) => {
          if (disposed) return;
          const status = terminalHookEventToStatus(event.payload.status);
          if (!status) return;
          dispatch({
            type: "setStatus",
            sessionId: event.payload.sessionId,
            status,
            agentSessionId: event.payload.agentSessionId ?? null,
          });
        }),
      );

      statusPromise.catch(() => {
        // The status channel is optional (agent hooks may be disabled).
      });

      return () => {
        disposed = true;
        // Wait for the listen() promises to resolve before unsubscribing,
        // otherwise we leak the registration.
        void statusPromise.then((off) => off()).catch(() => {});
      };
    }, [canRunTerminal, dispatch]);

    useEffect(() => {
      disposedRef.current = false;
      const sessionHandles = handleBySessionRef.current;
      return () => {
        disposedRef.current = true;
        cancelTerminalLayoutRefresh(layoutRefreshRafRef);
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        for (const sessionId of sessionByTabRef.current.values()) {
          const handle = sessionHandles.get(sessionId);
          if (handle) void terminalKill(handle);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        for (const pump of inputPumpsRef.current.values()) pump.fail();
        inputPumpsRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        channelsBySessionRef.current.clear();
        sessionHandles.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        streamSeqBySessionRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        pendingFramesRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        visibilityBySessionRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        cancelledSessionsRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        sessionHandlersRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        mouseModesBySessionRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        handleRefCallbacksRef.current.clear();
        // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount teardown reads each ref's live value on purpose; this effect has no deps and never re-runs mid-life
        handlesRef.current.clear();
      };
    }, []);

    // Persist task + session metadata so the sidebar repopulates with
    // relaunchable entries after a restart (PTYs themselves cannot survive).
    useEffect(() => {
      const id = window.setTimeout(() => {
        persistTerminalState(state);
      }, 400);
      return () => window.clearTimeout(id);
    }, [state]);

    // The native renderer owns terminal selection/copy. Prevent page-level
    // selection from leaking in around the terminal grid.
    useEffect(() => {
      const body = terminalBodyRef.current;
      if (!body) return;
      const onSelectStart = (event: Event) => event.preventDefault();
      body.addEventListener("selectstart", onSelectStart);
      return () => body.removeEventListener("selectstart", onSelectStart);
    }, []);

    const launch = useCallback(
      async (
        kind: TerminalKind,
        group: "left" | "right" = "left",
        request?: Omit<TerminalLaunchRequest, "kind" | "nonce">,
      ) => {
        if (!canRunTerminal) {
          setError(t("terminal.tauriRequired"));
          return;
        }
        const launcher = settings.terminal.launchers[kind];
        if (!launcher?.enabled) return;
        const resolvedCwd = request?.cwd ?? cwd;
        // Resolve the owning task in ONE place (launch owns creation). Using a
        // pure resolver avoids the stale-closure double-create bug where a
        // pre-dispatched task isn't yet visible in `state`.
        let taskId = resolveExistingLaunchTaskId(state.tasks, state.activeTaskId, {
          requestedTaskId: request?.taskId,
          forceNewTask: request?.forceNewTask,
        });
        if (!taskId) {
          taskId = `task-${Date.now()}-${taskSeqRef.current++}`;
          const taskName =
            pathBaseName(resolvedCwd) ?? `${t("terminal.task")} ${state.tasks.length + 1}`;
          dispatch({
            type: "createTask",
            task: createTerminalTask(taskId, taskName, resolvedCwd, { createdAt: Date.now() }),
          });
        }
        const tabId = `terminal-${Date.now()}-${seqRef.current++}`;
        const sessionId = `term-${
          typeof crypto !== "undefined" && "randomUUID" in crypto
            ? crypto.randomUUID()
            : `${Date.now()}-${Math.random().toString(36).slice(2)}`
        }`;
        const title = request?.title || launcher.label || t(`terminal.launcher.${kind}`);
        // Register the session↔tab mapping BEFORE spawning so the Channel can
        // deliver the first frame immediately after the backend accepts it.
        sessionByTabRef.current.set(tabId, sessionId);
        tabBySessionRef.current.set(sessionId, tabId);
        const inputPump = new TerminalInputPump(
          async (clientSeq, commands) => {
            const handle = handleBySessionRef.current.get(sessionId);
            if (!handle) throw new Error("terminal_session_not_ready");
            await terminalInputBatch(handle, clientSeq, commands);
          },
          (inputError) => {
            setError(inputError instanceof Error ? inputError.message : String(inputError));
          },
        );
        inputPumpsRef.current.set(sessionId, inputPump);
        dispatch({
          type: "create",
          tab: createTerminalTab(tabId, kind, title, {
            taskId,
            cwd: resolvedCwd,
            createdAt: Date.now(),
          }),
          activate: group !== "right",
        });
        if (group === "right") {
          setRightTabId(tabId);
          setFocusedGroup("right");
        } else {
          setFocusedGroup("left");
        }
        dispatch({ type: "attach", tabId, sessionId });
        if (!open) onOpenChange(true);
        setError(null);

        try {
          const contextEnv = buildMaruContextEnv(activeContext, sessionId, injectContext);
          const spawn = await terminalSpawn(
            sessionId,
            kind,
            resolvedCwd,
            {
              command: resolveTerminalCommand(
                kind,
                request?.command,
                launcher.command,
                settings.ai.commandOverrides,
              ),
              extraArgs: buildTerminalLaunchArgs({
                kind,
                context: activeContext,
                injectContext,
                prependContextArgs: request?.prependContextArgs,
                requestArgs: request?.extraArgs,
                launcherArgs: launcher.args,
              }),
              extraEnv: mergeMaruTerminalEnv(request?.extraEnv, contextEnv),
              cols: 120,
              rows: 30,
            },
            handleTerminalStreamMessage,
          );
          const cancelled =
            disposedRef.current ||
            cancelledSessionsRef.current.has(sessionId) ||
            sessionByTabRef.current.get(tabId) !== sessionId ||
            tabBySessionRef.current.get(sessionId) !== tabId;
          if (cancelled) {
            pendingFramesRef.current.delete(sessionId);
            visibilityBySessionRef.current.delete(sessionId);
            inputPump.fail();
            inputPumpsRef.current.delete(sessionId);
            await terminalSetVisibility(spawn.handle, false).catch(() => {});
            await terminalKill(spawn.handle).catch(() => {});
            return;
          }
          handleBySessionRef.current.set(sessionId, spawn.handle);
          channelsBySessionRef.current.set(sessionId, spawn.channel);
          inputPump.ready();
          setResizeReadySessions((current) => ({
            ...current,
            [sessionId]: true,
          }));
          window.requestAnimationFrame(() => {
            // Spawn takes long enough for the user to move on: only claim focus
            // if this tab is still the focused one and no rename/search input
            // owns the caret, otherwise launching steals keystrokes mid-typing.
            if (focusedTabIdRef.current !== tabId) return;
            if (!shouldFocusTerminalInput(terminalFocusStateRef.current)) return;
            handlesRef.current.get(tabId)?.focus();
          });
        } catch (err) {
          const cancelled =
            disposedRef.current || cancelledSessionsRef.current.delete(sessionId);
          sessionByTabRef.current.delete(tabId);
          tabBySessionRef.current.delete(sessionId);
          handleBySessionRef.current.delete(sessionId);
          channelsBySessionRef.current.delete(sessionId);
          visibilityBySessionRef.current.delete(sessionId);
          inputPumpsRef.current.get(sessionId)?.fail();
          inputPumpsRef.current.delete(sessionId);
          if (cancelled) return;
          setResizeReadySessions((current) => {
            const next = { ...current };
            delete next[sessionId];
            return next;
          });
          dispatch({ type: "fail", tabId });
          setError(err instanceof Error ? err.message : String(err));
        }
      },
      // eslint-disable-next-line react-hooks/exhaustive-deps -- settings.ai.commandOverrides is read from the outer settings object at call time; adding it here would re-create this launcher on every settings edit, not just command-override changes
      [
        activeContext,
        canRunTerminal,
        cwd,
        handleTerminalStreamMessage,
        injectContext,
        onOpenChange,
        open,
        settings.terminal.launchers,
        setError,
        state.activeTaskId,
        state.tasks,
        t,
      ],
    );

    useEffect(() => {
      if (!terminalVisible) {
        autoLaunchRef.current = false;
        return;
      }
      if (splitOpen) return;
      const launcher = shouldAutoLaunchTerminal(
        settings,
        terminalVisible,
        state.tabs.length,
      );
      if (!launcher || autoLaunchRef.current) return;
      autoLaunchRef.current = true;
      void launch(launcher);
    }, [launch, settings, splitOpen, state.tabs.length, terminalVisible]);

    useEffect(() => {
      if (!launchRequest) return;
      if (handledLaunchRequestRef.current === launchRequest.nonce) return;
      handledLaunchRequestRef.current = launchRequest.nonce;
      void launch(launchRequest.kind, focusedGroup, launchRequest);
    }, [focusedGroup, launch, launchRequest]);

    useEffect(() => {
      // Keep split session topology dormant while Graph owns the shared panel.
      // Otherwise a persisted terminal split can spawn a new hidden PTY when
      // the user opens Graph, even though no Terminal surface is visible.
      if (!terminalVisible) return;
      if (!splitOpen) {
        setRightTabId(null);
        setFocusedGroup("left");
        return;
      }

      if (rightTabId && !activeTaskTabs.some((tab) => tab.id === rightTabId)) {
        setRightTabId(null);
        setFocusedGroup("left");
        return;
      }

      if (!splitLeftTab) {
        if (rightTabId) {
          setRightTabId(null);
          setFocusedGroup("left");
          return;
        }
        const kind = settings.terminal.autoLaunch ?? "shell";
        void launch(kind, "left");
        return;
      }

      if (state.activeTabId !== splitLeftTab.id) {
        dispatch({ type: "switch", tabId: splitLeftTab.id });
      }

      if (rightTabId) return;
      const kind = splitLeftTab.kind;
      void launch(kind, "right");
    }, [
      activeTaskTabs,
      launch,
      rightTabId,
      settings.terminal.autoLaunch,
      splitLeftTab,
      splitOpen,
      state.activeTabId,
      terminalVisible,
      dispatch,
    ]);

    const closeTab = useCallback(
      (tabId: string) => {
        const sessionId = sessionByTabRef.current.get(tabId);
        if (sessionId) {
          cancelledSessionsRef.current.add(sessionId);
          const handle = handleBySessionRef.current.get(sessionId);
          if (handle) void terminalSetVisibility(handle, false).catch(() => {});
          if (handle) void terminalKill(handle).catch((killError) => {
            setError(killError instanceof Error ? killError.message : String(killError));
          });
          sessionByTabRef.current.delete(tabId);
          tabBySessionRef.current.delete(sessionId);
          inputPumpsRef.current.get(sessionId)?.fail();
          inputPumpsRef.current.delete(sessionId);
          sessionHandlersRef.current.delete(sessionId);
          mouseModesBySessionRef.current.delete(sessionId);
          visibilityBySessionRef.current.delete(sessionId);
          setResizeReadySessions((current) => {
            const next = { ...current };
            delete next[sessionId];
            return next;
          });
        }
        handlesRef.current.delete(tabId);
        handleRefCallbacksRef.current.delete(tabId);

        if (shouldCloseTerminalSplitAfterTabClose(activeTaskTabs, splitOpen, rightTabId, tabId)) {
          setRightTabId(null);
          onSplitOpenChange(false);
          setFocusedGroup("left");
        }
        dispatch({ type: "close", tabId });
      },
      [activeTaskTabs, dispatch, onSplitOpenChange, rightTabId, setError, splitOpen],
    );

    const closeTask = useCallback((taskId: string) => {
      for (const tab of state.tabs) {
        if (tab.taskId !== taskId) continue;
        const sessionId = sessionByTabRef.current.get(tab.id);
        if (sessionId) {
          cancelledSessionsRef.current.add(sessionId);
          const handle = handleBySessionRef.current.get(sessionId);
          if (handle) void terminalSetVisibility(handle, false).catch(() => {});
          if (handle) void terminalKill(handle).catch((killError) => {
            setError(killError instanceof Error ? killError.message : String(killError));
          });
          sessionByTabRef.current.delete(tab.id);
          tabBySessionRef.current.delete(sessionId);
          inputPumpsRef.current.get(sessionId)?.fail();
          inputPumpsRef.current.delete(sessionId);
          sessionHandlersRef.current.delete(sessionId);
          mouseModesBySessionRef.current.delete(sessionId);
          visibilityBySessionRef.current.delete(sessionId);
          setResizeReadySessions((current) => {
            const next = { ...current };
            delete next[sessionId];
            return next;
          });
        }
        handlesRef.current.delete(tab.id);
        handleRefCallbacksRef.current.delete(tab.id);
      }
      if (rightTab && rightTab.taskId === taskId) {
        setRightTabId(null);
        setFocusedGroup("left");
      }
      dispatch({ type: "closeTask", taskId });
    }, [dispatch, rightTab, setError, state.tabs]);

    const createTask = useCallback(() => {
      // Delegate to launch with forceNewTask so task + session are created in a
      // single place — prevents the duplicate empty-task bug.
      void launch(settings.terminal.autoLaunch ?? "shell", "left", { forceNewTask: true });
    }, [launch, settings.terminal.autoLaunch]);

    // Re-spawn a restored placeholder in place: drop the placeholder and launch
    // a fresh session in the same task, resuming the agent when we have its id.
    const relaunchTab = useCallback(
      (tabId: string) => {
        const tab = state.tabs.find((item) => item.id === tabId);
        if (!tab) return;
        const resumeArgs = buildAgentResumeArgs(tab.kind, tab.agentSessionId);
        dispatch({ type: "close", tabId });
        void launch(tab.kind, "left", {
          taskId: tab.taskId,
          cwd: tab.cwd,
          title: tab.title,
          extraArgs: resumeArgs.length > 0 ? resumeArgs : undefined,
        });
      },
      [dispatch, launch, state.tabs],
    );

    const toggleOpen = useCallback(() => {
      onOpenChange(!open);
    }, [onOpenChange, open]);

    const startResize = useCallback(
      (event: React.PointerEvent<HTMLDivElement>) => {
        event.preventDefault();
        const handle = event.currentTarget;
        const pointerId = event.pointerId;
        if (dock === "right") {
          const startX = event.clientX;
          const startWidth = draftWidth;
          let latest = startWidth;
          let resizeRaf: number | null = null;
          handle.setPointerCapture(pointerId);

          const onMove = (move: PointerEvent) => {
            if (move.pointerId !== pointerId) return;
            const viewportMax = Math.max(MIN_WIDTH, window.innerWidth - MIN_MAIN_WIDTH);
            const next = Math.min(
              viewportMax,
              Math.max(MIN_WIDTH, startWidth + startX - move.clientX),
            );
            latest = next;
            if (resizeRaf == null) {
              resizeRaf = window.requestAnimationFrame(() => {
                resizeRaf = null;
                setDraftWidth(latest);
                onWidthChange(latest);
              });
            }
          };
          const cleanup = () => {
            handle.removeEventListener("pointermove", onMove);
            handle.removeEventListener("pointerup", onEnd);
            handle.removeEventListener("pointercancel", onEnd);
            if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId);
          };
          const onEnd = (end: PointerEvent) => {
            if (end.pointerId !== pointerId) return;
            cleanup();
            if (resizeRaf != null) window.cancelAnimationFrame(resizeRaf);
            setDraftWidth(latest);
            onWidthChange(latest);
          };
          handle.addEventListener("pointermove", onMove);
          handle.addEventListener("pointerup", onEnd);
          handle.addEventListener("pointercancel", onEnd);
          return;
        }

        const startY = event.clientY;
        const startHeight = draftHeight;
        let latest = startHeight;
        let resizeRaf: number | null = null;
        handle.setPointerCapture(pointerId);

        const onMove = (move: PointerEvent) => {
          if (move.pointerId !== pointerId) return;
          const next = Math.min(
            MAX_HEIGHT,
            Math.max(MIN_HEIGHT, startHeight + startY - move.clientY),
          );
          latest = next;
          if (resizeRaf == null) {
            resizeRaf = window.requestAnimationFrame(() => {
              resizeRaf = null;
              setDraftHeight(latest);
            });
          }
        };
        const cleanup = () => {
          handle.removeEventListener("pointermove", onMove);
          handle.removeEventListener("pointerup", onEnd);
          handle.removeEventListener("pointercancel", onEnd);
          if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId);
        };
        const onEnd = (end: PointerEvent) => {
          if (end.pointerId !== pointerId) return;
          cleanup();
          if (resizeRaf != null) window.cancelAnimationFrame(resizeRaf);
          setDraftHeight(latest);
          onHeightChange(latest);
        };
        handle.addEventListener("pointermove", onMove);
        handle.addEventListener("pointerup", onEnd);
        handle.addEventListener("pointercancel", onEnd);
      },
      [dock, draftHeight, draftWidth, onHeightChange, onWidthChange],
    );

    const startSplitResize = useCallback(
      (event: React.PointerEvent<HTMLDivElement>) => {
        event.preventDefault();
        event.stopPropagation();
        const body = terminalBodyRef.current;
        if (!body) return;
        const handle = event.currentTarget;
        const pointerId = event.pointerId;
        let latest = draftSplitRatio;
        let resizeRaf: number | null = null;
        handle.setPointerCapture(pointerId);

        const update = (clientX: number) => {
          const rect = body.getBoundingClientRect();
          if (rect.width <= 0) return;
          latest = Math.min(0.7, Math.max(0.3, (clientX - rect.left) / rect.width));
          if (resizeRaf != null) return;
          resizeRaf = window.requestAnimationFrame(() => {
            resizeRaf = null;
            setDraftSplitRatio(latest);
          });
        };
        update(event.clientX);

        const cleanup = () => {
          handle.removeEventListener("pointermove", onMove);
          handle.removeEventListener("pointerup", onEnd);
          handle.removeEventListener("pointercancel", onEnd);
          if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId);
        };
        const onMove = (move: PointerEvent) => {
          if (move.pointerId !== pointerId) return;
          update(move.clientX);
        };
        const onEnd = (end: PointerEvent) => {
          if (end.pointerId !== pointerId) return;
          cleanup();
          if (resizeRaf != null) window.cancelAnimationFrame(resizeRaf);
          setDraftSplitRatio(latest);
          onSplitRatioChange(latest);
        };
        handle.addEventListener("pointermove", onMove);
        handle.addEventListener("pointerup", onEnd);
        handle.addEventListener("pointercancel", onEnd);
      },
      [draftSplitRatio, onSplitRatioChange],
    );

    const panelStyle =
      open && !maximized
        ? dock === "right"
          ? undefined
          : { height: draftHeight }
        : undefined;
    const dockTarget = dock === "right" ? "bottom" : "right";
    const dockTitle =
      dockTarget === "right" ? t("terminal.dockRight") : t("terminal.dockBottom");
    const activateSurface = (surface: ToolPanelSurface) => {
      onSurfaceChange(surface);
      if (!open) onOpenChange(true);
    };
    const splitMode = splitOpen && Boolean(rightTab);
    // Use CSS variables instead of wrapper columns so terminal-instance divs
    // stay direct children of terminal-body across split toggles.
    const splitLayoutStyle = splitMode
      ? ({
          "--terminal-split-ratio": String(draftSplitRatio),
          "--terminal-split-left": `${draftSplitRatio * 100}%`,
          "--terminal-split-right": `${(1 - draftSplitRatio) * 100}%`,
        } as React.CSSProperties)
      : undefined;
    const focusedTabId =
      focusedGroup === "right" && rightTab
        ? rightTab.id
        : splitMode
          ? splitLeftTabId
          : state.activeTabId;

    useEffect(() => {
      focusedTabIdRef.current = focusedTabId;
    }, [focusedTabId]);

    useEffect(() => {
      const visibleTabs = new Set<string>();
      if (terminalVisible) {
        if (splitMode) {
          if (splitLeftTabId) visibleTabs.add(splitLeftTabId);
          if (rightTabId) visibleTabs.add(rightTabId);
        } else if (state.activeTabId) {
          visibleTabs.add(state.activeTabId);
        }
      }
      for (const tab of state.tabs) {
        const sessionId = sessionByTabRef.current.get(tab.id);
        if (!sessionId) continue;
        const handle = handleBySessionRef.current.get(sessionId);
        if (!handle) continue;
        const visible = visibleTabs.has(tab.id);
        if (visibilityBySessionRef.current.get(sessionId) === visible) continue;
        visibilityBySessionRef.current.set(sessionId, visible);
        // On failure, uncache and schedule a paced re-run so the value is
        // resent; caching a failed send would suppress the corrective update
        // forever. Only uncache while the entry still holds the value this
        // send attempted — a late failure must not evict a newer success.
        // Retries stop once the session's generation is torn down.
        void terminalSetVisibility(handle, visible).catch(() => {
          if (visibilityBySessionRef.current.get(sessionId) !== visible) return;
          visibilityBySessionRef.current.delete(sessionId);
          window.setTimeout(() => setVisibilityRetryNonce((n) => n + 1), 250);
        });
      }
    }, [
      terminalVisible,
      resizeReadySessions,
      rightTabId,
      splitLeftTabId,
      splitMode,
      state.activeTabId,
      state.tabs,
      visibilityRetryNonce,
      dispatch,
    ]);

    // Clearing attention when a session gains focus.
    useEffect(() => {
      if (focusedTabId) dispatch({ type: "clearAttention", tabId: focusedTabId });
    }, [dispatch, focusedTabId]);

    const focusedKind = useMemo(() => {
      const tab = state.tabs.find((item) => item.id === focusedTabId);
      return tab?.kind ?? null;
    }, [focusedTabId, state.tabs]);

    const attachMention = useCallback(
      (mention: string | null): boolean => {
        if (!mention) return false;
        const tabId = focusedTabIdRef.current;
        if (!tabId) return false;
        const tab = state.tabs.find((item) => item.id === tabId);
        if (!tab || !tab.running) return false;
        if (!isAgentKind(tab.kind)) return false;
        const sessionId = sessionByTabRef.current.get(tabId);
        if (!sessionId) return false;
        if (!inputPumpsRef.current.get(sessionId)?.push({ type: "text", text: mention })) {
          return false;
        }
        handlesRef.current.get(tabId)?.focus();
        return true;
      },
      [state.tabs],
    );

    useImperativeHandle(
      ref,
      (): TerminalPanelHandle => ({
        hasFocusedAgent: () =>
          activeSurface === "terminal" && focusedKind != null && isAgentKind(focusedKind),
        hasFocus: () =>
          open &&
          terminalPanelRootRef.current != null &&
          terminalPanelRootRef.current.contains(document.activeElement),
        closeFocusedSurface: () => {
          if (
            !open ||
            terminalPanelRootRef.current == null ||
            !terminalPanelRootRef.current.contains(document.activeElement)
          ) {
            return false;
          }
          if (activeSurface === "terminal" && focusedTabIdRef.current) {
            closeTab(focusedTabIdRef.current);
          } else {
            onOpenChange(false);
          }
          return true;
        },
        attachActiveItem: () => attachMention(activeItemMention(activeContext, attachStyle)),
        attachPath: (relPath, absPath) =>
          attachMention(pathMention(relPath, absPath, attachStyle)),
      }),
      [
        activeContext,
        activeSurface,
        attachMention,
        attachStyle,
        closeTab,
        focusedKind,
        onOpenChange,
        open,
      ],
    );

    const contextChip = useMemo(
      () => describeActiveContextChip(activeContext, { focusedKind }),
      [activeContext, focusedKind],
    );
    const terminalContextMenuLabels = useMemo(
      () => ({
        copy: t("terminal.menu.copy"),
        paste: t("terminal.menu.paste"),
        selectAll: t("terminal.menu.selectAll"),
        find: t("terminal.menu.find"),
        clear: t("terminal.menu.clear"),
      }),
      [t],
    );

    const getFocusedTerminalHandle = useCallback(() => {
      const tabId = focusedTabIdRef.current;
      return tabId ? handlesRef.current.get(tabId) ?? null : null;
    }, []);

    const cancelFocusedTerminalRefresh = useCallback(() => {
      cancelTerminalLayoutRefresh(layoutRefreshRafRef);
    }, []);

    const scheduleFocusedTerminalRefresh = useCallback(() => {
      cancelFocusedTerminalRefresh();
      layoutRefreshRafRef.current = window.requestAnimationFrame(() => {
        layoutRefreshRafRef.current = null;
        refreshFocusedTerminal(getFocusedTerminalHandle(), terminalFocusStateRef.current);
      });
    }, [cancelFocusedTerminalRefresh, getFocusedTerminalHandle]);

    useEffect(() => {
      terminalFocusStateRef.current = {
        open: terminalVisible,
        searchOpen,
        renamingTaskId,
      };
    }, [renamingTaskId, searchOpen, terminalVisible]);

    useEffect(() => {
      const onFocusIn = (event: FocusEvent) => {
        const target = event.target;
        if (!(target instanceof HTMLElement) || target === document.body) return;
        const terminal = target.closest<HTMLElement>(".native-terminal-view");
        if (terminal) {
          const sessionId = terminal.dataset.sessionId;
          lastActualFocusTabRef.current = sessionId
            ? tabBySessionRef.current.get(sessionId) ?? null
            : null;
        } else {
          lastActualFocusTabRef.current = null;
        }
      };
      document.addEventListener("focusin", onFocusIn, true);
      const onActivationPointerDown = (event: PointerEvent) => {
        // First-mouse activation is a native macOS/Tauri concern. Browser
        // shells (including E2E) may report `document.hasFocus() === false`
        // indefinitely and must never have ordinary clicks swallowed.
        if (!canRunTerminal) return;
        if (!appActiveRef.current) inactiveGestureRef.current = "down";
        if (
          appActiveRef.current &&
          performance.now() >= suppressTerminalMouseUntilRef.current
        ) {
          return;
        }
        const target = event.target;
        // Let the whole instance through (host padding included), not just the
        // grid: the instance holds no controls, and swallowing a chrome click
        // here would leave the terminal unfocused with no repair path.
        if (target instanceof HTMLElement && target.closest(".terminal-instance")) return;
        event.preventDefault();
        event.stopImmediatePropagation();
      };
      document.addEventListener("pointerdown", onActivationPointerDown, true);
      // The activation grace ends with the activating gesture. A fast second
      // click (double-click in htop) must not be eaten, in either ordering of
      // native activation vs. the activating click's pointerup.
      const onActivationPointerUp = () => {
        if (appActiveRef.current) suppressTerminalMouseUntilRef.current = 0;
        else if (inactiveGestureRef.current === "down") {
          inactiveGestureRef.current = "done";
        }
      };
      document.addEventListener("pointerup", onActivationPointerUp, true);
      document.addEventListener("pointercancel", onActivationPointerUp, true);

      const restore = () => {
        // Window focus and Tauri onFocusChanged both call this on one
        // activation; only the inactive->active edge may arm the grace and
        // schedule the repair, or the repair cycle would run twice.
        const wasActive = appActiveRef.current;
        appActiveRef.current = true;
        if (wasActive) return;
        suppressTerminalMouseUntilRef.current =
          inactiveGestureRef.current === "done" ? 0 : performance.now() + 150;
        inactiveGestureRef.current = "none";
        const seededTab = restoreFocusTabRef.current;
        restoreFocusTabRef.current = null;
        // Decide inside the rAF: on first-mouse activation the activating
        // pointerdown (which DOM-focuses the textarea) has already run by
        // then, and that DOM-focused-but-key-dead textarea must be repaired
        // rather than treated as "another element holds focus".
        window.requestAnimationFrame(() => {
          // Prefer the terminal the click actually landed on over
          // focusedTabIdRef: the pane-switch state update from the activating
          // pointerdown may not have flushed to the ref before this rAF.
          const owned = [...handlesRef.current.entries()].find(([, h]) =>
            h.ownsFocus(),
          );
          const tabId = owned?.[0] ?? focusedTabIdRef.current;
          const handle = owned?.[1] ?? (tabId ? handlesRef.current.get(tabId) : undefined);
          if (!tabId || !handle) return;
          const el = document.activeElement;
          const action = terminalActivationFocusAction({
            seededTabId: seededTab,
            focusedTabId: tabId,
            ownsFocus: owned != null,
            activeElementIsBody: !el || el === document.body,
            focusState: terminalFocusStateRef.current,
          });
          if (action === "refocus") {
            handle.focus();
            // Re-assert DOM focus after the native re-arm settles: setFocus
            // itself can blur the webview's focused element.
            void nativeWindowRefocus().then(() => {
              if (shouldFocusTerminalInput(terminalFocusStateRef.current)) handle.focus();
            });
          }
        });
      };
      const deactivate = () => {
        appActiveRef.current = false;
        inactiveGestureRef.current = "none";
        restoreFocusTabRef.current = lastActualFocusTabRef.current;
      };
      const onWindowBlur = () => deactivate();
      const onWindowFocus = () => restore();
      window.addEventListener("blur", onWindowBlur);
      window.addEventListener("focus", onWindowFocus);

      let disposed = false;
      let offNative: (() => void) | null = null;
      if (canRunTerminal) {
        void import("@tauri-apps/api/window")
          .then(({ getCurrentWindow }) =>
            getCurrentWindow().onFocusChanged(({ payload: active }) => {
              if (disposed) return;
              if (active) restore();
              else deactivate();
            }),
          )
          .then((off) => {
            if (disposed) off();
            else offNative = off;
          })
          .catch(() => {
            // Browser tests and unsupported shells use window focus fallback.
          });
      }

      return () => {
        disposed = true;
        offNative?.();
        document.removeEventListener("focusin", onFocusIn, true);
        document.removeEventListener("pointerdown", onActivationPointerDown, true);
        document.removeEventListener("pointerup", onActivationPointerUp, true);
        document.removeEventListener("pointercancel", onActivationPointerUp, true);
        window.removeEventListener("blur", onWindowBlur);
        window.removeEventListener("focus", onWindowFocus);
      };
    }, [canRunTerminal, nativeWindowRefocus]);

    useEffect(() => {
      if (!terminalVisible) {
        cancelFocusedTerminalRefresh();
        return;
      }
      scheduleFocusedTerminalRefresh();
    }, [
      cancelFocusedTerminalRefresh,
      dock,
      draftHeight,
      draftSplitRatio,
      draftWidth,
      focusedGroup,
      focusedTabId,
      maximized,
      terminalVisible,
      renamingTaskId,
      scheduleFocusedTerminalRefresh,
      searchOpen,
      splitOpen,
    ]);

    const keepTerminalFocusOnToolbarPointerDown = useCallback(
      (event: React.PointerEvent<HTMLButtonElement>) => {
        if (
          !shouldFocusTerminalInput({
            open: terminalVisible,
            searchOpen,
            renamingTaskId,
          })
        ) {
          return;
        }
        event.preventDefault();
        getFocusedTerminalHandle()?.focus();
      },
      [getFocusedTerminalHandle, renamingTaskId, searchOpen, terminalVisible],
    );

    const keepSearchFocusOnPointerDown = useCallback(
      (event: React.PointerEvent<HTMLButtonElement | HTMLLabelElement>) => {
        event.preventDefault();
        searchInputRef.current?.focus();
      },
      [],
    );

    const focusTabSoon = useCallback((tabId: string | null) => {
      if (!tabId) return;
      window.requestAnimationFrame(() => handlesRef.current.get(tabId)?.focus());
    }, []);

    const getFocusedSessionId = useCallback(() => {
      const tabId = focusedTabIdRef.current;
      return tabId ? sessionByTabRef.current.get(tabId) ?? null : null;
    }, []);

    const writeClipboardText = useCallback(
      async (text: string) => {
        if (!text) return;
        try {
          await clipboardWriteText(text);
        } catch {
          setError(t("terminal.clipboard.writeFailed"));
        }
      },
      [setError, t],
    );

    const readClipboardText = useCallback(async (): Promise<string> => {
      try {
        return await clipboardReadText();
      } catch {
        setError(t("terminal.clipboard.readFailed"));
        return "";
      }
    }, [setError, t]);

    const copySelectedTerminalText = useCallback(
      (text: string) => {
        void writeClipboardText(text);
      },
      [writeClipboardText],
    );

    const openSearch = useCallback(() => {
      setSearchOpen(true);
      window.requestAnimationFrame(() => searchInputRef.current?.select());
    }, []);

    const closeSearch = useCallback(() => {
      setSearchOpen(false);
      const handle = getFocusedTerminalHandle();
      handle?.focus();
    }, [getFocusedTerminalHandle]);

    const runTerminalSearch = useCallback(
      async (direction: TerminalSearchDirection) => {
        const sessionId = getFocusedSessionId();
        const handle = sessionId ? handleBySessionRef.current.get(sessionId) ?? null : null;
        const query = searchQuery;
        if (!sessionId || !handle || !query) return;
        try {
          const result = await terminalSearch(
            handle,
            query,
            direction,
            searchCaseSensitive,
          );
          setSearchMatchesBySession((current) => ({
            ...current,
            [sessionId]: result.found && result.row != null && result.col != null
              ? { row: result.row, col: result.col, length: result.length }
              : null,
          }));
        } catch (err) {
          setError(err instanceof Error ? err.message : String(err));
        }
      },
      [getFocusedSessionId, searchCaseSensitive, searchQuery, setError],
    );

    const handleTerminalKeyDownCapture = useCallback(
      (event: React.KeyboardEvent<HTMLElement>) => {
        if (activeSurface !== "terminal") return;
        if (isTextEditingTarget(event.target)) return;
        const isMac = navigator.platform.toLowerCase().includes("mac");
        const action = terminalShortcutActionForEvent(
          event.nativeEvent,
          settings.terminal.shortcuts,
          isMac,
        );
        if (!action) return;
        event.preventDefault();
        event.stopPropagation();

        if (action === "paste") {
          const tabId = focusedTabIdRef.current;
          const sessionId = tabId ? sessionByTabRef.current.get(tabId) ?? null : null;
          const sessionHandle = sessionId
            ? handleBySessionRef.current.get(sessionId) ?? null
            : null;
          const handle = tabId ? handlesRef.current.get(tabId) ?? null : null;
          void (async () => {
            const text = await readClipboardText();
            if (!text || !sessionId || !sessionHandle) return;
            if (handleBySessionRef.current.get(sessionId) !== sessionHandle) return;
            inputPumpsRef.current.get(sessionId)?.push({ type: "paste", text });
            handle?.focus();
          })();
          return;
        }
        if (action === "copy") {
          const sessionId = getFocusedSessionId();
          const handle = sessionId ? handleBySessionRef.current.get(sessionId) ?? null : null;
          if (handle) {
            void terminalCopySelection(handle)
              .then((text) => {
                if (text) return writeClipboardText(text);
              })
              .catch(() => {
                const fallback = getFocusedTerminalHandle()?.copySelection();
                if (fallback) void writeClipboardText(fallback);
              });
          } else {
            const fallback = getFocusedTerminalHandle()?.copySelection();
            if (fallback) void writeClipboardText(fallback);
          }
          return;
        }
        if (action === "selectAll") {
          void (async () => {
            const handle = getFocusedTerminalHandle();
            if (!handle) return;
            const sessionId = getFocusedSessionId();
            const sessionHandle = sessionId
              ? handleBySessionRef.current.get(sessionId) ?? null
              : null;
            let text: string | null = null;
            if (sessionHandle) {
              try {
                text = await terminalText(sessionHandle);
              } catch {
                text = null;
              }
            }
            handle.selectAll(text);
          })();
          return;
        }
        if (action === "find") {
          openSearch();
          return;
        }
        if (action === "clear") {
          const sessionId = getFocusedSessionId();
          const handle = sessionId ? handleBySessionRef.current.get(sessionId) ?? null : null;
          if (sessionId && handle) {
            setSearchMatchesBySession((current) => ({ ...current, [sessionId]: null }));
            void terminalClear(handle).catch((err) =>
              setError(err instanceof Error ? err.message : String(err)),
            );
          }
          return;
        }
        if (action === "closeTab") {
          if (focusedTabId) closeTab(focusedTabId);
          return;
        }
        if (action === "newTab") {
          void launch(settings.terminal.autoLaunch ?? "shell", focusedGroup);
          return;
        }
        if (action === "split") {
          onSplitOpenChange(true);
          return;
        }
        if (action.startsWith("tab")) {
          const index = Number(action.slice(3));
          const target = selectTerminalTabByIndex(activeTaskTabs, index);
          if (target) {
            if (splitOpen && rightTab?.id === target.id) {
              setFocusedGroup("right");
            } else {
              dispatch({ type: "switch", tabId: target.id });
              setFocusedGroup("left");
            }
            handlesRef.current.get(target.id)?.focus();
          }
        }
      },
      [
        activeTaskTabs,
        activeSurface,
        closeTab,
        focusedGroup,
        focusedTabId,
        getFocusedSessionId,
        getFocusedTerminalHandle,
        launch,
        dispatch,
        onSplitOpenChange,
        openSearch,
        readClipboardText,
        rightTab,
        settings.terminal.autoLaunch,
        settings.terminal.shortcuts,
        setError,
        splitOpen,
        writeClipboardText,
      ],
    );

    const handleTerminalMouseMoveCapture = useCallback(
      (event: React.MouseEvent<HTMLDivElement>) => {
        const target = event.target;
        const view =
          target instanceof HTMLElement ? target.closest(".native-terminal-view") : null;
        const sessionId = view instanceof HTMLElement ? view.dataset.sessionId : undefined;
        const mouseModeActive = sessionId
          ? mouseModesBySessionRef.current.get(sessionId) ?? false
          : false;
        if (!shouldSuppressTerminalHoverMouseEvent(event.nativeEvent, mouseModeActive)) return;
        event.preventDefault();
        event.stopPropagation();
      },
      [],
    );

    // Stable per-session handlers, created once and cached. Passing fresh
    // closures here would defeat NativeTerminalView's memo() and re-render
    // every grid on any TerminalPanel state change.
    const getSessionHandlers = useCallback((sessionId: string) => {
      const cache = sessionHandlersRef.current;
      let handlers = cache.get(sessionId);
      if (!handlers) {
        let pendingResize: { cols: number; rows: number } | null = null;
        let resizeRaf: number | null = null;
        let resizeTail = Promise.resolve();
        let pendingScroll = 0;
        let scrollRaf: number | null = null;
        handlers = {
          onInput: (command: TerminalInputCommand) => {
            inputPumpsRef.current.get(sessionId)?.push(command);
          },
          onResize: (cols: number, rows: number) => {
            pendingResize = { cols, rows };
            if (resizeRaf != null) return;
            resizeRaf = window.requestAnimationFrame(() => {
              resizeRaf = null;
              const size = pendingResize;
              pendingResize = null;
              if (!size) return;
              const handle = handleBySessionRef.current.get(sessionId);
              if (!handle) return;
              resizeTail = resizeTail.then(() =>
                terminalResize(handle, size.cols, size.rows).catch((resizeError) => {
                  if (tabBySessionRef.current.has(sessionId)) {
                    setError(
                      resizeError instanceof Error ? resizeError.message : String(resizeError),
                    );
                  }
                }),
              );
            });
          },
          onScroll: (delta: number) => {
            pendingScroll += delta;
            if (scrollRaf != null) return;
            scrollRaf = window.requestAnimationFrame(() => {
              scrollRaf = null;
              const next = pendingScroll;
              pendingScroll = 0;
              if (next === 0) return;
              const handle = handleBySessionRef.current.get(sessionId);
              if (!handle) return;
              void terminalScroll(handle, next).catch(() => {
                // Session may exit before the scroll command lands.
              });
            });
          },
          onFocusOwnership: () => {
            lastActualFocusTabRef.current = tabBySessionRef.current.get(sessionId) ?? null;
          },
          onSelection: async (command: TerminalSelectionCommand) => {
            const handle = handleBySessionRef.current.get(sessionId);
            if (!handle) return;
            await terminalSelection(handle, command);
          },
          onCopySelection: async () => {
            const handle = handleBySessionRef.current.get(sessionId);
            if (!handle) return "";
            return terminalCopySelection(handle);
          },
          onContextCopy: () => {
            const handle = handleBySessionRef.current.get(sessionId);
            if (!handle) return;
            void terminalCopySelection(handle)
              .then((text) => {
                if (text) return writeClipboardText(text);
              })
              .catch(() => {});
          },
          onContextPaste: () => {
            const handle = handleBySessionRef.current.get(sessionId);
            if (!handle) return;
            void readClipboardText().then((text) => {
              if (!text || handleBySessionRef.current.get(sessionId) !== handle) return;
              inputPumpsRef.current.get(sessionId)?.push({ type: "paste", text });
            });
          },
          onContextSelectAll: () => {
            const handle = handleBySessionRef.current.get(sessionId);
            if (!handle) return;
            void terminalSelection(handle, { type: "selectAll" }).catch(() => {});
          },
          onContextFind: () => openSearch(),
          onContextClear: () => {
            const handle = handleBySessionRef.current.get(sessionId);
            if (handle) void terminalClear(handle).catch(() => {});
          },
          canForwardMouse: () =>
            appActiveRef.current && performance.now() >= suppressTerminalMouseUntilRef.current,
        };
        cache.set(sessionId, handlers);
      }
      return handlers;
      // eslint-disable-next-line react-hooks/exhaustive-deps -- handler closures are cached per-session by sessionId already; pulling openSearch/readClipboardText/writeClipboardText into deps would invalidate the whole cache on every re-render of those callbacks
    }, []);

    const getHandleRefCallback = useCallback(
      (tabId: string, sessionId: string) => {
        let callback = handleRefCallbacksRef.current.get(tabId);
        if (!callback) {
          callback = (handle: NativeTerminalViewHandle | null) => {
            if (!handle) {
              handlesRef.current.delete(tabId);
              return;
            }
            handlesRef.current.set(tabId, handle);
            const pending = pendingFramesRef.current.get(sessionId) ?? [];
            pendingFramesRef.current.delete(sessionId);
            for (const message of pending) {
              if (message.kind === "frame") applyStreamFrame(message, handle);
            }
          };
          handleRefCallbacksRef.current.set(tabId, callback);
        }
        return callback;
      },
      [applyStreamFrame],
    );

    const renderTerminalTab = (tab: (typeof state.tabs)[number]) => {
      const className = tab.id === focusedTabId ? "terminal-tab active" : "terminal-tab";
      const status = terminalTabStatus(tab);
      const relaunchable = isRelaunchableTab(tab);
      return (
        <div key={tab.id} className={className}>
          <button
            type="button"
            className="terminal-tab-main"
            onPointerDown={(event) => {
              event.preventDefault();
              if (!relaunchable) handlesRef.current.get(tab.id)?.focus();
            }}
            onClick={() => {
              if (relaunchable) {
                relaunchTab(tab.id);
                return;
              }
              if (splitOpen && rightTab?.id === tab.id) {
                setFocusedGroup("right");
                handlesRef.current.get(tab.id)?.focus();
                return;
              }
              dispatch({ type: "switch", tabId: tab.id });
              setFocusedGroup("left");
              handlesRef.current.get(tab.id)?.focus();
            }}
            title={
              relaunchable
                ? tab.agentSessionId
                  ? t("terminal.session.resume")
                  : t("terminal.session.relaunch")
                : tab.title
            }
          >
            <span className={`terminal-status-dot ${status}`} />
            <span>{tab.title}</span>
          </button>
          <button
            type="button"
            className="terminal-tab-close"
            onPointerDown={(event) => event.stopPropagation()}
            onClick={(event) => {
              event.preventDefault();
              event.stopPropagation();
              closeTab(tab.id);
            }}
            aria-label={t("terminal.tab.close", { title: tab.title })}
            title={t("terminal.tab.close", { title: tab.title })}
          >
            <X size={13} />
          </button>
        </div>
      );
    };

    const renderTaskRow = (task: (typeof state.tasks)[number]) => {
      const taskTabs = tabsForTask(state, task.id);
      const status = terminalTaskStatus(taskTabs);
      const isActive = task.id === activeTaskId;
      const className = [
        "terminal-task-row",
        isActive ? "active" : null,
        taskTabs.some((tab) => tab.attention || tab.agentStatus === "needs-input")
          ? "attention"
          : null,
      ]
        .filter(Boolean)
        .join(" ");
      const cwdLabel = pathBaseName(task.cwd);
      const switchTask = () => {
        dispatch({ type: "switchTask", taskId: task.id });
        setFocusedGroup("left");
        focusTabSoon(taskTabs[0]?.id ?? null);
      };
      return (
        <div
          key={task.id}
          className={className}
          role="option"
          aria-label={task.name}
          aria-selected={isActive}
          tabIndex={0}
          onPointerDown={(event) => {
            if ((event.target as HTMLElement).closest("input")) return;
            event.preventDefault();
          }}
          onClick={switchTask}
          onDoubleClick={() => setRenamingTaskId(task.id)}
          onKeyDown={(event) => {
            if (event.currentTarget !== event.target) return;
            if (event.key !== "Enter" && event.key !== " ") return;
            event.preventDefault();
            switchTask();
          }}
          title={task.cwd ?? task.name}
        >
          <span className={`terminal-status-dot ${status}`} />
          {renamingTaskId === task.id ? (
            <input
              className="terminal-task-rename"
              defaultValue={task.name}
              autoFocus
              aria-label={t("terminal.task.rename")}
              onClick={(event) => event.stopPropagation()}
              onBlur={(event) => {
                dispatch({ type: "renameTask", taskId: task.id, name: event.target.value });
                setRenamingTaskId(null);
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  dispatch({
                    type: "renameTask",
                    taskId: task.id,
                    name: (event.target as HTMLInputElement).value,
                  });
                  setRenamingTaskId(null);
                } else if (event.key === "Escape") {
                  setRenamingTaskId(null);
                }
              }}
            />
          ) : (
            <span className="terminal-task-body">
              <span className="terminal-task-name">{task.name}</span>
              {cwdLabel ? <span className="terminal-task-cwd">{cwdLabel}</span> : null}
            </span>
          )}
          <button
            type="button"
            className="terminal-task-close"
            onPointerDown={(event) => event.stopPropagation()}
            onClick={(event) => {
              event.preventDefault();
              event.stopPropagation();
              closeTask(task.id);
            }}
            aria-label={t("terminal.task.close", { name: task.name })}
            title={t("terminal.task.close", { name: task.name })}
          >
            <X size={13} />
          </button>
        </div>
      );
    };

    return (
      <section
        ref={terminalPanelRootRef}
        className={
          open
            ? maximized
              ? `terminal-panel dock-${dock} maximized`
              : `terminal-panel dock-${dock}`
            : `terminal-panel dock-${dock} collapsed`
        }
        data-terminal-theme={settings.terminal.theme}
        // handleTerminalKeyDownCapture maps Cmd/Ctrl+A onto the terminal's own
        // selectAll, but only while the terminal surface is active - and it
        // runs after the document-level capture handler, which would otherwise
        // text-select the whole panel first. Ownership tracks the same guard.
        data-select-all-owner={activeSurface === "terminal" ? "" : undefined}
        style={panelStyle}
        onKeyDownCapture={handleTerminalKeyDownCapture}
      >
        <div className="terminal-resize-handle" onPointerDown={startResize} />
        <header className="terminal-header">
          <div className="tool-panel-tabs" role="tablist" aria-label={t("panel.tabs")}>
            <button
              type="button"
              className={
                activeSurface === "terminal"
                  ? "terminal-title tool-panel-tab active"
                  : "terminal-title tool-panel-tab"
              }
              role="tab"
              aria-selected={activeSurface === "terminal"}
              aria-expanded={open}
              onClick={() => activateSurface("terminal")}
              title={t("terminal.title")}
            >
              <SquareTerminal size={14} />
              <span>{t("terminal.title")}</span>
            </button>
            <button
              type="button"
              className={
                activeSurface === "graph"
                  ? "tool-panel-tab active"
                  : "tool-panel-tab"
              }
              role="tab"
              aria-selected={activeSurface === "graph"}
              aria-expanded={open}
              onClick={() => activateSurface("graph")}
              title={t("mode.graph")}
              data-testid="panel-graph-tab"
            >
              <Waypoints size={14} />
              <span>{t("mode.graph")}</span>
            </button>
          </div>

          {activeSurface === "terminal" ? (
            <>
              <div
                className="terminal-launchers"
                role="group"
                aria-label={t("terminal.launchers")}
              >
                {TERMINAL_LAUNCHERS.map((launcher) => {
                  const enabled = settings.terminal.launchers[launcher.id]?.enabled ?? true;
                  return (
                    <button
                      key={launcher.id}
                      type="button"
                      disabled={!canRunTerminal || !enabled}
                      onPointerDown={keepTerminalFocusOnToolbarPointerDown}
                      onClick={() => void launch(launcher.id, focusedGroup)}
                      title={
                        canRunTerminal
                          ? terminalCommandPreview(launcher.id, headerCwd ?? "")
                          : t("terminal.tauriRequired")
                      }
                      aria-label={t(launcher.titleKey)}
                    >
                      {launcher.id === "codex" ? (
                        <Code2 size={13} />
                      ) : (
                        <SquareTerminal size={13} />
                      )}
                      <span>{t(launcher.titleKey)}</span>
                    </button>
                  );
                })}
              </div>
              <div className="terminal-header-right">
                <button
                  type="button"
                  className="terminal-context-chip"
                  disabled={!contextChip.enabled}
                  onPointerDown={keepTerminalFocusOnToolbarPointerDown}
                  onClick={() => attachMention(activeItemMention(activeContext, attachStyle))}
                  title={
                    contextChip.enabled
                      ? t("terminal.context.attach", { item: contextChip.label })
                      : t("terminal.context.disabled")
                  }
                  aria-label={t("terminal.context.attach", { item: contextChip.label })}
                >
                  <FileText size={12} />
                  <span>{contextChip.label}</span>
                </button>
                <div className="terminal-cwd" title={headerCwd ?? t("terminal.cwd.none")}>
                  {headerCwd ?? t("terminal.cwd.none")}
                </div>
              </div>
            </>
          ) : (
            <div className="tool-panel-spacer" />
          )}

          <label className="tool-panel-theme" title={t("panel.theme")}>
            <Palette size={13} aria-hidden />
            <span className="sr-only">{t("panel.theme")}</span>
            {activeSurface === "terminal" ? (
              <select
                value={settings.terminal.theme}
                onChange={(event) =>
                  onTerminalThemeChange(event.target.value as TerminalTheme)
                }
                aria-label={t("terminal.theme")}
                data-testid="terminal-theme-select"
              >
                <option value="dark">{t("terminal.theme.dark")}</option>
                <option value="light">{t("terminal.theme.light")}</option>
                <option value="solarized">{t("terminal.theme.solarized")}</option>
              </select>
            ) : (
              <select
                value={graphTheme}
                onChange={(event) =>
                  onGraphThemeChange(
                    event.target.value as "dark" | "light" | "app",
                  )
                }
                aria-label={t("graph.display.theme")}
                data-testid="panel-graph-theme-select"
              >
                <option value="dark">{t("graph.display.theme.dark")}</option>
                <option value="light">{t("graph.display.theme.light")}</option>
                <option value="app">{t("graph.display.theme.app")}</option>
              </select>
            )}
          </label>
          <button
            type="button"
            className="terminal-icon-button"
            onClick={toggleOpen}
            aria-label={open ? t("panel.collapse") : t("panel.expand")}
            title={open ? t("panel.collapse") : t("panel.expand")}
          >
            {open ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
          </button>
          <button
            type="button"
            className="terminal-icon-button"
            onPointerDown={keepTerminalFocusOnToolbarPointerDown}
            onClick={() => onDockChange(dockTarget)}
            aria-label={dockTitle}
            title={dockTitle}
          >
            {dockTarget === "right" ? <PanelRight size={14} /> : <PanelBottom size={14} />}
          </button>
          <button
            type="button"
            className="terminal-icon-button"
            onPointerDown={keepTerminalFocusOnToolbarPointerDown}
            onClick={() => onMaximizedChange(!maximized)}
            aria-label={maximized ? t("terminal.restore") : t("terminal.maximize")}
            title={maximized ? t("terminal.restore") : t("terminal.maximize")}
          >
            {maximized ? <Minimize2 size={14} /> : <Maximize2 size={14} />}
          </button>
        </header>

        {/* Workspace (sidebar + main) stays mounted across collapse so PTY-backed
            panes keep their React state. Visibility is controlled via [hidden]. */}
        <div
          className={
            sidebarCollapsed ? "terminal-workspace sidebar-collapsed" : "terminal-workspace"
          }
          data-terminal-theme={settings.terminal.theme}
          hidden={!terminalVisible}
        >
          <aside
            className={
              sidebarCollapsed
                ? "terminal-session-sidebar collapsed"
                : "terminal-session-sidebar"
            }
          >
            <div className="terminal-session-sidebar-header">
              <button
                type="button"
                className="terminal-sidebar-btn"
                onPointerDown={keepTerminalFocusOnToolbarPointerDown}
                onClick={() => setSidebarCollapsed((value) => !value)}
                aria-label={
                  sidebarCollapsed ? t("terminal.sidebar.expand") : t("terminal.sidebar.collapse")
                }
                title={
                  sidebarCollapsed ? t("terminal.sidebar.expand") : t("terminal.sidebar.collapse")
                }
              >
                {sidebarCollapsed ? <PanelLeftOpen size={14} /> : <PanelLeftClose size={14} />}
              </button>
              {!sidebarCollapsed ? (
                <span className="terminal-session-sidebar-title">{t("terminal.tasks")}</span>
              ) : null}
              <button
                type="button"
                className="terminal-sidebar-btn"
                disabled={!canRunTerminal}
                onPointerDown={keepTerminalFocusOnToolbarPointerDown}
                onClick={createTask}
                aria-label={t("terminal.task.new")}
                title={t("terminal.task.new")}
              >
                <Plus size={14} />
              </button>
            </div>
            <div className="terminal-task-list" role="listbox" aria-label={t("terminal.tasks")}>
              {state.tasks.length === 0 ? (
                <span className="terminal-task-empty">{t("terminal.tasks.empty")}</span>
              ) : (
                state.tasks.map((task) => renderTaskRow(task))
              )}
            </div>
          </aside>

          <div className="terminal-main">
            <div
              className="terminal-tabs"
              role="tablist"
              aria-label={t("terminal.tabs")}
            >
              {activeTaskTabs.length === 0 ? (
                <span className="terminal-tab-placeholder">{t("terminal.empty")}</span>
              ) : (
                activeTaskTabs.map((tab) => renderTerminalTab(tab))
              )}
            </div>
            <div
              className={splitMode ? "terminal-body split" : "terminal-body"}
              style={splitLayoutStyle}
              ref={terminalBodyRef}
            >
              {!canRunTerminal ? (
                <div className="terminal-empty">{t("terminal.tauriRequired")}</div>
              ) : activeTaskTabs.length === 0 ? (
                <div className="terminal-empty">{t("terminal.empty.detail")}</div>
              ) : null}
              {/* Flat sibling list under terminal-body across ALL tasks.
                  Non-active-task instances are hidden while PTYs stay alive. */}
              {state.tabs.map((tab) => {
                const inActiveTask = tab.taskId === activeTaskId;
                const isRight = splitMode && rightTabId === tab.id;
                const isLeftActive =
                  !isRight &&
                  (splitMode ? splitLeftTabId === tab.id : state.activeTabId === tab.id);
                const isVisible =
                  terminalVisible && inActiveTask && (isRight || isLeftActive);
                const isFocused =
                  isVisible &&
                  (splitMode
                    ? isRight
                      ? focusedGroup === "right"
                      : focusedGroup === "left"
                    : state.activeTabId === tab.id);
                const sessionId = tab.sessionId ?? sessionByTabRef.current.get(tab.id) ?? null;
                const handlers = sessionId ? getSessionHandlers(sessionId) : null;
                const className = [
                  "terminal-instance",
                  isVisible ? "active" : null,
                  splitMode ? (isRight ? "pane-right" : "pane-left") : null,
                  isFocused ? "focused" : null,
                ]
                  .filter(Boolean)
                  .join(" ");
                return (
                  <div
                    key={tab.id}
                    className={className}
                    onMouseMoveCapture={handleTerminalMouseMoveCapture}
                    onPointerDown={(event) => {
                      // Cancel the focus-fixup (right-clicks exempt — an
                      // unconditional preventDefault here would override the
                      // view-level exemption on the bubbling press and kill
                      // the contextmenu event). No nativeWindowRefocus here
                      // either: on an in-app click the window is already key,
                      // and setFocus resolving blurs the textarea this click
                      // focused.
                      cancelTerminalPressFixup(event);
                      setFocusedGroup(isRight ? "right" : "left");
                      handlesRef.current.get(tab.id)?.focus();
                    }}
                  >
                    <div className="terminal-instance-host">
                      {sessionId && handlers ? (
                        <NativeTerminalView
                          ref={getHandleRefCallback(tab.id, sessionId)}
                          sessionId={sessionId}
                          active={isVisible}
                          focused={isFocused}
                          resizeReady={resizeReadySessions[sessionId] === true}
                          theme={settings.terminal.theme}
                          inputLabel={t("terminal.input")}
                          copyOnSelect={settings.terminal.copyOnSelect}
                          searchMatch={searchMatchesBySession[sessionId] ?? null}
                          onInput={handlers.onInput}
                          onResize={handlers.onResize}
                          onScroll={handlers.onScroll}
                          onCopyOnSelect={copySelectedTerminalText}
                          onFocusOwnership={handlers.onFocusOwnership}
                          onSelection={handlers.onSelection}
                          onCopySelection={handlers.onCopySelection}
                          contextMenuLabels={terminalContextMenuLabels}
                          onContextCopy={handlers.onContextCopy}
                          onContextPaste={handlers.onContextPaste}
                          onContextSelectAll={handlers.onContextSelectAll}
                          onContextFind={handlers.onContextFind}
                          onContextClear={handlers.onContextClear}
                          canForwardMouse={handlers.canForwardMouse}
                        />
                      ) : null}
                    </div>
                  </div>
                );
              })}
              {searchOpen ? (
                <form
                  className="terminal-search-overlay"
                  onSubmit={(event) => {
                    event.preventDefault();
                    void runTerminalSearch("next");
                  }}
                >
                  <Search size={13} aria-hidden="true" />
                  <input
                    ref={searchInputRef}
                    value={searchQuery}
                    onChange={(event) => setSearchQuery(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key === "Escape") {
                        event.preventDefault();
                        closeSearch();
                      } else if (event.key === "Enter" && event.shiftKey) {
                        event.preventDefault();
                        void runTerminalSearch("previous");
                      }
                    }}
                    placeholder={t("terminal.search.placeholder")}
                    aria-label={t("terminal.search.placeholder")}
                  />
                  <button
                    type="button"
                    className="terminal-search-button"
                    onPointerDown={keepSearchFocusOnPointerDown}
                    onClick={() => void runTerminalSearch("previous")}
                    aria-label={t("terminal.search.previous")}
                    title={t("terminal.search.previous")}
                  >
                    <ChevronUp size={13} />
                  </button>
                  <button
                    type="submit"
                    className="terminal-search-button"
                    onPointerDown={keepSearchFocusOnPointerDown}
                    aria-label={t("terminal.search.next")}
                    title={t("terminal.search.next")}
                  >
                    <ChevronDown size={13} />
                  </button>
                  <label className="terminal-search-case" title={t("terminal.search.case")}>
                    <input
                      type="checkbox"
                      checked={searchCaseSensitive}
                      onChange={(event) => {
                        setSearchCaseSensitive(event.target.checked);
                        window.requestAnimationFrame(() => searchInputRef.current?.focus());
                      }}
                    />
                    <span>Aa</span>
                  </label>
                  <button
                    type="button"
                    className="terminal-search-button"
                    onPointerDown={keepSearchFocusOnPointerDown}
                    onClick={closeSearch}
                    aria-label={t("terminal.search.close")}
                    title={t("terminal.search.close")}
                  >
                    <X size={13} />
                  </button>
                </form>
              ) : null}
              {!splitMode && activeTab && isRelaunchableTab(activeTab) ? (
                <div className="terminal-relaunch-overlay">
                  <button
                    type="button"
                    className="terminal-relaunch-button"
                    onClick={() => relaunchTab(activeTab.id)}
                  >
                    {activeTab.agentSessionId
                      ? t("terminal.session.resume")
                      : t("terminal.session.relaunch")}
                  </button>
                </div>
              ) : null}
              {splitMode ? (
                <div
                  className="terminal-split-resize-handle"
                  role="separator"
                  aria-orientation="vertical"
                  aria-valuemin={30}
                  aria-valuemax={70}
                  aria-valuenow={Math.round(draftSplitRatio * 100)}
                  onPointerDown={startSplitResize}
                />
              ) : null}
            </div>
          </div>
        </div>
        <div
          ref={graphHostRef}
          className="tool-panel-graph"
          hidden={!open || activeSurface !== "graph"}
          data-testid="panel-graph-surface"
          tabIndex={-1}
          onPointerDown={(event) => {
            const target = event.target;
            if (
              target instanceof HTMLElement &&
              !target.closest("button, input, select, textarea, [tabindex]")
            ) {
              event.currentTarget.focus({ preventScroll: true });
            }
          }}
        >
          <GraphSurfaceVisibilityContext.Provider value={graphVisible}>
            {graphMounted ? graphNode : null}
          </GraphSurfaceVisibilityContext.Provider>
        </div>
        {open && error ? <div className="terminal-error">{error}</div> : null}
      </section>
    );
  }),
);
