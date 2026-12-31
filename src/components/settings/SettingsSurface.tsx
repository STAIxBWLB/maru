// Settings surface — full-screen overlay inside the main window. Owns the
// sidebar nav and hosts the (still legacy-styled) tab bodies from
// SettingsTabBody.tsx until the per-tab rewrite lands.

import { ChevronRight, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  closeSettings,
  setSettingsTab,
  useSettingsOverlay,
} from "../../lib/appOverlayStore";
import { useTranslation } from "../../lib/i18n";
import type { MaruSettings } from "../../lib/settings";
import type { InboxRuntimeConfig } from "../../lib/types";
import { SettingsTabBody } from "./SettingsTabBody";
import type { ApprovalInput } from "../../approval/ApprovalDialog";
import { SettingsNavSidebar } from "./SettingsNavSidebar";
import { SETTINGS_NAV, resolveSettingsTabId } from "./settingsNav";
import "./settings.css";

interface SettingsSurfaceProps {
  workPath: string | null;
  settings: MaruSettings;
  onSettingsChange: (settings: MaruSettings) => void;
  onInboxRuntimeConfigChange?: (config: InboxRuntimeConfig) => void;
  onConfirmApproval: (input: ApprovalInput) => Promise<string | null>;
}

export default function SettingsSurface({
  workPath,
  settings,
  onSettingsChange,
  onInboxRuntimeConfigChange,
  onConfirmApproval,
}: SettingsSurfaceProps) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  // Open state + active tab live in the app overlay store (step 9); the
  // overlay is only mounted while open, so `tab` is always readable here.
  const settingsOverlay = useSettingsOverlay();
  const tab = settingsOverlay?.tab ?? null;
  const activeTab = resolveSettingsTabId(tab);
  const entry = SETTINGS_NAV.find((item) => item.id === activeTab)!;
  const group = t(`system.group.${entry.group}`);
  const title = t(entry.labelKey);
  const overlayRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const opener = document.activeElement;
    const overlay = overlayRef.current;
    const frame = requestAnimationFrame(() => {
      searchInputRef.current?.focus({ preventScroll: true });
    });
    return () => {
      cancelAnimationFrame(frame);
      if (opener instanceof HTMLElement && opener.isConnected && overlay?.contains(document.activeElement)) {
        opener.focus({ preventScroll: true });
      }
    };
  }, []);

  // Cmd/Ctrl+F stays in Settings wherever the focus is: the app-wide shortcut would
  // open the find bar of the document behind, and that bar takes the focus.
  useEffect(() => {
    const onFindKey = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "f") return;
      event.preventDefault();
      event.stopPropagation();
      // Only a dialog drawn above Settings keeps its focus; the command palette, for one, is below.
      const dialog = (event.target as Element).closest?.('[role="dialog"], [role="alertdialog"]');
      if (dialog && dialog !== overlayRef.current) {
        const box = dialog.getBoundingClientRect();
        const top = document.elementFromPoint?.(box.x + box.width / 2, box.y + box.height / 2);
        if (top && dialog.contains(top)) return;
      }
      searchInputRef.current?.focus();
    };
    document.addEventListener("keydown", onFindKey, true);
    return () => document.removeEventListener("keydown", onFindKey, true);
  }, []);

  return (
    <div
      ref={overlayRef}
      className="settings-overlay"
      role="dialog"
      aria-modal="true"
      aria-label={t("system.title")}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          closeSettings();
        }
      }}
    >
      <SettingsNavSidebar
        activeTab={activeTab}
        onTabChange={setSettingsTab}
        query={query}
        onQueryChange={setQuery}
        searchInputRef={searchInputRef}
        onClose={closeSettings}
      />
      <div className="settings-content" role="tabpanel" aria-label={title}>
        <header className="settings-toolbar" data-tauri-drag-region>
          <div className="settings-breadcrumb">
            <span>{t("mode.system")}</span>
            {group !== title && (
              <>
                <ChevronRight size={14} aria-hidden="true" />
                <span>{group}</span>
              </>
            )}
            <ChevronRight size={14} aria-hidden="true" />
            <strong>{title}</strong>
          </div>
          <button type="button" className="icon-button settings-close" onClick={closeSettings}
            title={t("app.close")} aria-label={t("app.close")}>
            <X size={17} aria-hidden="true" />
          </button>
        </header>
        <SettingsTabBody
          workPath={workPath}
          settings={settings}
          onSettingsChange={onSettingsChange}
          onInboxRuntimeConfigChange={onInboxRuntimeConfigChange}
          onConfirmApproval={onConfirmApproval}
          tab={activeTab}
          intakeSection={settingsOverlay?.intakeSection}
          onTabChange={setSettingsTab}
        />
      </div>
    </div>
  );
}
