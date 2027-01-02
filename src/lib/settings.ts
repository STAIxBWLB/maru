import {
  DEFAULT_TERMINAL_SHORTCUTS,
  normalizeTerminalShortcuts,
  type TerminalShortcutMap,
} from "./terminalShortcuts";
import {
  DEFAULT_KAKAO_RELAY_UI_URL,
  normalizeKakaoRelayUiUrl,
} from "./kakaoRelay";
import { clampTodayLayoutWidth, TODAY_LAYOUT_LIMITS } from "./todayLayout";
import { WORKSPACES, type WorkspaceId } from "./workspaceRegistry";

export type DocumentBrowserMode = "list" | "tree";
export type DocumentLabelMode = "title" | "filename" | "both";
export type ExplorerPaneMode = "documents" | "files";
export type WorkspaceFileFilter = "all" | "tracked" | "binary";
export type FileQueueDefaultOperation = "copy" | "move";
export type FilesBrowserMode = "list" | "tree";
/** Shared by the Files, Documents, and Scratchpad list panes. */
export type SortKey = "name" | "modifiedDesc" | "modifiedAsc";
export type FilesSortKey = SortKey;
export type FilesListAttribute = "parent" | "kind" | "modified" | "size" | "git" | "binary";
export type FavoriteKind = "file" | "directory";
export type TerminalLauncherId = "claude" | "codex" | "kimi" | "kiro" | "shell";
export type TerminalDock = "bottom" | "right";
export type ToolPanelSurface = "terminal" | "graph";
export type TerminalTheme = "dark" | "light" | "solarized";
export type TerminalAttachMentionStyle = "mention" | "path" | "read";
export type ThemeMode = "system" | "light" | "dark";
export type MaruAppMode =
  | "pkm"
  | "scratchpad"
  | "files"
  | "inbox"
  | "comms"
  | "meetings"
  | "review"
  | "today"
  | "tasks"
  | "catalog"
  | "studio"
  | "e2e"
  | "diagram"
  | "sites"
  | "graph"
  | "drafts";
export type DraftsTab = "ideas" | "gap";
export type RightWorkbenchMode = Exclude<MaruAppMode, "pkm" | "scratchpad">;
export type RightWorkbenchSurface = "editor" | RightWorkbenchMode;
export type WorkspaceVisibilitySetting = "private" | "public";
export type EditorViewModeSetting = "rich" | "source" | "preview";
export interface EditorPaneViewModes {
  left: EditorViewModeSetting;
  right: EditorViewModeSetting;
}
export type RightPaneTab =
  | "workspace"
  | "outline"
  | "explorer"
  | "files"
  | "info"
  | "skills"
  | "guideline"
  | "evidence"
  | "shareOutbox";
export type TasksDefaultView = "list" | "month" | "week" | "day";
export type WeekStartsOn = 0 | 1;
export type AiRuntime = "claude" | "codex" | "kimi" | "kiro";
export type AiClassifierRuntime = AiRuntime | "inherit";
export type AiPermissionMode = "plan" | "acceptEdits" | "default" | "auto-review" | "bypassPermissions";

export interface DocumentViewDefinition {
  id: string;
  label: string;
  color: string;
  type?: string | null;
  status?: string | null;
  pathPrefix?: string | null;
  query?: string | null;
}

export interface FavoriteItem {
  kind: FavoriteKind;
  relPath: string;
  label: string;
  addedAt: string;
}

export const DEFAULT_BINARY_FILE_INCLUDE_PATTERNS = [
  "*.tgz",
  "*.gz",
  "*.zst",
  "*.ogg",
  "*.mp3",
  "*.wav",
  "*.flac",
  "*.mp4",
  "*.avi",
  "*.mov",
  "*.mkv",
  "*.srt",
  "*.png",
  "*.jpg",
  "*.jpeg",
  "*.heic",
  "*.ai",
  "*.key",
  "*.pdf",
  "*.hwp*",
  "*.doc",
  "*.docx",
  "*.ppt",
  "*.pptx",
  "*.ppsx",
  "*.pps",
  "*.xls*",
  "*.xlsx",
  "*.xlsm",
  "*.tsv",
  "*.html",
] as const;

export const ALL_FILES_LIST_ATTRIBUTES: FilesListAttribute[] = [
  "parent",
  "kind",
  "modified",
  "size",
  "git",
  "binary",
];

export const DEFAULT_FILES_LIST_ATTRIBUTES: FilesListAttribute[] = [
  "parent",
  "kind",
  "modified",
  "size",
];

/** Drag limits for the Scratchpad list/editor split. The default matches the
 *  flex basis `.scratchpad-list` used before the split became resizable. */
export const SCRATCHPAD_LIST_HEIGHT = { defaultValue: 218, min: 120, max: 600 } as const;

/** Drag limits for the Scratchpad navigator/editor split in the main workbench. */
export const SCRATCHPAD_LIST_WIDTH = { defaultValue: 320, min: 260, max: 480 } as const;

/** Drag limits for the Scratchpad virtual folder tree. */
export const SCRATCHPAD_TREE_WIDTH = { defaultValue: 240, min: 200, max: 360 } as const;

/** Drag limits for the Ideation drafts list/detail split. */
export const DRAFTS_LIST_WIDTH = { defaultValue: 340, min: 260, max: 560 } as const;

