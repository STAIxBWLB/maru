import { useEffect, type MutableRefObject } from "react";

import type { MaruAppMode, MaruSettings } from "./settings";
import { getWorkspaceForMode } from "./workspaceRegistry";

/** Settings patch shared by setPersistedAppMode and the pick re-application. */
export function withActiveAppMode(
  settings: MaruSettings,
  activeAppMode: MaruAppMode,
): MaruSettings {
  const workspaceLastUsedModes = { ...settings.ui.workspaceLastUsedModes };
  const previousMode = settings.ui.activeAppMode;
  const previousWorkspace = getWorkspaceForMode(previousMode);
  // Capture a previously saved start mode when leaving it for the first time.
  if (previousWorkspace) workspaceLastUsedModes[previousWorkspace.id] ??= previousMode;
  const workspace = getWorkspaceForMode(activeAppMode);
  if (workspace) workspaceLastUsedModes[workspace.id] = activeAppMode;
  return {
    ...settings,
    ui: {
      ...settings.ui,
      activeAppMode,
      workspaceLastUsedModes,
      explorerPaneMode:
        activeAppMode === "files"
          ? "files"
          : activeAppMode === "pkm"
            ? "documents"
            : settings.ui.explorerPaneMode,
    },
  };
}

/**
 * The pick is re-applied while it is missing from the in-memory settings
 * (hydration or a save echo reverted them) or while a save is possible — a
 * pick made before the settings were writable never reached disk (#387).
 */
export function shouldReapplyAppModePick(input: {
  picked: MaruAppMode | null;
  settingsWorkPath: string | null;
  settingsWritable: boolean;
  storedAppMode: MaruAppMode;
}): boolean {
  if (input.picked === null || !input.settingsWorkPath) return false;
  return input.settingsWritable || input.storedAppMode !== input.picked;
}

interface AppModePickLifecycleOptions {
  settingsWorkPath: string | null;
  settingsWritable: boolean;
  storedAppMode: MaruAppMode;
  pendingSettingsRevision?: number;
  userPickRef: MutableRefObject<MaruAppMode | null>;
  updateSettings(updater: (current: MaruSettings) => MaruSettings): void;
}

/**
 * Owns the boot-time app-mode pick lifecycle (#387): a mode picked before the
 * workspace settings became writable is memory-only, so it is re-applied into
 * the settings (and persisted) once saves are possible, and restored whenever
 * hydration or a save echo reverts the in-memory settings while the pick is
 * still pending. `ui.activeAppMode` is in GLOBAL_SETTINGS_PATHS, so the pick
 * is not tied to one settings path: it is kept across settings-path changes
 * (boot's fallback → preferred path, workspace switches) and only lifts when
 * the persisted settings echo the pick back and applyStoredAppMode clears the
 * ref. Declared as one hook so MainApp stays under the D-13 hook ceiling.
 */
export function useAppModePickLifecycle({
  settingsWorkPath,
  settingsWritable,
  storedAppMode,
  pendingSettingsRevision = 0,
  userPickRef,
  updateSettings,
}: AppModePickLifecycleOptions): void {
  useEffect(() => {
    const picked = userPickRef.current;
    // Layout and mode are global. A choice made before writes were possible
    // must reach the saver once a workspace becomes writable, even if its
    // effective UI value was retained and therefore no longer differs.
    if (pendingSettingsRevision && settingsWritable && settingsWorkPath) {
      updateSettings((current) => picked === null ? current : withActiveAppMode(current, picked));
      return;
    }
    if (picked === null) return;
    if (!shouldReapplyAppModePick({ picked, settingsWorkPath, settingsWritable, storedAppMode })) {
      return;
    }
    updateSettings((current) => withActiveAppMode(current, picked));
  }, [settingsWorkPath, settingsWritable, storedAppMode, pendingSettingsRevision, updateSettings, userPickRef]);
}
