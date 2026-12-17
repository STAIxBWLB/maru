import { memo, useState, type KeyboardEvent, type ReactNode } from "react";
import { CalendarCheck, FileText, Globe, Inbox, ListTodo, PanelRightClose, PanelRightOpen, Route, Search, Settings2, Waypoints, Workflow } from "lucide-react";
import { useTranslation } from "../../lib/i18n";
import { alternateClickModifier } from "../../lib/platform";
import type { MaruAppMode, MaruSettings, RightWorkbenchMode } from "../../lib/settings";
import { recordShellSurfaceRender } from "../../lib/shellSurfaceRenderProbe";
import { WORKSPACES, getWorkspaceForMode, type WorkspaceDescriptor, type WorkspaceId } from "../../lib/workspaceRegistry";
import { useReviewQueueResults } from "../../lib/useReviewQueue";
import "./workspace-host.css";
import "./workspace-widths.css";

const icons = {
  today: CalendarCheck,
  intake: Inbox,
  work: ListTodo,
  documents: FileText,
  official: Workflow,
  knowledge: Waypoints,
  hub: Globe,
};

function canOpenRight(mode: MaruAppMode): mode is RightWorkbenchMode {
  return mode !== "pkm" && mode !== "scratchpad";
}

type ModeNavigationProps = {
  visibleAppMode: MaruAppMode;
  rightWorkbenchMode: MaruAppMode | null;
  diagramEnabled: boolean;
  onOpenPrimary: (mode: Exclude<MaruAppMode, "pkm">) => void;
  onOpenRight: (mode: RightWorkbenchMode) => void;
  onOpenPkm: () => void;
};

type ActivityRailProps = ModeNavigationProps & {
  lastUsedModes: MaruSettings["ui"]["workspaceLastUsedModes"];
  reviewWorkPath?: string | null;
  e2eFlowEnabled: boolean;
  outlineOpen: boolean;
  documentsPaneOpen: boolean;
  settingsWorkPath: string | null;
  onOpenCommandPalette: () => void;
  onToggleOutline: () => void;
  onToggleDocuments: () => void;
  onOpenPreferences: () => void;
};

export const ActivityRail = memo(function ActivityRail({
  visibleAppMode, rightWorkbenchMode, diagramEnabled, lastUsedModes,
  reviewWorkPath, e2eFlowEnabled, outlineOpen, documentsPaneOpen, settingsWorkPath,
  onOpenPrimary, onOpenRight, onOpenPkm, onOpenCommandPalette,
  onToggleOutline, onToggleDocuments, onOpenPreferences,
}: ActivityRailProps) {
  recordShellSurfaceRender("ActivityRail");
  const { t } = useTranslation();
  const review = useReviewQueueResults(reviewWorkPath ?? null);
  const waiting = Object.values(review).reduce((total, result) => total + (result?.status === "ready" ? result.items.length : 0), 0);
  const [rightPicker, setRightPicker] = useState<WorkspaceId | null>(null);
  const activeWorkspace = getWorkspaceForMode(visibleAppMode);
  const rightWorkspace = rightWorkbenchMode && getWorkspaceForMode(rightWorkbenchMode);
  const openRightLabel = (mode: MaruAppMode) => t("workbench.openRight", {
    name: t(`mode.${mode}`), modifier: alternateClickModifier(),
  });

  const renderWorkspace = (workspace: WorkspaceDescriptor) => {
    const Icon = icons[workspace.id];
    const label = t(workspace.labelKey);
    const remembered = lastUsedModes[workspace.id];
    const modes = workspace.modes.filter((mode) => diagramEnabled || mode !== "diagram");
    const preferred = activeWorkspace?.id === workspace.id ? visibleAppMode : remembered;
    const target = preferred && modes.includes(preferred) ? preferred : workspace.defaultMode;
    const rightModes = modes.filter(canOpenRight);
    const directRight = rightModes.length === 1 ? rightModes[0] : null;
    const expanded = rightPicker === workspace.id;
    const rightLabel = directRight ? openRightLabel(directRight) : t("workspace.openRight", { name: label });
    const openMode = (mode: RightWorkbenchMode) => {
      setRightPicker(null);
      onOpenRight(mode);
    };
    return (
      <div key={workspace.id} className={rightWorkspace?.id === workspace.id ? "activity-item secondary-active" : "activity-item"}
        onBlur={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget)) setRightPicker(null);
        }}
        onKeyDown={(event) => {
          if (event.key !== "Escape" || !expanded) return;
          event.currentTarget.querySelector<HTMLButtonElement>("[data-workspace-right]")?.focus();
          setRightPicker(null);
        }}>
        <button type="button" data-workspace-id={workspace.id} aria-label={label} title={label}
          aria-description={workspace.id === "today" && waiting > 0 ? t("reviewQueue.waiting", { count: waiting }) : undefined}
          aria-current={activeWorkspace?.id === workspace.id ? "page" : undefined}
          className={activeWorkspace?.id === workspace.id ? "activity-button active" : "activity-button"}
          onClick={(event) => {
            if (event.altKey && canOpenRight(target)) openMode(target);
            else if (target === "pkm") onOpenPkm();
            else onOpenPrimary(target);
          }}>
          <Icon size={20} strokeWidth={1.9} />
          {workspace.id === "today" && waiting > 0 && <span
            className="workspace-review-count" title={t("reviewQueue.waiting", { count: waiting })}>{waiting}</span>}
        </button>
        {rightModes.length > 0 && <button type="button" className="activity-open-right"
          data-workspace-right={workspace.id} aria-label={rightLabel} title={rightLabel}
          aria-expanded={directRight ? undefined : expanded}
          onClick={() => directRight ? openMode(directRight) : setRightPicker(expanded ? null : workspace.id)}>
          <PanelRightOpen size={11} />
        </button>}
        {expanded && <div className="workspace-right-picker">
          {rightModes.map((mode) => <button type="button" key={mode} aria-label={openRightLabel(mode)}
            onClick={() => openMode(mode)}>{t(`mode.${mode}`)}</button>)}
        </div>}
      </div>
    );
  };

  return (
    <nav className="activity-rail" aria-label={t("activity.label")}>
      <button type="button" className="activity-button" onClick={onOpenCommandPalette}
        title={t("sidebar.commandPalette")} aria-label={t("sidebar.commandPalette")} aria-haspopup="dialog">
        <Search size={19} aria-hidden="true" />
      </button>
      <span className="activity-divider" aria-hidden="true" />
      {WORKSPACES.filter(({ id }) => id !== "hub").map(renderWorkspace)}
      {e2eFlowEnabled && <div className={rightWorkbenchMode === "e2e" ? "activity-item secondary-active" : "activity-item"}>
        <button type="button" data-mode-id="e2e" aria-label={t("mode.e2e")} title={t("mode.e2e")}
          className={visibleAppMode === "e2e" ? "activity-button active" : "activity-button"}
          onClick={(event) => event.altKey ? onOpenRight("e2e") : onOpenPrimary("e2e")}><Route size={20} /></button>
        <button type="button" className="activity-open-right" aria-label={openRightLabel("e2e")}
          title={openRightLabel("e2e")} onClick={() => onOpenRight("e2e")}><PanelRightOpen size={11} /></button>
      </div>}
      {(visibleAppMode === "pkm" || visibleAppMode === "inbox") && <span className="activity-divider" aria-hidden="true" />}
      {visibleAppMode === "pkm" || visibleAppMode === "inbox" ? (
        <button type="button" className={outlineOpen ? "activity-button active" : "activity-button"} onClick={onToggleOutline} title={outlineOpen ? t("layout.hideRightPane") : t("layout.showRightPane")} aria-label={outlineOpen ? t("layout.hideRightPane") : t("layout.showRightPane")}>
          {outlineOpen ? <PanelRightClose size={19} /> : <PanelRightOpen size={19} />}
        </button>
      ) : null}
      {visibleAppMode === "pkm" ? (
        <button type="button" className={documentsPaneOpen ? "activity-button active" : "activity-button"} onClick={onToggleDocuments} title={documentsPaneOpen ? t("layout.hideDocuments") : t("layout.showDocuments")} aria-label={documentsPaneOpen ? t("layout.hideDocuments") : t("layout.showDocuments")}>
          <FileText size={19} />
        </button>
      ) : null}
      <span className="activity-spacer" />
      <span className="activity-divider" aria-hidden="true" />
      {settingsWorkPath ? (
        <button type="button" className="activity-button" onClick={onOpenPreferences} title={t("mode.system")} aria-label={t("mode.system")}>
          <Settings2 size={20} />
        </button>
      ) : null}
      {WORKSPACES.filter(({ id }) => id === "hub").map(renderWorkspace)}
    </nav>
  );
});