export interface WindowBoundsSettings {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface LayoutSettings {
  documentsPaneOpen: boolean;
  documentsPaneWidth: number;
  filesTreeOpen: boolean;
  filesTreeWidth: number;
  filesPreviewOpen: boolean;
  filesPreviewWidth: number;
  todaySidebarWidth: number;
  tasksSidebarWidth: number;
  calendarAgendaWidth: number;
  taskDetailsWidth: number;
  scratchpadTreeOpen: boolean;
  scratchpadTreeWidth: number;
  scratchpadListHeight: number;
  scratchpadListWidth: number;
  draftsListWidth: number;
  outlineOpen: boolean;
  outlinePaneWidth: number;
  terminalOpen: boolean;
  terminalHeight: number;
  terminalDock: TerminalDock;
  terminalWidth: number;
  terminalMaximized: boolean;
  toolPanelSurface: ToolPanelSurface;
  editorSplitOpen: boolean;
  editorSplitRatio: number;
  terminalSplitOpen: boolean;
  terminalSplitRatio: number;
  windowBounds?: WindowBoundsSettings | null;
  windowMaximized?: boolean | null;
}

export interface TerminalLauncherSettings {
  enabled: boolean;
  label: string;
  command?: string | null;
  args?: string[];
}

export interface MaruSettings {
  version: 1;
  ui: {
    activeAppMode: MaruAppMode;
    workspaceLastUsedModes: Partial<Record<WorkspaceId, MaruAppMode>>;
    draftsTab: DraftsTab;
    activeWorkspaceVisibility: WorkspaceVisibilitySetting;
    /** Legacy mirror of the left pane mode for downgrade compatibility. */
    editorViewMode: EditorViewModeSetting;
    editorPaneViewModes: EditorPaneViewModes;
    rightWorkbenchSurface: RightWorkbenchSurface;
    rightPaneTab: RightPaneTab;
    explorerPaneMode: ExplorerPaneMode;
    documentBrowserMode: DocumentBrowserMode;
    documentLabelMode: DocumentLabelMode;
    /** Maximum number of recent documents in the Today summary. */
    todaySummaryRows: number;
    workspaceFileFilter: WorkspaceFileFilter;
    filesBrowserMode: FilesBrowserMode;
    filesSortKey: FilesSortKey;
    documentSortKey: SortKey;
    scratchpadSortKey: SortKey;
    filesEditorViewMode: EditorViewModeSetting;
    scratchpadEditorViewMode: EditorViewModeSetting;
    filesListAttributes: FilesListAttribute[];
    binaryFileIncludePatterns: string[];
    documentViews: DocumentViewDefinition[];
    /** Documents-pane submodule scope, keyed by workspace path. Holds the
     *  EXCLUDED scope ids only ("." = workspace root, i.e. documents outside
     *  every submodule), so a newly added submodule stays visible. */
    documentSubmoduleScope: Record<string, string[]>;
    favorites: FavoriteItem[];
    // Both "collapsed*" keys have always stored the *expanded* folder set, so
    // an empty array means fully collapsed and new folders stay closed.
    collapsedTreeFolders: string[];
    collapsedFileFolders: string[];
    scratchpadExpandedFolders: string[];
    documentTreeStateInitialized: boolean;
    fileTreeStateInitialized: boolean;
    fileQueueDefaultOperation: FileQueueDefaultOperation;
    themeMode: ThemeMode;
    accentColor: string;
    layout: LayoutSettings;
  };
  scan: {
    includeDotFolders: string[];
  };
  terminal: {
    // Legacy migration inputs only. The live panel state is
    // `ui.layout.terminalOpen` / `ui.layout.terminalHeight`; normalize
    // re-derives these two mirrors from layout on every save, and the
    // layout normalizer reads them back only when migrating pre-layout
    // settings files. Do not consume them in new code.
    defaultPanelOpen: boolean;
    lastHeight: number;
    theme: TerminalTheme;
    autoLaunch: TerminalLauncherId | null;
    launchers: Record<TerminalLauncherId, TerminalLauncherSettings>;
    copyOnSelect: boolean;
    shortcuts: TerminalShortcutMap;
    /** Inject MARU_* env + --add-dir from the active item into agent sessions. */
    injectActiveContext: boolean;
    /** How "attach active item" inserts a file reference into a focused agent. */
    attachMentionStyle: TerminalAttachMentionStyle;
  };
  ai: AiSettings;
  comms: CommsSettings;
  meetings: MeetingsSettings;
  tasks: TasksSettings;
  diagram: DiagramSettings;
  graph: GraphSettingsV3;
  inboxChannels: Record<string, unknown>;
  composer: ComposerSettings;
  connectors: Record<string, unknown>;
}

export interface CommsSettings {
  outlook: {
    enabled: boolean;
    maxResults: number;
    m365Path: string | null;
  };
  telegram: {
    enabled: boolean;
    polling: boolean;
    intervalSeconds: number;
    maxResults: number;
    pythonPath: string | null;
    scriptPath: string | null;
    sessionFile: string | null;
    monitorConfigPath: string | null;
    legacyAutoDrop: boolean;
  };
  kakao: {
    /** Base URL of the relay operator console (the daemon's `ui.bind`). */
    relayUiUrl: string;
  };
}

export interface MeetingsSettings {
  enabled: boolean;
  root: string | null;
  filenameTemplate: string;
  guides: {
    quickStart: string | null;
    glossary: string | null;
    people: string | null;
    tagStandards: string | null;
    notesGuidelines: string | null;
  };
  hooks: {
    autoTaskExtract: boolean;
    autoVaultExtract: boolean;
    autoVaultConnect: boolean;
    appendVaultLog: boolean;
  };
  defaultTypes: string[];
  calendarStartHour: number;
}

export interface TasksSettings {
  enabled: boolean;
  root: string | null;
  timezone: string | null;
  gwsBinary: string | null;
  defaultView: TasksDefaultView;
  weekStartsOn: WeekStartsOn;
  calendarStartHour: number;
  defaultTaskList: string | null;
  /** Only after the workspace overrides: `workspace.config.yaml` names the
   *  default task list, so the one in the settings has no effect. */
  taskListFromWorkspace?: boolean;
  defaultCalendar: string | null;
  hooks: {
    appendVaultLog: boolean;
  };
  today: TasksTodaySettings;
}

export interface TasksTodaySettings {
  enabled: boolean;
  /** HH:MM local time the logical day rolls over. */
  dayStart: string;
  /** HH:MM local time the day window ends (sleep boundary). */
  sleepStart: string;
  notificationEnabled: boolean;
  autoOpenFirstDailyLaunch: boolean;
  autoPlan: boolean;
  /** How many items the plan's Top lane holds. A planner constraint, not a
   *  display cap: promotion and yesterday-routing enforce it too. */
  topLaneSize: number;
  dailyFocusCapMinutes: number;
  provisionalEstimateMinutes: number;
  /** Empty = all enabled calendars count toward availability. */
  availabilityCalendars: string[];
  calendarDestination: string;
  calendarBlockSyncPolicy: string;
  googleCompletionPolicy: string;
  journalRoot: string;
}

export interface ComposerSettings {
  lintDismissals: Record<string, string[]>;
}

/** Minimum importance for scheduled task-extraction candidates to become drafts. */
export type AiTaskIngestMinImportance = "high" | "medium" | "low";

export const ADAPTIVE_WORKLOADS = ["auto", "routine", "implementation", "deep-analysis", "independent-review", "documents-teaching", "visual-production"] as const;
export type AdaptiveWorkload = typeof ADAPTIVE_WORKLOADS[number];
export interface AdaptivePolicy {
  enabled: boolean;
  workload: AdaptiveWorkload;
  agent?: AiRuntime;
}

export interface AiSettings {
  /** Opt-in dot policy selection, resolved independently for each invocation. */
  adaptivePolicy?: AdaptivePolicy;
  /** Agent runtime used by default for skill dispatch + structured runs. */
  defaultRuntime: AiRuntime;
  /** Runtime used for inbox classification; "inherit" resolves to defaultRuntime. */
  classifierRuntime: AiClassifierRuntime;
  /** Candidates below this importance are skipped during draft ingestion. */
  taskIngestMinImportance: AiTaskIngestMinImportance;
  /** Permission mode passed to the agent CLI (Claude `--permission-mode`). */
  permissionMode: AiPermissionMode;
  /** Optional absolute paths overriding PATH-based CLI resolution. */
  commandOverrides: { claude: string | null; codex: string | null; kimi: string | null; kiro: string | null };
  /** Round-trip-safe carrier for unmodeled/legacy keys (providers, defaults, …). */
  extra: Record<string, unknown>;
}

export interface DiagramSettings {
  lastDocument: string | null;
  /** Starred pattern ids in the pattern gallery (deduped, registry order kept by user). */
  favoritePatterns: string[];
  /** Most-recently-applied pattern ids, most recent first, capped. */
  recentPatterns: string[];
}

export const DIAGRAM_RECENT_PATTERNS_CAP = 12;
export const DIAGRAM_FAVORITE_PATTERNS_CAP = 24;

export type GraphSource = "vault" | "workspace";
export type GraphMode = "global" | "local" | "chains";

export interface GraphFilterProfile {
  domains: string[];
  /** Node origins to keep; empty = all. Values: "workspace" | "knowledge". */
  origins: string[];
  types: string[];
  relations: string[];
  community: number | null;
  showUnresolved: boolean;
  showGenerated: boolean;
  /** Minimum distinct visible neighbors; 0 = all authored notes. */
  minVisibleNeighbors: number;
}

export interface GraphDisplaySettings {
  arrows: "typed" | "all" | "none";
  labels: "low" | "balanced" | "high";
  colorMode: "neutral" | "domain" | "community" | "origin";
  relationColors: boolean;
  theme: "dark" | "light" | "app";
  accent: "seal" | "violet" | "green";
  nodeScale: number;
  edgeScale: number;
}

export interface GraphLocalTarget {
  ownerWorkspacePath: string | null;
  relPath: string;
}

/** Canonical handoff into graph mode. Source is explicit because the same
 * relative path may exist in both the active vault and the full workspace. */
export interface GraphOpenTarget {
  source: GraphSource;
  localTarget: GraphLocalTarget;
}

/** Saved view: source/mode/local target/filter profile/display only —
 *  transient query, selection, path, camera, overlay state excluded. */
export interface GraphSavedView {
  id: string;
  name: string;
  source: GraphSource;
  mode: GraphMode;
  localTarget: GraphLocalTarget | null;
  profile: GraphFilterProfile;
  display: GraphDisplaySettings;
}

export interface GraphPanelSettings {
  pinned: boolean;
  width: number;
}

export interface GraphSettingsV3 {
  schemaVersion: 3;
  source: GraphSource;
  mode: GraphMode;
  localDepth: 1 | 2 | 3;
  localDirection: "both" | "incoming" | "outgoing";
  searchAsFilter: boolean;
  /** relPath patterns treated as generated content: trailing "/" = prefix
   *  match, otherwise exact filename match (case-insensitive). */
  generatedPatterns: string[];
  profiles: Record<GraphSource, GraphFilterProfile>;
  display: GraphDisplaySettings;
  panels: GraphPanelSettings;
  savedViews: GraphSavedView[];
}

export const GRAPH_PANEL_WIDTH_MIN = 280;
export const GRAPH_PANEL_WIDTH_MAX = 480;
export const GRAPH_SCALE_MIN = 0.5;
export const GRAPH_SCALE_MAX = 2;

// "log.md" covers legacy vaults only; the current extensionless vault log is
// not a document node (vault listing skips extensionless files), so it needs no pattern.
export const DEFAULT_GRAPH_GENERATED_PATTERNS = ["reports/", "log.md"];

export function defaultGraphFilterProfile(): GraphFilterProfile {
  return {
    domains: [],
    origins: [],
    types: [],
    relations: [],
    community: null,
    showUnresolved: false,
    showGenerated: false,
    minVisibleNeighbors: 0,
  };
}

export function defaultGraphDisplay(): GraphDisplaySettings {
  return {
    arrows: "none",
    labels: "low",
    colorMode: "origin",
    relationColors: false,
    theme: "dark",
    accent: "seal",
    nodeScale: 1,
    edgeScale: 0.8,
  };
}

export const DEFAULT_GRAPH_NOISE_PATTERNS = DEFAULT_GRAPH_GENERATED_PATTERNS;

export const COMMS_PROVIDER_RESULTS_MIN = 1;
export const COMMS_PROVIDER_RESULTS_MAX = 200;
export const TELEGRAM_POLL_INTERVAL_MIN_SECONDS = 30;
export const TELEGRAM_POLL_INTERVAL_MAX_SECONDS = 86400;
export const MEETINGS_CALENDAR_START_HOUR_MIN = 0;
export const MEETINGS_CALENDAR_START_HOUR_MAX = 23;
export const TASKS_CALENDAR_START_HOUR_MIN = 0;
export const TASKS_CALENDAR_START_HOUR_MAX = 23;

export const DEFAULT_MARU_SETTINGS: MaruSettings = {
  version: 1,
  ui: {
    activeAppMode: "pkm",
    workspaceLastUsedModes: {},
    draftsTab: "ideas",
    activeWorkspaceVisibility: "private",
    editorViewMode: "source",
    editorPaneViewModes: {
      left: "source",
      right: "source",
    },
    rightWorkbenchSurface: "editor",
    rightPaneTab: "workspace",
    explorerPaneMode: "documents",
    documentBrowserMode: "tree",
    documentLabelMode: "title",
    todaySummaryRows: 10,
    workspaceFileFilter: "all",
    filesBrowserMode: "list",
    filesSortKey: "name",
    // Matches the scan's own mtime-desc order, so the default view is unchanged.
    documentSortKey: "modifiedDesc",
    // Keeps the collection-grouped view as the Scratchpad default.
    scratchpadSortKey: "name",
    filesEditorViewMode: "source",
    scratchpadEditorViewMode: "source",
    filesListAttributes: [...DEFAULT_FILES_LIST_ATTRIBUTES],
    binaryFileIncludePatterns: [...DEFAULT_BINARY_FILE_INCLUDE_PATTERNS],
    documentViews: [],
    documentSubmoduleScope: {},
    favorites: [],
    collapsedTreeFolders: [],
    collapsedFileFolders: [],
    scratchpadExpandedFolders: ["memos", "temp"],
    documentTreeStateInitialized: false,
    fileTreeStateInitialized: false,
    fileQueueDefaultOperation: "copy",
    themeMode: "system",
    accentColor: "#b23a26",
    layout: {
      documentsPaneOpen: true,
      documentsPaneWidth: 340,
      filesTreeOpen: true,
      filesTreeWidth: 260,
      filesPreviewOpen: true,
      filesPreviewWidth: 440,
      todaySidebarWidth: TODAY_LAYOUT_LIMITS.todaySidebarWidth.defaultValue,
      tasksSidebarWidth: TODAY_LAYOUT_LIMITS.tasksSidebarWidth.defaultValue,
      calendarAgendaWidth: TODAY_LAYOUT_LIMITS.calendarAgendaWidth.defaultValue,
      taskDetailsWidth: TODAY_LAYOUT_LIMITS.taskDetailsWidth.defaultValue,
      scratchpadTreeOpen: true,
      scratchpadTreeWidth: SCRATCHPAD_TREE_WIDTH.defaultValue,
      scratchpadListHeight: SCRATCHPAD_LIST_HEIGHT.defaultValue,
      scratchpadListWidth: SCRATCHPAD_LIST_WIDTH.defaultValue,
      draftsListWidth: DRAFTS_LIST_WIDTH.defaultValue,
      outlineOpen: true,
      outlinePaneWidth: 280,
      terminalOpen: false,
      terminalHeight: 260,
      terminalDock: "bottom",
      terminalWidth: 640,
      terminalMaximized: false,
      toolPanelSurface: "terminal",
      editorSplitOpen: false,
      editorSplitRatio: 0.5,
      terminalSplitOpen: false,
      terminalSplitRatio: 0.5,
      windowBounds: null,
      windowMaximized: null,
    },
  },
  scan: {
    includeDotFolders: [],
  },
  terminal: {
    defaultPanelOpen: false,
    lastHeight: 260,
    theme: "dark",
    autoLaunch: "shell",
    launchers: {
      claude: {
        enabled: true,
        label: "Claude Code",
      },
      codex: {
        enabled: true,
        label: "Codex",
      },
      kimi: {
        enabled: true,
        label: "Kimi",
      },
      kiro: {
        enabled: true,
        label: "Kiro",
      },
      shell: {
        enabled: true,
        label: "Shell",
      },
    },
    copyOnSelect: false,
    shortcuts: { ...DEFAULT_TERMINAL_SHORTCUTS },
    injectActiveContext: true,
    attachMentionStyle: "mention",
  },
  ai: {
    defaultRuntime: "claude",
    classifierRuntime: "inherit",
    taskIngestMinImportance: "medium",
    permissionMode: "plan",
    adaptivePolicy: { enabled: false, workload: "auto" },
    commandOverrides: { claude: null, codex: null, kimi: null, kiro: null },
    extra: {},
  },
  comms: {
    outlook: {
      enabled: true,
      maxResults: 50,
      m365Path: null,
    },
    telegram: {
      enabled: true,
      polling: false,
      intervalSeconds: 60,
      maxResults: 50,
      pythonPath: null,
      scriptPath: null,
      sessionFile: null,
      monitorConfigPath: null,
      legacyAutoDrop: false,
    },
    kakao: {
      relayUiUrl: DEFAULT_KAKAO_RELAY_UI_URL,
    },
  },
  meetings: {
    enabled: true,
    root: "meetings",
    filenameTemplate: "YYMMDD-meeting-{slug}.md",
    guides: {
      quickStart: null,
      glossary: null,
      people: null,
      tagStandards: null,
      notesGuidelines: null,
    },
    hooks: {
      autoTaskExtract: true,
      autoVaultExtract: true,
      autoVaultConnect: true,
      appendVaultLog: true,
    },
    defaultTypes: ["회의", "상담", "강의", "워크숍", "발표"],
    calendarStartHour: 8,
  },
  tasks: {
    enabled: true,
    root: "tasks",
    timezone: "Asia/Seoul",
    gwsBinary: null,
    defaultView: "week",
    weekStartsOn: 1,
    calendarStartHour: 8,
    defaultTaskList: null,
    defaultCalendar: null,
    hooks: {
      appendVaultLog: true,
    },
    today: {
      enabled: true,
      dayStart: "03:30",
      sleepStart: "21:30",
      notificationEnabled: true,
      autoOpenFirstDailyLaunch: true,
      autoPlan: true,
      topLaneSize: 3,
      dailyFocusCapMinutes: 480,
      provisionalEstimateMinutes: 30,
      availabilityCalendars: [],
      calendarDestination: "defaultCalendar",
      calendarBlockSyncPolicy: "explicit",
      googleCompletionPolicy: "on-explicit-complete",
      journalRoot: "tasks/daily",
    },
  },
  diagram: {
    lastDocument: null,
    favoritePatterns: [],
    recentPatterns: [],
  },
  graph: {
    schemaVersion: 3,
    source: "vault",
    mode: "global",
    localDepth: 2,
    localDirection: "both",
    searchAsFilter: false,
    generatedPatterns: DEFAULT_GRAPH_GENERATED_PATTERNS,
    profiles: {
      vault: defaultGraphFilterProfile(),
      workspace: defaultGraphFilterProfile(),
    },
    display: defaultGraphDisplay(),
    panels: {
      pinned: false,
      width: 320,
    },
    savedViews: [],
  },
  inboxChannels: {},
  composer: {
    lintDismissals: {},
  },
  connectors: {},
};

export function normalizeMaruSettings(value: unknown): MaruSettings {
  if (!isRecord(value)) return cloneDefaultSettings();
  const ui = isRecord(value.ui) ? value.ui : {};
  const terminal = isRecord(value.terminal) ? value.terminal : {};
  const launchers = isRecord(terminal.launchers) ? terminal.launchers : {};
  const legacyAi = isRecord(value.ai) ? value.ai : {};
  const legacyRuntimes = isRecord(legacyAi.runtimes) ? legacyAi.runtimes : {};
  const layout = normalizeLayout(ui.layout, terminal);
  const editorPaneViewModes = normalizeEditorPaneViewModes(
    ui.editorPaneViewModes,
    parseEditorViewModeSetting(ui.editorViewMode) ?? "source",
  );

  return {
    version: 1,
    ui: {
      activeAppMode: normalizeActiveAppMode(ui),
      workspaceLastUsedModes: normalizeWorkspaceLastUsedModes(ui.workspaceLastUsedModes),
      draftsTab: ui.activeAppMode === "gap" || ui.rightWorkbenchSurface === "gap" || ui.draftsTab === "gap"
        ? "gap"
        : "ideas",
      activeWorkspaceVisibility:
        parseWorkspaceVisibilitySetting(ui.activeWorkspaceVisibility) ?? "private",
      // Legacy mirror always equals the normalized left pane so both fields
      // can never desync, whatever junk the raw input contained.
      editorViewMode: editorPaneViewModes.left,
      editorPaneViewModes,
      rightWorkbenchSurface: parseRightWorkbenchSurface(ui.rightWorkbenchSurface) ?? "editor",
      rightPaneTab: parseRightPaneTab(ui.rightPaneTab) ?? "workspace",
      explorerPaneMode: parseExplorerPaneMode(ui.explorerPaneMode) ?? "documents",
      documentBrowserMode: parseBrowserMode(ui.documentBrowserMode) ?? "tree",
      documentLabelMode: parseDocumentLabelMode(ui.documentLabelMode) ?? "title",
      todaySummaryRows: normalizeIntegerInRange(ui.todaySummaryRows ?? ui.dashboardListRows, 3, 50, 10),
      workspaceFileFilter: parseWorkspaceFileFilter(ui.workspaceFileFilter) ?? "all",
      filesBrowserMode: "list",
      filesSortKey: parseFilesSortKey(ui.filesSortKey) ?? "name",
      documentSortKey: parseFilesSortKey(ui.documentSortKey) ?? "modifiedDesc",
      scratchpadSortKey: parseFilesSortKey(ui.scratchpadSortKey) ?? "name",
      filesEditorViewMode:
        parseEditorViewModeSetting(ui.filesEditorViewMode) ?? "source",
      scratchpadEditorViewMode:
        parseEditorViewModeSetting(ui.scratchpadEditorViewMode) ?? "source",
      filesListAttributes: normalizeFilesListAttributes(ui.filesListAttributes),
      binaryFileIncludePatterns: normalizeBinaryFileIncludePatterns(
        ui.binaryFileIncludePatterns,
      ),
      documentViews: normalizeDocumentViews(ui.documentViews),
      documentSubmoduleScope: normalizePathKeyedStringLists(ui.documentSubmoduleScope),
      favorites: normalizeFavoriteItems(ui.favorites),
      collapsedTreeFolders: parseStringArray(ui.collapsedTreeFolders),
      collapsedFileFolders: parseStringArray(ui.collapsedFileFolders),
      scratchpadExpandedFolders:
        ui.scratchpadExpandedFolders === undefined
          ? [...DEFAULT_MARU_SETTINGS.ui.scratchpadExpandedFolders]
          : parseStringArray(ui.scratchpadExpandedFolders),
      documentTreeStateInitialized: typeof ui.documentTreeStateInitialized === "boolean"
        ? ui.documentTreeStateInitialized
        : false,
      fileTreeStateInitialized: typeof ui.fileTreeStateInitialized === "boolean"
        ? ui.fileTreeStateInitialized
        : false,
      fileQueueDefaultOperation:
        parseFileQueueDefaultOperation(ui.fileQueueDefaultOperation) ?? "copy",
      themeMode: parseThemeMode(ui.themeMode) ?? DEFAULT_MARU_SETTINGS.ui.themeMode,
      accentColor: normalizeHexColor(ui.accentColor, DEFAULT_MARU_SETTINGS.ui.accentColor),
      layout,
    },
    scan: {
      includeDotFolders: normalizeDotFolderIncludes(value.scan),
    },
    terminal: {
      defaultPanelOpen: layout.terminalOpen,
      lastHeight: layout.terminalHeight,
      theme:
        terminal.theme === "light" || terminal.theme === "solarized"
          ? terminal.theme
          : "dark",
      autoLaunch: parseAutoLaunch(terminal.autoLaunch),
      launchers: {
        claude: normalizeLauncher(
          launchers.claude ?? legacyRuntimes["claude-code"],
          DEFAULT_MARU_SETTINGS.terminal.launchers.claude,
        ),
        codex: normalizeLauncher(
          launchers.codex ?? legacyRuntimes.codex,
          DEFAULT_MARU_SETTINGS.terminal.launchers.codex,
        ),
        kimi: normalizeLauncher(
          launchers.kimi,
          DEFAULT_MARU_SETTINGS.terminal.launchers.kimi,
        ),
        kiro: normalizeLauncher(
          launchers.kiro,
          DEFAULT_MARU_SETTINGS.terminal.launchers.kiro,
        ),
        shell: normalizeLauncher(
          launchers.shell,
          DEFAULT_MARU_SETTINGS.terminal.launchers.shell,
        ),
      },
      injectActiveContext:
        typeof terminal.injectActiveContext === "boolean"
          ? terminal.injectActiveContext
          : DEFAULT_MARU_SETTINGS.terminal.injectActiveContext,
      copyOnSelect:
        typeof terminal.copyOnSelect === "boolean"
          ? terminal.copyOnSelect
          : DEFAULT_MARU_SETTINGS.terminal.copyOnSelect,
      shortcuts: normalizeTerminalShortcuts(terminal.shortcuts),
      attachMentionStyle: parseAttachMentionStyle(terminal.attachMentionStyle),
    },
    ai: normalizeAi(value.ai),
    comms: normalizeCommsSettings(value.comms),
    meetings: normalizeMeetingsSettings(value.meetings),
    tasks: normalizeTasksSettings(value.tasks),
    diagram: normalizeDiagramSettings(value.diagram),
    graph: normalizeGraphSettings(value.graph),
    inboxChannels: isRecord(value.inboxChannels) ? value.inboxChannels : {},
    composer: normalizeComposerSettings(value.composer),
    connectors: isRecord(value.connectors) ? value.connectors : {},
  };
}

export function serializeMaruSettings(settings: MaruSettings): unknown {
  return normalizeMaruSettings(settings);
}

export interface WorkspaceM365AuthConfig {
  appId: string | null;
  tenantId: string | null;
}

export function readWorkspaceM365AuthConfig(
  workspaceConfig: { io?: unknown } | null,
): WorkspaceM365AuthConfig {
  const io = isRecord(workspaceConfig?.io) ? workspaceConfig.io : null;
  const providers = isRecord(io?.providers) ? io.providers : null;
  const outlook = canonicalM365ProviderConfig(providers);
  return {
    appId: readProviderString(outlook, ["app_id", "appId"]),
    tenantId: readProviderString(outlook, ["tenant_id", "tenantId"]),
  };
}

export function validateWorkspaceM365ProviderConfig(
  workspaceConfig: { io?: unknown } | null,
): string | null {
  const io = isRecord(workspaceConfig?.io) ? workspaceConfig.io : null;
  const providers = isRecord(io?.providers) ? io.providers : null;
  if (!providers) return null;
  const providerName = hasOwn(providers, "mso")
    ? "mso"
    : hasOwn(providers, "outlook")
      ? "outlook"
      : null;
  if (!providerName || isRecord(providers[providerName])) return null;
  return `Invalid workspace.config.yaml: io.providers.${providerName} must be a mapping`;
}

export function applyWorkspaceCommsOverrides(
  settings: CommsSettings,
  workspaceConfig: { io?: unknown } | null,
): CommsSettings {
  const io = isRecord(workspaceConfig?.io) ? workspaceConfig.io : null;
  const providers = isRecord(io?.providers) ? io.providers : null;
  if (!providers) return settings;
  const outlook = canonicalM365ProviderConfig(providers);
  const telegram = providerConfig(providers, "telegram");
  return {
    outlook: {
      ...settings.outlook,
      enabled: readBoolean(outlook, ["enabled"], settings.outlook.enabled),
      maxResults: readInteger(
        outlook,
        ["maxResults", "max_results", "limit"],
        settings.outlook.maxResults,
        COMMS_PROVIDER_RESULTS_MIN,
        COMMS_PROVIDER_RESULTS_MAX,
      ),
      m365Path: readOptionalString(
        outlook,
        [
          "m365Path",
          "m365_path",
          "cliPath",
          "cli_path",
          "command",
          "commandPath",
          "command_path",
          "m365Command",
          "m365_command",
        ],
        settings.outlook.m365Path,
      ),
    },
    telegram: {
      ...settings.telegram,
      enabled: readBoolean(telegram, ["enabled"], settings.telegram.enabled),
      polling: readBoolean(telegram, ["polling"], settings.telegram.polling),
      intervalSeconds: readInteger(
        telegram,
        ["intervalSeconds", "interval_seconds", "pollSeconds", "poll_seconds"],
        settings.telegram.intervalSeconds,
        TELEGRAM_POLL_INTERVAL_MIN_SECONDS,
        TELEGRAM_POLL_INTERVAL_MAX_SECONDS,
      ),
      maxResults: readInteger(
        telegram,
        ["maxResults", "max_results", "limit"],
        settings.telegram.maxResults,
        COMMS_PROVIDER_RESULTS_MIN,
        COMMS_PROVIDER_RESULTS_MAX,
      ),
      pythonPath: readOptionalString(
        telegram,
        ["pythonPath", "python_path"],
        settings.telegram.pythonPath,
      ),
      scriptPath: readOptionalString(
        telegram,
        ["scriptPath", "script_path"],
        settings.telegram.scriptPath,
      ),
      sessionFile: readOptionalString(
        telegram,
        ["sessionFile", "session_file"],
        settings.telegram.sessionFile,
      ),
      monitorConfigPath: readOptionalString(
        providerNestedRecord(telegram, "secrets"),
        ["monitorConfigPath", "monitor_config_path", "monitorConfig", "monitor_config"],
        readOptionalString(
          telegram,
          ["monitorConfigPath", "monitor_config_path", "monitorConfig", "monitor_config"],
          settings.telegram.monitorConfigPath,
        ),
      ),
      legacyAutoDrop: readBoolean(
        telegram,
        ["legacyAutoDrop", "legacy_auto_drop"],
        settings.telegram.legacyAutoDrop,
      ),
    },
    kakao: {
      ...settings.kakao,
      relayUiUrl: normalizeKakaoRelayUiUrl(
        readOptionalString(
          providerConfig(providers, "kakao"),
          ["relayUiUrl", "relay_ui_url"],
          settings.kakao.relayUiUrl,
        ),
      ),
    },
  };
}

export function applyWorkspaceMeetingsOverrides(
  settings: MeetingsSettings,
  workspaceConfig: Record<string, unknown> | null,
): MeetingsSettings {
  const meetingNotes = isRecord(workspaceConfig?.meeting_notes)
    ? workspaceConfig.meeting_notes
    : isRecord(workspaceConfig?.meetings)
      ? workspaceConfig.meetings
      : null;
  if (!meetingNotes) return settings;
  const guides = isRecord(meetingNotes.guides) ? meetingNotes.guides : null;
  const hooks = isRecord(meetingNotes.hooks) ? meetingNotes.hooks : null;
  return {
    ...settings,
    enabled: readBoolean(meetingNotes, ["enabled"], settings.enabled),
    root: readOptionalString(meetingNotes, ["root", "path"], settings.root),
    filenameTemplate:
      readOptionalString(
        meetingNotes,
        ["filenameTemplate", "filename_template", "template"],
        settings.filenameTemplate,
      ) ?? settings.filenameTemplate,
    guides: {
      quickStart: readOptionalString(
        guides,
        ["quickStart", "quick_start", "quickStartPath", "quick_start_path"],
        settings.guides.quickStart,
      ),
      glossary: readOptionalString(
        guides,
        ["glossary", "glossaryPath", "glossary_path"],
        settings.guides.glossary,
      ),
      people: readOptionalString(
        guides,
        ["people", "peoplePath", "people_path"],
        settings.guides.people,
      ),
      tagStandards: readOptionalString(
        guides,
        ["tagStandards", "tag_standards", "tagStandardsPath", "tag_standards_path"],
        settings.guides.tagStandards,
      ),
      notesGuidelines: readOptionalString(
        guides,
        [
          "notesGuidelines",
          "notes_guidelines",
          "notesGuidelinesPath",
          "notes_guidelines_path",
        ],
        settings.guides.notesGuidelines,
      ),
    },
    hooks: {
      autoTaskExtract: readBoolean(
        hooks,
        ["autoTaskExtract", "auto_task_extract"],
        settings.hooks.autoTaskExtract,
      ),
      autoVaultExtract: readBoolean(
        hooks,
        ["autoVaultExtract", "auto_vault_extract"],
        settings.hooks.autoVaultExtract,
      ),
      autoVaultConnect: readBoolean(
        hooks,
        ["autoVaultConnect", "auto_vault_connect"],
        settings.hooks.autoVaultConnect,
      ),
      appendVaultLog: readBoolean(
        hooks,
        ["appendVaultLog", "append_vault_log"],
        settings.hooks.appendVaultLog,
      ),
    },
    defaultTypes: normalizeStringList(
      readKey(meetingNotes, ["defaultTypes", "default_types"]),
      settings.defaultTypes,
    ),
    calendarStartHour: readInteger(
      meetingNotes,
      ["calendarStartHour", "calendar_start_hour"],
      settings.calendarStartHour,
      MEETINGS_CALENDAR_START_HOUR_MIN,
      MEETINGS_CALENDAR_START_HOUR_MAX,
    ),
  };
}

export function applyWorkspaceTasksOverrides(
  settings: TasksSettings,
  workspaceConfig: Record<string, unknown> | null,
): TasksSettings {
  const taskManagement = isRecord(workspaceConfig?.task_management)
    ? workspaceConfig.task_management
    : isRecord(workspaceConfig?.tasks)
      ? workspaceConfig.tasks
      : null;
  const google = isRecord(taskManagement?.google)
    ? taskManagement.google
    : isRecord(workspaceConfig?.google)
      ? workspaceConfig.google
      : null;
  const googleTasks = isRecord(google?.tasks) ? google.tasks : null;
  const googleCalendar = isRecord(google?.calendar) ? google.calendar : null;
  const hooks = isRecord(taskManagement?.hooks) ? taskManagement.hooks : null;
  if (!taskManagement && !googleTasks && !googleCalendar) return settings;
  const taskList = (fallback: string | null) =>
    readOptionalString(
      googleTasks,
      ["defaultList", "default_list", "list", "listKey", "list_key"],
      readOptionalString(taskManagement, ["defaultTaskList", "default_task_list"], fallback),
    );
  return {
    ...settings,
    enabled: readBoolean(taskManagement, ["enabled"], settings.enabled),
    root: readOptionalString(taskManagement, ["root", "path"], settings.root),
    timezone: readOptionalString(
      taskManagement,
      ["timezone", "time_zone", "tz"],
      settings.timezone,
    ),
    gwsBinary: readOptionalString(
      taskManagement,
      ["gwsBinary", "gws_binary", "gwsPath", "gws_path", "command", "commandPath"],
      settings.gwsBinary,
    ),
    defaultView:
      parseTasksDefaultView(readKey(taskManagement, ["defaultView", "default_view", "view"]))
      ?? settings.defaultView,
    weekStartsOn:
      parseWeekStartsOn(readKey(taskManagement, ["weekStartsOn", "week_starts_on"]))
      ?? settings.weekStartsOn,
    calendarStartHour: readInteger(
      taskManagement,
      ["calendarStartHour", "calendar_start_hour"],
      settings.calendarStartHour,
      TASKS_CALENDAR_START_HOUR_MIN,
      TASKS_CALENDAR_START_HOUR_MAX,
    ),
    defaultTaskList: taskList(settings.defaultTaskList),
    ...(taskList(null) ? { taskListFromWorkspace: true } : {}),
    defaultCalendar: readOptionalString(
      googleCalendar,
      ["defaultCalendar", "default_calendar", "calendar", "calendarKey", "calendar_key"],
      readOptionalString(
        taskManagement,
        ["defaultCalendar", "default_calendar"],
        settings.defaultCalendar,
      ),
    ),
    hooks: {
      appendVaultLog: readBoolean(
        hooks,
        ["appendVaultLog", "append_vault_log"],
        settings.hooks.appendVaultLog,
      ),
    },
  };
}

function cloneDefaultSettings(): MaruSettings {
  return {
    ...DEFAULT_MARU_SETTINGS,
    ui: {
      ...DEFAULT_MARU_SETTINGS.ui,
      workspaceLastUsedModes: {},
      binaryFileIncludePatterns: [
        ...DEFAULT_MARU_SETTINGS.ui.binaryFileIncludePatterns,
      ],
      filesListAttributes: [...DEFAULT_MARU_SETTINGS.ui.filesListAttributes],
      documentViews: DEFAULT_MARU_SETTINGS.ui.documentViews.map((view) => ({ ...view })),
      documentSubmoduleScope: { ...DEFAULT_MARU_SETTINGS.ui.documentSubmoduleScope },
      favorites: DEFAULT_MARU_SETTINGS.ui.favorites.map((favorite) => ({ ...favorite })),
      collapsedTreeFolders: [...DEFAULT_MARU_SETTINGS.ui.collapsedTreeFolders],
      collapsedFileFolders: [...DEFAULT_MARU_SETTINGS.ui.collapsedFileFolders],
      scratchpadExpandedFolders: [
        ...DEFAULT_MARU_SETTINGS.ui.scratchpadExpandedFolders,
      ],
      documentTreeStateInitialized: DEFAULT_MARU_SETTINGS.ui.documentTreeStateInitialized,
      fileTreeStateInitialized: DEFAULT_MARU_SETTINGS.ui.fileTreeStateInitialized,
      layout: { ...DEFAULT_MARU_SETTINGS.ui.layout },
    },
    scan: {
      includeDotFolders: [...DEFAULT_MARU_SETTINGS.scan.includeDotFolders],
    },
    terminal: {
      ...DEFAULT_MARU_SETTINGS.terminal,
      launchers: {
        claude: { ...DEFAULT_MARU_SETTINGS.terminal.launchers.claude },
        codex: { ...DEFAULT_MARU_SETTINGS.terminal.launchers.codex },
        kimi: { ...DEFAULT_MARU_SETTINGS.terminal.launchers.kimi },
        kiro: { ...DEFAULT_MARU_SETTINGS.terminal.launchers.kiro },
        shell: { ...DEFAULT_MARU_SETTINGS.terminal.launchers.shell },
      },
      shortcuts: { ...DEFAULT_MARU_SETTINGS.terminal.shortcuts },
    },
    ai: {
      ...DEFAULT_MARU_SETTINGS.ai,
      commandOverrides: { ...DEFAULT_MARU_SETTINGS.ai.commandOverrides },
      extra: { ...DEFAULT_MARU_SETTINGS.ai.extra },
    },
    comms: {
      outlook: { ...DEFAULT_MARU_SETTINGS.comms.outlook },
      telegram: { ...DEFAULT_MARU_SETTINGS.comms.telegram },
      kakao: { ...DEFAULT_MARU_SETTINGS.comms.kakao },
    },
    meetings: {
      ...DEFAULT_MARU_SETTINGS.meetings,
      guides: { ...DEFAULT_MARU_SETTINGS.meetings.guides },
      hooks: { ...DEFAULT_MARU_SETTINGS.meetings.hooks },
      defaultTypes: [...DEFAULT_MARU_SETTINGS.meetings.defaultTypes],
    },
    tasks: {
      ...DEFAULT_MARU_SETTINGS.tasks,
      hooks: { ...DEFAULT_MARU_SETTINGS.tasks.hooks },
      today: {
        ...DEFAULT_MARU_SETTINGS.tasks.today,
        availabilityCalendars: [...DEFAULT_MARU_SETTINGS.tasks.today.availabilityCalendars],
      },
    },
    diagram: {
      ...DEFAULT_MARU_SETTINGS.diagram,
    },
    graph: {
      ...DEFAULT_MARU_SETTINGS.graph,
      generatedPatterns: [...DEFAULT_MARU_SETTINGS.graph.generatedPatterns],
      profiles: {
        vault: {
          ...DEFAULT_MARU_SETTINGS.graph.profiles.vault,
          domains: [...DEFAULT_MARU_SETTINGS.graph.profiles.vault.domains],
          origins: [...DEFAULT_MARU_SETTINGS.graph.profiles.vault.origins],
          types: [...DEFAULT_MARU_SETTINGS.graph.profiles.vault.types],
          relations: [...DEFAULT_MARU_SETTINGS.graph.profiles.vault.relations],
        },
        workspace: {
          ...DEFAULT_MARU_SETTINGS.graph.profiles.workspace,
          domains: [...DEFAULT_MARU_SETTINGS.graph.profiles.workspace.domains],
          origins: [...DEFAULT_MARU_SETTINGS.graph.profiles.workspace.origins],
          types: [...DEFAULT_MARU_SETTINGS.graph.profiles.workspace.types],
          relations: [...DEFAULT_MARU_SETTINGS.graph.profiles.workspace.relations],
        },
      },
      display: { ...DEFAULT_MARU_SETTINGS.graph.display },
      panels: { ...DEFAULT_MARU_SETTINGS.graph.panels },
      savedViews: [],
    },
    inboxChannels: {},
    composer: {
      lintDismissals: {},
    },
    connectors: {},
  };
}

/** Path-keyed string lists (composer lint dismissals, Documents submodule
 *  scope): junk becomes {}, and an empty list is dropped rather than stored. */
function normalizePathKeyedStringLists(value: unknown): Record<string, string[]> {
  const source = isRecord(value) ? value : {};
  const out: Record<string, string[]> = {};
  for (const [key, ids] of Object.entries(source)) {
    const cleanIds = parseStringArray(ids);
    if (cleanIds.length > 0) out[key] = cleanIds;
  }
  return out;
}

function normalizeComposerSettings(value: unknown): ComposerSettings {
  const composer = isRecord(value) ? value : {};
  return { lintDismissals: normalizePathKeyedStringLists(composer.lintDismissals) };
}

function normalizePatternIdList(value: unknown, cap: number): string[] {
  const out: string[] = [];
  for (const id of parseStringArray(value)) {
    if (!id.trim() || out.includes(id)) continue;
    out.push(id);
    if (out.length >= cap) break;
  }
  return out;
}

function normalizeDiagramSettings(value: unknown): DiagramSettings {
  const diagram = isRecord(value) ? value : {};
  return {
    lastDocument: readOptionalString(
      diagram,
      ["lastDocument", "last_document", "activeName", "active_name"],
      DEFAULT_MARU_SETTINGS.diagram.lastDocument,
    ),
    favoritePatterns: normalizePatternIdList(
      diagram.favoritePatterns ?? diagram.favorite_patterns,
      DIAGRAM_FAVORITE_PATTERNS_CAP,
    ),
    recentPatterns: normalizePatternIdList(
      diagram.recentPatterns ?? diagram.recent_patterns,
      DIAGRAM_RECENT_PATTERNS_CAP,
    ),
  };
}

/** Ranged integer setting. Absent or non-numeric input falls back to the
 *  default; a real number is clamped, so a 0 typed into a min-1 field lands on
 *  1 rather than silently reverting. `clampNumber` alone cannot do this:
 *  `Number(null)` is 0, so a null would clamp to the minimum instead of
 *  falling back. */
function normalizeIntegerInRange(
  value: unknown,
  min: number,
  max: number,
  fallback: number,
): number {
  if (typeof value !== "number" && typeof value !== "string") return fallback;
  const number = Number(value);
  if (!Number.isFinite(number)) return fallback;
  return Math.min(max, Math.max(min, Math.round(number)));
}

function clampNumber(value: unknown, min: number, max: number, fallback: number): number {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, n));
}

function normalizeGraphFilterProfile(value: unknown): GraphFilterProfile {
  const profile = isRecord(value) ? value : {};
  const defaults = defaultGraphFilterProfile();
  const community = profile.community;
  const minNeighbors = Number(profile.minVisibleNeighbors);
  return {
    domains: parseStringArray(profile.domains),
    origins: parseStringArray(profile.origins).filter(
      (origin) => origin === "workspace" || origin === "knowledge",
    ),
    types: parseStringArray(profile.types),
    relations: parseStringArray(profile.relations),
    community:
      typeof community === "number" && Number.isFinite(community) ? community : null,
    showUnresolved: profile.showUnresolved === true,
    showGenerated: profile.showGenerated === true,
    minVisibleNeighbors:
      profile.minVisibleNeighbors === undefined
        ? defaults.minVisibleNeighbors
        : Number.isFinite(minNeighbors) && minNeighbors > 0
          ? Math.floor(minNeighbors)
          : 0,
  };
}

function normalizeGraphDisplay(value: unknown): GraphDisplaySettings {
  const display = isRecord(value) ? value : {};
  const defaults = defaultGraphDisplay();
  return {
    arrows:
      display.arrows === "all" || display.arrows === "typed" ? display.arrows : defaults.arrows,
    labels:
      display.labels === "balanced" || display.labels === "high" ? display.labels : defaults.labels,
    colorMode:
      display.colorMode === "domain"
      || display.colorMode === "community"
      || display.colorMode === "neutral"
      || display.colorMode === "origin"
        ? display.colorMode
        : defaults.colorMode,
    relationColors:
      typeof display.relationColors === "boolean"
        ? display.relationColors
        : defaults.relationColors,
    theme:
      display.theme === "light" || display.theme === "app" ? display.theme : defaults.theme,
    accent:
      display.accent === "seal" || display.accent === "green" || display.accent === "violet"
        ? display.accent
        : defaults.accent,
    nodeScale: clampNumber(display.nodeScale, GRAPH_SCALE_MIN, GRAPH_SCALE_MAX, 1),
    edgeScale: clampNumber(
      display.edgeScale,
      GRAPH_SCALE_MIN,
      GRAPH_SCALE_MAX,
      defaults.edgeScale,
    ),
  };
}