export function WorkspaceHost({
  visibleAppMode, rightWorkbenchMode, diagramEnabled, onOpenPrimary, onOpenRight, onOpenPkm, children,
}: ModeNavigationProps & { children: ReactNode }) {
  const { t } = useTranslation();
  const workspace = getWorkspaceForMode(visibleAppMode);
  const modes = workspace?.modes.filter((mode) => diagramEnabled || mode !== "diagram") ?? [];
  const workspaceLabel = workspace ? t(workspace.labelKey) : "";
  // Hide the workspace label when one of its tabs already carries it.
  const showWorkspaceLabel = !modes.some((mode) => t(`mode.${mode}`) === workspaceLabel);
  const select = (mode: MaruAppMode) => mode === "pkm" ? onOpenPkm() : onOpenPrimary(mode);
  const moveFocus = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const last = modes.length - 1;
    const rtl = getComputedStyle(event.currentTarget).direction === "rtl";
    const step = rtl ? -1 : 1;
    const next = { Home: 0, End: last, ArrowLeft: (index - step + modes.length) % modes.length,
      ArrowRight: (index + step + modes.length) % modes.length }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    event.currentTarget.closest("[role=tablist]")?.querySelectorAll<HTMLButtonElement>("[role=tab]")[next]?.focus();
  };

  return (
    <section className="workspace-host">
      {workspace && modes.length > 1 && (
        <div className="workspace-host-tabs" role="tablist" aria-label={workspaceLabel}>
          {showWorkspaceLabel ? <span className="workspace-host-label" aria-hidden="true">{workspaceLabel}</span> : null}
          {modes.map((mode, index) => (
            <button key={mode} type="button" role="tab" data-mode-id={mode} aria-controls="workspace-content"
              aria-selected={mode === visibleAppMode} tabIndex={mode === visibleAppMode ? 0 : -1} data-right-active={mode === rightWorkbenchMode || undefined}
              onKeyDown={(event) => moveFocus(event, index)}
              onClick={(event) => event.altKey && canOpenRight(mode) ? onOpenRight(mode) : select(mode)}>
              {t(`mode.${mode}`)}
            </button>
          ))}
        </div>
      )}
      <div id="workspace-content" className="workspace-content"
        role={modes.length > 1 ? "tabpanel" : undefined}
        aria-label={workspace ? t(`mode.${visibleAppMode}`) : undefined}>{children}</div>
    </section>
  );
}