function normalizeLegacyGraphDisplay(value: unknown): GraphDisplaySettings {
  const display = isRecord(value) ? value : {};
  return {
    arrows:
      display.arrows === "all" || display.arrows === "none" ? display.arrows : "typed",
    labels:
      display.labels === "low" || display.labels === "high" ? display.labels : "balanced",
    colorMode: "community",
    relationColors: true,
    // Pre-V3 graphs always followed the app theme; keep that for migrated data.
    // Only fresh installs adopt the new dark default.
    theme: "app",
    accent: "violet",
    nodeScale: clampNumber(display.nodeScale, GRAPH_SCALE_MIN, GRAPH_SCALE_MAX, 1),
    edgeScale: clampNumber(display.edgeScale, GRAPH_SCALE_MIN, GRAPH_SCALE_MAX, 1),
  };
}

function normalizeGraphPanels(value: unknown): GraphPanelSettings {
  const panels = isRecord(value) ? value : {};
  return {
    pinned: panels.pinned === true,
    width: Math.round(
      clampNumber(panels.width, GRAPH_PANEL_WIDTH_MIN, GRAPH_PANEL_WIDTH_MAX, 320),
    ),
  };
}

function migrateLegacyGraphPanels(value: unknown): GraphPanelSettings {
  const panels = isRecord(value) ? value : {};
  const filterWidth = clampNumber(
    panels.filterWidth,
    GRAPH_PANEL_WIDTH_MIN,
    GRAPH_PANEL_WIDTH_MAX,
    320,
  );
  const workbenchWidth = clampNumber(
    panels.workbenchWidth,
    GRAPH_PANEL_WIDTH_MIN,
    GRAPH_PANEL_WIDTH_MAX,
    320,
  );
  return {
    pinned: false,
    width: Math.round(Math.max(filterWidth, workbenchWidth)),
  };
}

function normalizeGraphLocalTarget(value: unknown): GraphLocalTarget | null {
  if (!isRecord(value)) return null;
  const relPath = typeof value.relPath === "string" ? value.relPath.trim() : "";
  if (!relPath) return null;
  return {
    ownerWorkspacePath:
      typeof value.ownerWorkspacePath === "string" && value.ownerWorkspacePath.trim()
        ? value.ownerWorkspacePath
        : null,
    relPath,
  };
}

function normalizeGraphSavedViews(value: unknown, legacy = false): GraphSavedView[] {
  if (!Array.isArray(value)) return [];
  const views: GraphSavedView[] = [];
  for (const item of value) {
    if (!isRecord(item)) continue;
    const id = typeof item.id === "string" ? item.id.trim() : "";
    const name = typeof item.name === "string" ? item.name.trim() : "";
    if (!id || !name) continue;
    views.push({
      id,
      name,
      source: item.source === "workspace" ? "workspace" : "vault",
      mode: item.mode === "local" || item.mode === "chains" ? item.mode : "global",
      localTarget: normalizeGraphLocalTarget(item.localTarget),
      profile: normalizeGraphFilterProfile(item.profile),
      display: legacy ? normalizeLegacyGraphDisplay(item.display) : normalizeGraphDisplay(item.display),
    });
  }
  return views.slice(0, 50);
}

/** V1 (pre-V5) graph settings shape, accepted only as migration input. */
interface GraphSettingsV1 {
  source?: unknown;
  scope?: unknown;
  view?: unknown;
  localDepth?: unknown;
  localDirection?: unknown;
  searchAsFilter?: unknown;
  noisePatterns?: unknown;
  filters?: {
    domains?: unknown;
    types?: unknown;
    community?: unknown;
    showGhosts?: unknown;
    showNoise?: unknown;
    minDegree?: unknown;
  };
}

/** V1 -> V2 migration: `all` -> workspace; showGhosts -> showUnresolved;
 *  showNoise -> showGenerated; connectivity -> max(minDegree, connected ? 1 : 0).
 *  Legacy filters copy only into the previously active source's profile. */
interface GraphSettingsV2 {
  schemaVersion: 2;
  source: GraphSource;
  mode: GraphMode;
  localDepth: 1 | 2 | 3;
  localDirection: "both" | "incoming" | "outgoing";
  searchAsFilter: boolean;
  generatedPatterns: string[];
  profiles: Record<GraphSource, GraphFilterProfile>;
  display: {
    arrows: "typed" | "all" | "none";
    labels: "low" | "balanced" | "high";
    nodeScale: number;
    edgeScale: number;
  };
  panels: {
    filtersOpen: boolean;
    workbenchOpen: boolean;
    filterWidth: number;
    workbenchWidth: number;
  };
  savedViews: unknown[];
}

function legacyDefaultGraphFilterProfile(): GraphFilterProfile {
  return { ...defaultGraphFilterProfile(), minVisibleNeighbors: 1 };
}

function migrateGraphSettingsV1(graph: GraphSettingsV1): GraphSettingsV2 {
  const filters = isRecord(graph.filters) ? graph.filters : {};
  const community = filters.community;
  const minDegree = Number(filters.minDegree);
  const connected = graph.scope !== "all";
  const source: GraphSource =
    graph.source === "workspace" || graph.source === "all" ? "workspace" : "vault";
  // V1 treated "unknown" as authored data only while showNoise was enabled.
  // Preserve that behavior when translating the old filter into V2's explicit
  // "untyped" authored-content type.
  const legacyTypes = parseStringArray(filters.types);
  const types = legacyTypes.flatMap((type) => {
    if (type !== "unknown") return [type];
    return filters.showNoise === true ? ["untyped"] : [];
  });
  const profile: GraphFilterProfile = {
    domains: parseStringArray(filters.domains),
    origins: [],
    types,
    relations: [],
    community:
      typeof community === "number" && Number.isFinite(community) ? community : null,
    showUnresolved: filters.showGhosts === true,
    showGenerated: filters.showNoise === true,
    minVisibleNeighbors: Math.max(
      Number.isFinite(minDegree) && minDegree > 0 ? Math.floor(minDegree) : 0,
      connected ? 1 : 0,
    ),
  };
  return {
    schemaVersion: 2,
    source,
    mode: graph.view === "chains" ? "chains" : "global",
    localDepth: graph.localDepth === 1 || graph.localDepth === 3 ? graph.localDepth : 2,
    localDirection:
      graph.localDirection === "incoming" || graph.localDirection === "outgoing"
        ? graph.localDirection
        : "both",
    searchAsFilter: graph.searchAsFilter === true,
    // An explicit empty array is preserved (user cleared the defaults).
    generatedPatterns:
      graph.noisePatterns === undefined
        ? DEFAULT_GRAPH_GENERATED_PATTERNS
        : parseStringArray(graph.noisePatterns).map((p) => p.trim()).filter(Boolean),
    profiles: {
      vault: source === "vault" ? profile : legacyDefaultGraphFilterProfile(),
      workspace: source === "workspace" ? profile : legacyDefaultGraphFilterProfile(),
    },
    display: { arrows: "typed", labels: "balanced", nodeScale: 1, edgeScale: 1 },
    panels: {
      filtersOpen: true,
      workbenchOpen: true,
      filterWidth: 248,
      workbenchWidth: 344,
    },
    savedViews: [],
  };
}

function isLegacyDefaultProfile(profile: GraphFilterProfile): boolean {
  return (
    profile.domains.length === 0 &&
    profile.origins.length === 0 &&
    profile.types.length === 0 &&
    profile.relations.length === 0 &&
    profile.community == null &&
    !profile.showUnresolved &&
    !profile.showGenerated &&
    profile.minVisibleNeighbors === 1
  );
}

function migrateGraphSettingsV2(graph: Record<string, unknown>): GraphSettingsV3 {
  const profiles = isRecord(graph.profiles) ? graph.profiles : {};
  const migrateProfile = (value: unknown) => {
    const normalized = normalizeGraphFilterProfile(value);
    return isLegacyDefaultProfile(normalized)
      ? { ...normalized, minVisibleNeighbors: 0 }
      : normalized;
  };
  const legacyDisplay = normalizeLegacyGraphDisplay(graph.display);
  const isDefaultDisplay =
    legacyDisplay.arrows === "typed" &&
    legacyDisplay.labels === "balanced" &&
    legacyDisplay.nodeScale === 1 &&
    legacyDisplay.edgeScale === 1;
  return {
    schemaVersion: 3,
    source: graph.source === "workspace" ? "workspace" : "vault",
    mode: graph.mode === "local" || graph.mode === "chains" ? graph.mode : "global",
    localDepth: graph.localDepth === 1 || graph.localDepth === 3 ? graph.localDepth : 2,
    localDirection:
      graph.localDirection === "incoming" || graph.localDirection === "outgoing"
        ? graph.localDirection
        : "both",
    searchAsFilter: graph.searchAsFilter === true,
    generatedPatterns:
      graph.generatedPatterns === undefined
        ? DEFAULT_GRAPH_GENERATED_PATTERNS
        : parseStringArray(graph.generatedPatterns).map((p) => p.trim()).filter(Boolean),
    profiles: {
      vault: migrateProfile(profiles.vault),
      workspace: migrateProfile(profiles.workspace),
    },
    display: isDefaultDisplay ? { ...defaultGraphDisplay(), theme: "app" } : legacyDisplay,
    panels: migrateLegacyGraphPanels(graph.panels),
    savedViews: normalizeGraphSavedViews(graph.savedViews, true),
  };
}

function normalizeGraphSettings(value: unknown): GraphSettingsV3 {
  const graph = isRecord(value) ? value : {};
  if (graph.schemaVersion === 2) {
    return migrateGraphSettingsV2(graph);
  }
  // Fresh installs (no stored graph settings) skip migration and take the V3
  // defaults below; only real pre-V3 data routes through the migration chain.
  if (graph.schemaVersion !== 3 && Object.keys(graph).length > 0) {
    return migrateGraphSettingsV2(
      migrateGraphSettingsV1(graph as GraphSettingsV1) as unknown as Record<string, unknown>,
    );
  }
  const profiles = isRecord(graph.profiles) ? graph.profiles : {};
  return {
    schemaVersion: 3,
    source: graph.source === "workspace" ? "workspace" : "vault",
    mode: graph.mode === "local" || graph.mode === "chains" ? graph.mode : "global",
    localDepth: graph.localDepth === 1 || graph.localDepth === 3 ? graph.localDepth : 2,
    localDirection:
      graph.localDirection === "incoming" || graph.localDirection === "outgoing"
        ? graph.localDirection
        : "both",
    searchAsFilter: graph.searchAsFilter === true,
    generatedPatterns:
      graph.generatedPatterns === undefined
        ? DEFAULT_GRAPH_GENERATED_PATTERNS
        : parseStringArray(graph.generatedPatterns).map((p) => p.trim()).filter(Boolean),
    profiles: {
      vault: normalizeGraphFilterProfile(profiles.vault),
      workspace: normalizeGraphFilterProfile(profiles.workspace),
    },
    display: normalizeGraphDisplay(graph.display),
    panels: normalizeGraphPanels(graph.panels),
    savedViews: normalizeGraphSavedViews(graph.savedViews),
  };
}

function normalizeCommsSettings(value: unknown): CommsSettings {
  const comms = isRecord(value) ? value : {};
  const outlook = isRecord(comms.outlook) ? comms.outlook : {};
  const telegram = isRecord(comms.telegram) ? comms.telegram : {};
  const kakao = isRecord(comms.kakao) ? comms.kakao : {};
  return {
    outlook: {
      enabled: typeof outlook.enabled === "boolean"
        ? outlook.enabled
        : DEFAULT_MARU_SETTINGS.comms.outlook.enabled,
      maxResults: normalizeInteger(
        outlook.maxResults,
        DEFAULT_MARU_SETTINGS.comms.outlook.maxResults,
        COMMS_PROVIDER_RESULTS_MIN,
        COMMS_PROVIDER_RESULTS_MAX,
      ),
      m365Path: normalizeOptionalString(outlook.m365Path),
    },
    telegram: {
      enabled: typeof telegram.enabled === "boolean"
        ? telegram.enabled
        : DEFAULT_MARU_SETTINGS.comms.telegram.enabled,
      polling: typeof telegram.polling === "boolean"
        ? telegram.polling
        : DEFAULT_MARU_SETTINGS.comms.telegram.polling,
      intervalSeconds: normalizeInteger(
        telegram.intervalSeconds,
        DEFAULT_MARU_SETTINGS.comms.telegram.intervalSeconds,
        TELEGRAM_POLL_INTERVAL_MIN_SECONDS,
        TELEGRAM_POLL_INTERVAL_MAX_SECONDS,
      ),
      maxResults: normalizeInteger(
        telegram.maxResults,
        DEFAULT_MARU_SETTINGS.comms.telegram.maxResults,
        COMMS_PROVIDER_RESULTS_MIN,
        COMMS_PROVIDER_RESULTS_MAX,
      ),
      pythonPath: normalizeOptionalString(telegram.pythonPath),
      scriptPath: normalizeOptionalString(telegram.scriptPath),
      sessionFile: normalizeOptionalString(telegram.sessionFile),
      monitorConfigPath: normalizeOptionalString(telegram.monitorConfigPath),
      legacyAutoDrop: typeof telegram.legacyAutoDrop === "boolean"
        ? telegram.legacyAutoDrop
        : DEFAULT_MARU_SETTINGS.comms.telegram.legacyAutoDrop,
    },
    kakao: {
      relayUiUrl: normalizeKakaoRelayUiUrl(kakao.relayUiUrl),
    },
  };
}

function normalizeMeetingsSettings(value: unknown): MeetingsSettings {
  const meetings = isRecord(value) ? value : {};
  const guides = isRecord(meetings.guides) ? meetings.guides : {};
  const hooks = isRecord(meetings.hooks) ? meetings.hooks : {};
  return {
    enabled:
      typeof meetings.enabled === "boolean"
        ? meetings.enabled
        : DEFAULT_MARU_SETTINGS.meetings.enabled,
    root:
      typeof meetings.root === "undefined"
        ? DEFAULT_MARU_SETTINGS.meetings.root
        : normalizeOptionalString(meetings.root),
    filenameTemplate:
      typeof meetings.filenameTemplate === "string" && meetings.filenameTemplate.trim()
        ? meetings.filenameTemplate.trim()
        : DEFAULT_MARU_SETTINGS.meetings.filenameTemplate,
    guides: {
      quickStart: normalizeOptionalString(guides.quickStart),
      glossary: normalizeOptionalString(guides.glossary),
      people: normalizeOptionalString(guides.people),
      tagStandards: normalizeOptionalString(guides.tagStandards),
      notesGuidelines: normalizeOptionalString(guides.notesGuidelines),
    },
    hooks: {
      autoTaskExtract:
        typeof hooks.autoTaskExtract === "boolean"
          ? hooks.autoTaskExtract
          : DEFAULT_MARU_SETTINGS.meetings.hooks.autoTaskExtract,
      autoVaultExtract:
        typeof hooks.autoVaultExtract === "boolean"
          ? hooks.autoVaultExtract
          : DEFAULT_MARU_SETTINGS.meetings.hooks.autoVaultExtract,
      autoVaultConnect:
        typeof hooks.autoVaultConnect === "boolean"
          ? hooks.autoVaultConnect
          : DEFAULT_MARU_SETTINGS.meetings.hooks.autoVaultConnect,
      appendVaultLog:
        typeof hooks.appendVaultLog === "boolean"
          ? hooks.appendVaultLog
          : DEFAULT_MARU_SETTINGS.meetings.hooks.appendVaultLog,
    },
    defaultTypes: normalizeStringList(
      meetings.defaultTypes,
      DEFAULT_MARU_SETTINGS.meetings.defaultTypes,
    ),
    calendarStartHour: normalizeInteger(
      meetings.calendarStartHour,
      DEFAULT_MARU_SETTINGS.meetings.calendarStartHour,
      MEETINGS_CALENDAR_START_HOUR_MIN,
      MEETINGS_CALENDAR_START_HOUR_MAX,
    ),
  };
}

function normalizeTasksSettings(value: unknown): TasksSettings {
  const tasks = isRecord(value) ? value : {};
  const hooks = isRecord(tasks.hooks) ? tasks.hooks : {};
  return {
    enabled:
      typeof tasks.enabled === "boolean"
        ? tasks.enabled
        : DEFAULT_MARU_SETTINGS.tasks.enabled,
    root:
      typeof tasks.root === "undefined"
        ? DEFAULT_MARU_SETTINGS.tasks.root
        : normalizeOptionalString(tasks.root),
    timezone:
      typeof tasks.timezone === "undefined"
        ? DEFAULT_MARU_SETTINGS.tasks.timezone
        : normalizeOptionalString(tasks.timezone),
    gwsBinary: normalizeOptionalString(tasks.gwsBinary),
    defaultView:
      parseTasksDefaultView(tasks.defaultView) ?? DEFAULT_MARU_SETTINGS.tasks.defaultView,
    weekStartsOn:
      parseWeekStartsOn(tasks.weekStartsOn) ?? DEFAULT_MARU_SETTINGS.tasks.weekStartsOn,
    calendarStartHour: normalizeInteger(
      tasks.calendarStartHour,
      DEFAULT_MARU_SETTINGS.tasks.calendarStartHour,
      TASKS_CALENDAR_START_HOUR_MIN,
      TASKS_CALENDAR_START_HOUR_MAX,
    ),
    defaultTaskList: normalizeOptionalString(tasks.defaultTaskList),
    defaultCalendar: normalizeOptionalString(tasks.defaultCalendar),
    hooks: {
      appendVaultLog:
        typeof hooks.appendVaultLog === "boolean"
          ? hooks.appendVaultLog
          : DEFAULT_MARU_SETTINGS.tasks.hooks.appendVaultLog,
    },
    today: normalizeTasksTodaySettings(tasks.today),
  };
}

const TODAY_HHMM_PATTERN = /^([01]\d|2[0-3]):[0-5]\d$/;

function normalizeTasksTodaySettings(value: unknown): TasksTodaySettings {
  const today = isRecord(value) ? value : {};
  const fallback = DEFAULT_MARU_SETTINGS.tasks.today;
  return {
    enabled: typeof today.enabled === "boolean" ? today.enabled : fallback.enabled,
    dayStart: normalizeDayTime(today.dayStart, fallback.dayStart),
    sleepStart: normalizeDayTime(today.sleepStart, fallback.sleepStart),
    notificationEnabled:
      typeof today.notificationEnabled === "boolean"
        ? today.notificationEnabled
        : fallback.notificationEnabled,
    autoOpenFirstDailyLaunch:
      typeof today.autoOpenFirstDailyLaunch === "boolean"
        ? today.autoOpenFirstDailyLaunch
        : fallback.autoOpenFirstDailyLaunch,
    autoPlan: typeof today.autoPlan === "boolean" ? today.autoPlan : fallback.autoPlan,
    topLaneSize: normalizeIntegerInRange(today.topLaneSize, 1, 10, fallback.topLaneSize),
    dailyFocusCapMinutes: normalizePositiveInteger(
      today.dailyFocusCapMinutes,
      fallback.dailyFocusCapMinutes,
    ),
    provisionalEstimateMinutes: normalizePositiveInteger(
      today.provisionalEstimateMinutes,
      fallback.provisionalEstimateMinutes,
    ),
    availabilityCalendars: parseStringArray(today.availabilityCalendars),
    calendarDestination:
      typeof today.calendarDestination === "string" && today.calendarDestination.trim()
        ? today.calendarDestination.trim()
        : fallback.calendarDestination,
    calendarBlockSyncPolicy:
      typeof today.calendarBlockSyncPolicy === "string" && today.calendarBlockSyncPolicy.trim()
        ? today.calendarBlockSyncPolicy.trim()
        : fallback.calendarBlockSyncPolicy,
    googleCompletionPolicy:
      typeof today.googleCompletionPolicy === "string" && today.googleCompletionPolicy.trim()
        ? today.googleCompletionPolicy.trim()
        : fallback.googleCompletionPolicy,
    journalRoot:
      typeof today.journalRoot === "string" && today.journalRoot.trim()
        ? today.journalRoot.trim()
        : fallback.journalRoot,
  };
}

function normalizeDayTime(value: unknown, fallback: string): string {
  return typeof value === "string" && TODAY_HHMM_PATTERN.test(value.trim())
    ? value.trim()
    : fallback;
}

function normalizePositiveInteger(value: unknown, fallback: number): number {
  const number = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(number) || number <= 0) return fallback;
  return Math.floor(number);
}

function providerConfig(
  providers: Record<string, unknown>,
  ...names: string[]
): Record<string, unknown> | null {
  for (const name of names) {
    const value = providers[name];
    if (isRecord(value)) return value;
  }
  return null;
}

function canonicalM365ProviderConfig(
  providers: Record<string, unknown> | null,
): Record<string, unknown> | null {
  if (!providers) return null;
  if (hasOwn(providers, "mso")) {
    return isRecord(providers.mso) ? providers.mso : null;
  }
  if (hasOwn(providers, "outlook")) {
    return isRecord(providers.outlook) ? providers.outlook : null;
  }
  return null;
}

function hasOwn(record: Record<string, unknown>, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(record, key);
}

function readProviderString(
  provider: Record<string, unknown> | null,
  keys: string[],
): string | null {
  if (!provider) return null;
  for (const key of keys) {
    const value = provider[key];
    if (typeof value === "string" && value.trim()) return value.trim();
  }
  return null;
}

function providerNestedRecord(
  record: Record<string, unknown> | null,
  key: string,
): Record<string, unknown> | null {
  const value = record?.[key];
  return isRecord(value) ? value : null;
}

function readBoolean(
  record: Record<string, unknown> | null,
  keys: string[],
  fallback: boolean,
): boolean {
  const value = readKey(record, keys);
  return typeof value === "boolean" ? value : fallback;
}

function readInteger(
  record: Record<string, unknown> | null,
  keys: string[],
  fallback: number,
  min: number,
  max: number,
): number {
  return normalizeInteger(readKey(record, keys), fallback, min, max);
}

function readOptionalString(
  record: Record<string, unknown> | null,
  keys: string[],
  fallback: string | null,
): string | null {
  const value = readKey(record, keys);
  return value === undefined ? fallback : normalizeOptionalString(value);
}

function readKey(record: Record<string, unknown> | null, keys: string[]): unknown {
  if (!record) return undefined;
  for (const key of keys) {
    if (key in record) return record[key];
  }
  return undefined;
}

function normalizeOptionalString(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

function normalizeInteger(value: unknown, fallback: number, min: number, max: number): number {
  const number = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(number)) return fallback;
  return Math.max(min, Math.min(max, Math.floor(number)));
}

function normalizeLauncher(
  value: unknown,
  fallback: TerminalLauncherSettings,
): TerminalLauncherSettings {
  if (!isRecord(value)) return { ...fallback };
  return {
    enabled: typeof value.enabled === "boolean" ? value.enabled : fallback.enabled,
    label: typeof value.label === "string" && value.label.trim() ? value.label : fallback.label,
    command: typeof value.command === "string" ? value.command : null,
    args: parseStringArray(value.args),
  };
}

function parseBrowserMode(value: unknown): DocumentBrowserMode | null {
  return value === "list" || value === "tree" ? value : null;
}

export function parseMaruAppMode(value: unknown): MaruAppMode | null {
  if (value === "architecture") return "diagram";
  if (value === "agents" || value === "dashboard") return "today";
  if (value === "gap") return "drafts";
  return value === "pkm" || value === "scratchpad" || value === "files" || value === "inbox" || value === "comms" || value === "meetings"
    || value === "review" || value === "today" || value === "tasks" || value === "catalog" || value === "studio" || value === "e2e"
    || value === "diagram" || value === "sites" || value === "graph" || value === "drafts"
    ? value
    : null;
}

function parseRightWorkbenchSurface(value: unknown): RightWorkbenchSurface | null {
  if (value === "editor") return value;
  const mode = parseMaruAppMode(value);
  return mode && mode !== "pkm" && mode !== "scratchpad" ? mode : null;
}

function normalizeWorkspaceLastUsedModes(value: unknown): MaruSettings["ui"]["workspaceLastUsedModes"] {
  const result: MaruSettings["ui"]["workspaceLastUsedModes"] = {};
  if (!isRecord(value)) return result;
  for (const { id, modes } of WORKSPACES) {
    const stored = id === "today" && value[id] === "dashboard" ? "today" : value[id];
    const mode = modes.find((candidate) => candidate === stored);
    if (mode) result[id] = mode;
  }
  return result;
}

function normalizeActiveAppMode(ui: Record<string, unknown>): MaruAppMode {
  const mode = parseMaruAppMode(ui.activeAppMode) ?? "pkm";
  const legacyExplorerMode = parseExplorerPaneMode(ui.explorerPaneMode);
  return mode === "pkm" && legacyExplorerMode === "files" ? "files" : mode;
}

function parseTasksDefaultView(value: unknown): TasksDefaultView | null {
  return value === "list" || value === "month" || value === "week" || value === "day"
    ? value
    : null;
}

function parseWeekStartsOn(value: unknown): WeekStartsOn | null {
  if (value === 0 || value === "0" || value === "sunday" || value === "sun") return 0;
  if (value === 1 || value === "1" || value === "monday" || value === "mon") return 1;
  return null;
}

function parseWorkspaceVisibilitySetting(value: unknown): WorkspaceVisibilitySetting | null {
  return value === "private" || value === "public" ? value : null;
}

function parseEditorViewModeSetting(value: unknown): EditorViewModeSetting | null {
  return value === "rich" || value === "source" || value === "preview" ? value : null;
}

function normalizeEditorPaneViewModes(
  value: unknown,
  legacy: EditorViewModeSetting,
): EditorPaneViewModes {
  const modes = isRecord(value) ? value : {};
  return {
    left: parseEditorViewModeSetting(modes.left) ?? legacy,
    right: parseEditorViewModeSetting(modes.right) ?? legacy,
  };
}

function parseRightPaneTab(value: unknown): RightPaneTab | null {
  return value === "workspace" || value === "outline" || value === "explorer" || value === "files"
    || value === "info" || value === "skills" || value === "guideline" || value === "evidence"
    || value === "shareOutbox"
    ? value
    : null;
}

function parseExplorerPaneMode(value: unknown): ExplorerPaneMode | null {
  return value === "documents" || value === "files" ? value : null;
}

function parseDocumentLabelMode(value: unknown): DocumentLabelMode | null {
  return value === "title" || value === "filename" || value === "both" ? value : null;
}

function parseWorkspaceFileFilter(value: unknown): WorkspaceFileFilter | null {
  return value === "all" || value === "tracked" || value === "binary" ? value : null;
}

function parseFilesSortKey(value: unknown): FilesSortKey | null {
  return value === "name" || value === "modifiedDesc" || value === "modifiedAsc" ? value : null;
}

function normalizeFilesListAttributes(value: unknown): FilesListAttribute[] {
  if (!Array.isArray(value)) return [...DEFAULT_FILES_LIST_ATTRIBUTES];
  if (value.length === 0) return [];
  const valid = new Set<FilesListAttribute>(ALL_FILES_LIST_ATTRIBUTES);
  const attrs: FilesListAttribute[] = [];
  for (const item of value) {
    if (typeof item !== "string") continue;
    if (!valid.has(item as FilesListAttribute)) continue;
    if (!attrs.includes(item as FilesListAttribute)) attrs.push(item as FilesListAttribute);
  }
  return attrs.length > 0 ? attrs : [...DEFAULT_FILES_LIST_ATTRIBUTES];
}

function parseFileQueueDefaultOperation(value: unknown): FileQueueDefaultOperation | null {
  return value === "copy" || value === "move" ? value : null;
}

function parseThemeMode(value: unknown): ThemeMode | null {
  return value === "system" || value === "light" || value === "dark" ? value : null;
}

function parseTerminalDock(value: unknown): TerminalDock | null {
  return value === "bottom" || value === "right" ? value : null;
}

function parseAutoLaunch(value: unknown): TerminalLauncherId | null {
  if (value === null) return null;
  return value === "claude" || value === "codex" || value === "kimi" || value === "kiro" || value === "shell"
    ? value
    : DEFAULT_MARU_SETTINGS.terminal.autoLaunch;
}

function parseAttachMentionStyle(value: unknown): TerminalAttachMentionStyle {
  return value === "mention" || value === "path" || value === "read"
    ? value
    : DEFAULT_MARU_SETTINGS.terminal.attachMentionStyle;
}

function parseStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is string => typeof item === "string");
}

function normalizeStringList(value: unknown, fallback: readonly string[]): string[] {
  const source =
    typeof value === "string"
      ? value.split(",")
      : Array.isArray(value)
        ? value
        : fallback;
  const items: string[] = [];
  const seen = new Set<string>();
  for (const item of source) {
    if (typeof item !== "string") continue;
    const normalized = item.trim();
    if (!normalized) continue;
    const key = normalized.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    items.push(normalized);
  }
  return items.length > 0 ? items : [...fallback];
}

export function normalizeDotFolderIncludes(value: unknown): string[] {
  const source = isRecord(value) ? value.includeDotFolders : value;
  const includes: string[] = [];
  const seen = new Set<string>();
  for (const item of parseStringArray(source)) {
    const normalized = item.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
    if (!normalized || normalized.includes("..") || /[*?]/.test(normalized)) continue;
    const segments = normalized.split("/").filter(Boolean);
    if (!segments.some((segment) => segment.startsWith("."))) continue;
    const key = normalized.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    includes.push(normalized);
  }
  return includes;
}

export function formatBinaryFileIncludePatterns(patterns: readonly string[]): string {
  return patterns.join("\n");
}

export function parseBinaryFileIncludePatternsText(text: string): string[] {
  return normalizePatternList(text.split(/\r?\n/), []);
}

function normalizeBinaryFileIncludePatterns(value: unknown): string[] {
  if (typeof value === "undefined" || value === null) {
    return [...DEFAULT_BINARY_FILE_INCLUDE_PATTERNS];
  }
  if (typeof value === "string") {
    return normalizePatternList(value.split(/\r?\n/), []);
  }
  if (Array.isArray(value)) {
    return normalizePatternList(value, []);
  }
  return [...DEFAULT_BINARY_FILE_INCLUDE_PATTERNS];
}

function normalizeDocumentViews(value: unknown): DocumentViewDefinition[] {
  if (!Array.isArray(value)) return [];
  const views: DocumentViewDefinition[] = [];
  const seen = new Set<string>();
  for (const item of value) {
    if (!isRecord(item)) continue;
    const id = normalizeViewToken(item.id);
    const label =
      typeof item.label === "string" && item.label.trim() ? item.label.trim() : null;
    if (!id || !label || seen.has(id)) continue;
    seen.add(id);
    const color = normalizeHexColor(item.color, "#8f4a80");
    const view: DocumentViewDefinition = { id, label, color };
    const type = normalizeOptionalText(item.type);
    const status = normalizeOptionalText(item.status);
    const pathPrefix = normalizePathPrefix(item.pathPrefix);
    const query = normalizeOptionalText(item.query);
    if (type) view.type = type;
    if (status) view.status = status;
    if (pathPrefix) view.pathPrefix = pathPrefix;
    if (query) view.query = query;
    if (!view.type && !view.status && !view.pathPrefix && !view.query) continue;
    views.push(view);
  }
  return views;
}

function normalizeFavoriteItems(value: unknown): FavoriteItem[] {
  if (!Array.isArray(value)) return [];
  const favorites: FavoriteItem[] = [];
  const seen = new Set<string>();
  for (const item of value) {
    if (!isRecord(item)) continue;
    const kind = item.kind === "file" || item.kind === "directory" ? item.kind : null;
    const relPath = normalizeFavoriteRelPath(item.relPath);
    if (!kind || !relPath) continue;
    const key = `${kind}:${relPath.toLowerCase()}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const label =
      typeof item.label === "string" && item.label.trim()
        ? item.label.trim()
        : relPath.split("/").pop() ?? relPath;
    favorites.push({
      kind,
      relPath,
      label,
      addedAt: typeof item.addedAt === "string" && item.addedAt.trim() ? item.addedAt.trim() : "",
    });
  }
  return favorites;
}

function normalizeFavoriteRelPath(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const normalized = value.trim().replace(/\\/g, "/").replace(/\/+$/g, "");
  if (!normalized || normalized.startsWith("/") || /^[A-Za-z]:\//.test(normalized)) return null;
  const parts = normalized.split("/").filter(Boolean);
  if (parts.length === 0 || parts.some((part) => part === "." || part === "..")) return null;
  return parts.join("/");
}

function normalizeViewToken(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const token = value.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "");
  return token || null;
}

function normalizeOptionalText(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

function normalizePathPrefix(value: unknown): string | null {
  const text = normalizeOptionalText(value);
  if (!text) return null;
  return text.replace(/\\/g, "/").replace(/^\/+/, "").replace(/\/+$/, "");
}

function normalizePatternList(values: unknown[], fallback: readonly string[]): string[] {
  const patterns: string[] = [];
  const seen = new Set<string>();
  for (const value of values) {
    if (typeof value !== "string") continue;
    const pattern = value.trim().replace(/\\/g, "/");
    if (!pattern || pattern.startsWith("#")) continue;
    const key = pattern.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    patterns.push(pattern);
  }
  return patterns.length > 0 || values.length > 0 ? patterns : [...fallback];
}

function normalizeLayout(value: unknown, legacyTerminal: Record<string, unknown>): LayoutSettings {
  const layout = isRecord(value) ? value : {};
  const legacyGraphSplit =
    layout.editorSplitOpen === true && layout.editorSplitSurface === "graph";
  const terminalOpen =
    legacyGraphSplit
      ? true
      : typeof layout.terminalOpen === "boolean"
      ? layout.terminalOpen
      : typeof legacyTerminal.defaultPanelOpen === "boolean"
        ? legacyTerminal.defaultPanelOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.terminalOpen;
  const terminalHeight = normalizeTerminalHeight(
    layout.terminalHeight ?? legacyTerminal.lastHeight,
  );
  return {
    documentsPaneOpen:
      typeof layout.documentsPaneOpen === "boolean"
        ? layout.documentsPaneOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.documentsPaneOpen,
    documentsPaneWidth: normalizePaneWidth(
      layout.documentsPaneWidth,
      DEFAULT_MARU_SETTINGS.ui.layout.documentsPaneWidth,
      260,
      560,
    ),
    filesTreeOpen:
      typeof layout.filesTreeOpen === "boolean"
        ? layout.filesTreeOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.filesTreeOpen,
    filesTreeWidth: normalizePaneWidth(
      layout.filesTreeWidth,
      DEFAULT_MARU_SETTINGS.ui.layout.filesTreeWidth,
      220,
      420,
    ),
    filesPreviewOpen:
      typeof layout.filesPreviewOpen === "boolean"
        ? layout.filesPreviewOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.filesPreviewOpen,
    // The upper bound is only a sanity limit on persisted junk. The real cap
    // is a viewport ratio applied in CSS, so the preview follows the window.
    filesPreviewWidth: normalizePaneWidth(
      layout.filesPreviewWidth,
      DEFAULT_MARU_SETTINGS.ui.layout.filesPreviewWidth,
      320,
      4000,
    ),
    todaySidebarWidth: clampTodayLayoutWidth(
      "todaySidebarWidth",
      typeof layout.todaySidebarWidth === "number"
        ? layout.todaySidebarWidth
        : TODAY_LAYOUT_LIMITS.todaySidebarWidth.defaultValue,
    ),
    tasksSidebarWidth: clampTodayLayoutWidth(
      "tasksSidebarWidth",
      typeof layout.tasksSidebarWidth === "number"
        ? layout.tasksSidebarWidth
        : TODAY_LAYOUT_LIMITS.tasksSidebarWidth.defaultValue,
    ),
    calendarAgendaWidth: clampTodayLayoutWidth(
      "calendarAgendaWidth",
      typeof layout.calendarAgendaWidth === "number"
        ? layout.calendarAgendaWidth
        : TODAY_LAYOUT_LIMITS.calendarAgendaWidth.defaultValue,
    ),
    taskDetailsWidth: clampTodayLayoutWidth(
      "taskDetailsWidth",
      typeof layout.taskDetailsWidth === "number"
        ? layout.taskDetailsWidth
        : TODAY_LAYOUT_LIMITS.taskDetailsWidth.defaultValue,
    ),
    scratchpadTreeOpen:
      typeof layout.scratchpadTreeOpen === "boolean"
        ? layout.scratchpadTreeOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.scratchpadTreeOpen,
    scratchpadTreeWidth: normalizePaneWidth(
      layout.scratchpadTreeWidth,
      SCRATCHPAD_TREE_WIDTH.defaultValue,
      SCRATCHPAD_TREE_WIDTH.min,
      SCRATCHPAD_TREE_WIDTH.max,
    ),
    scratchpadListHeight: normalizePaneWidth(
      layout.scratchpadListHeight,
      SCRATCHPAD_LIST_HEIGHT.defaultValue,
      SCRATCHPAD_LIST_HEIGHT.min,
      SCRATCHPAD_LIST_HEIGHT.max,
    ),
    scratchpadListWidth: normalizePaneWidth(
      layout.scratchpadListWidth,
      SCRATCHPAD_LIST_WIDTH.defaultValue,
      SCRATCHPAD_LIST_WIDTH.min,
      SCRATCHPAD_LIST_WIDTH.max,
    ),
    draftsListWidth: normalizePaneWidth(
      layout.draftsListWidth,
      DRAFTS_LIST_WIDTH.defaultValue,
      DRAFTS_LIST_WIDTH.min,
      DRAFTS_LIST_WIDTH.max,
    ),
    outlineOpen:
      typeof layout.outlineOpen === "boolean"
        ? layout.outlineOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.outlineOpen,
    outlinePaneWidth: normalizePaneWidth(
      layout.outlinePaneWidth,
      DEFAULT_MARU_SETTINGS.ui.layout.outlinePaneWidth,
      240,
      520,
    ),
    terminalOpen,
    terminalHeight,
    terminalDock:
      legacyGraphSplit
        ? "right"
        : parseTerminalDock(layout.terminalDock) ??
          DEFAULT_MARU_SETTINGS.ui.layout.terminalDock,
    terminalWidth: normalizeTerminalWidth(layout.terminalWidth),
    terminalMaximized: legacyGraphSplit
      ? // Match openGraphPanel: a migrated graph split lands as a normal-size
        // panel, never a full-screen one.
        false
      : typeof layout.terminalMaximized === "boolean"
        ? layout.terminalMaximized
        : DEFAULT_MARU_SETTINGS.ui.layout.terminalMaximized,
    toolPanelSurface:
      layout.toolPanelSurface === "graph" || legacyGraphSplit ? "graph" : "terminal",
    editorSplitOpen:
      legacyGraphSplit
        ? false
        : typeof layout.editorSplitOpen === "boolean"
        ? layout.editorSplitOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.editorSplitOpen,
    editorSplitRatio: normalizeSplitRatio(layout.editorSplitRatio),
    terminalSplitOpen:
      typeof layout.terminalSplitOpen === "boolean"
        ? layout.terminalSplitOpen
        : DEFAULT_MARU_SETTINGS.ui.layout.terminalSplitOpen,
    terminalSplitRatio: normalizeSplitRatio(layout.terminalSplitRatio),
    windowBounds: normalizeWindowBounds(layout.windowBounds),
    windowMaximized:
      typeof layout.windowMaximized === "boolean" ? layout.windowMaximized : null,
  };
}

function normalizeSplitRatio(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return 0.5;
  }
  return Math.min(0.7, Math.max(0.3, value));
}

function normalizePaneWidth(
  value: unknown,
  fallback: number,
  min: number,
  max: number,
): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.round(Math.min(max, Math.max(min, value)));
}

function normalizeWindowBounds(value: unknown): WindowBoundsSettings | null {
  if (!isRecord(value)) return null;
  const x = finiteNumber(value.x);
  const y = finiteNumber(value.y);
  const width = finiteNumber(value.width);
  const height = finiteNumber(value.height);
  if (x == null || y == null || width == null || height == null) return null;
  if (width < 640 || height < 480) return null;
  return {
    x: Math.round(x),
    y: Math.round(y),
    width: Math.round(width),
    height: Math.round(height),
  };
}

function finiteNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function normalizeHexColor(value: unknown, fallback: string): string {
  if (typeof value !== "string") return fallback;
  const trimmed = value.trim();
  return /^#[0-9a-fA-F]{6}$/.test(trimmed) ? trimmed.toLowerCase() : fallback;
}

function normalizeTerminalHeight(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return DEFAULT_MARU_SETTINGS.terminal.lastHeight;
  }
  return Math.min(520, Math.max(160, Math.round(value)));
}

function normalizeTerminalWidth(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return DEFAULT_MARU_SETTINGS.ui.layout.terminalWidth;
  }
  // Keep in step with MIN_WIDTH in TerminalPanel.tsx: the right-docked header
  // needs 390px to keep tabs, theme, and window buttons on one row. Widths
  // stored below this by an older build are pulled up on load.
  return Math.max(400, Math.round(value));
}

const AI_PERMISSION_MODES: AiPermissionMode[] = [
  "plan",
  "acceptEdits",
  "default",
  "auto-review",
  "bypassPermissions",
];
const AI_KNOWN_KEYS = new Set([
  "defaultRuntime",
  "classifierRuntime",
  "taskIngestMinImportance",
  "permissionMode",
  "adaptivePolicy",
  "commandOverrides",
  "extra",
]);

function parseAiRuntime(value: unknown): AiRuntime | null {
  return value === "claude" || value === "codex" || value === "kimi" || value === "kiro"
    ? value
    : null;
}

/**
 * Round-trip-safe normalizer for `ai`. Known keys are typed/validated; every
 * other key (legacy `providers`/`defaults`/`runtimes`, future fields) is folded
 * into `extra` so serialize→normalize never loses data.
 */
function normalizeAi(value: unknown): AiSettings {
  const fallback = DEFAULT_MARU_SETTINGS.ai;
  if (!isRecord(value)) {
    return {
      ...fallback,
      commandOverrides: { ...fallback.commandOverrides },
      extra: {},
    };
  }
  const policy = isRecord(value.adaptivePolicy) ? value.adaptivePolicy : {};
  const policyAgent = parseAiRuntime(policy.agent);
  const overrides = isRecord(value.commandOverrides) ? value.commandOverrides : {};
  const extra: Record<string, unknown> = isRecord(value.extra) ? { ...value.extra } : {};
  for (const [key, entry] of Object.entries(value)) {
    if (!AI_KNOWN_KEYS.has(key)) extra[key] = entry;
  }
  return {
    adaptivePolicy: {
      enabled: policy.enabled === true,
      workload: ADAPTIVE_WORKLOADS.includes(policy.workload as AdaptiveWorkload) ? policy.workload as AdaptiveWorkload : "auto",
      ...(policyAgent ? { agent: policyAgent } : {}),
    },
    defaultRuntime: parseAiRuntime(value.defaultRuntime) ?? fallback.defaultRuntime,
    classifierRuntime:
      value.classifierRuntime === "inherit"
        ? "inherit"
        : parseAiRuntime(value.classifierRuntime) ?? fallback.classifierRuntime,
    taskIngestMinImportance:
      value.taskIngestMinImportance === "high" ||
      value.taskIngestMinImportance === "medium" ||
      value.taskIngestMinImportance === "low"
        ? value.taskIngestMinImportance
        : fallback.taskIngestMinImportance,
    permissionMode: AI_PERMISSION_MODES.includes(value.permissionMode as AiPermissionMode)
      ? (value.permissionMode as AiPermissionMode)
      : fallback.permissionMode,
    commandOverrides: {
      claude: normalizeOptionalString(overrides.claude),
      codex: normalizeOptionalString(overrides.codex),
      kimi: normalizeOptionalString(overrides.kimi),
      kiro: normalizeOptionalString(overrides.kiro),
    },
    extra,
  };
}

/** Resolve the effective classifier runtime ("inherit" → defaultRuntime). */
export function resolveClassifierRuntime(ai: AiSettings): AiRuntime {
  return ai.classifierRuntime === "inherit" ? ai.defaultRuntime : ai.classifierRuntime;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
