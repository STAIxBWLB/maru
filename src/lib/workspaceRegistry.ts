import type { MaruAppMode } from "./settings";

export type WorkspaceId = "today" | "intake" | "work" | "documents" | "official" | "knowledge" | "hub";

export interface WorkspaceDescriptor {
  readonly id: WorkspaceId;
  readonly labelKey: `workspace.${WorkspaceId}`;
  readonly modes: readonly [MaruAppMode, ...MaruAppMode[]];
  readonly defaultMode: MaruAppMode;
}

function workspace(
  id: WorkspaceId,
  modes: WorkspaceDescriptor["modes"],
): WorkspaceDescriptor {
  return { id, labelKey: `workspace.${id}`, modes, defaultMode: modes[0] };
}

export const WORKSPACES: readonly WorkspaceDescriptor[] = [
  workspace("today", ["review", "today", "dashboard"]),
  workspace("intake", ["inbox", "meetings", "comms"]),
  workspace("work", ["tasks", "catalog"]),
  workspace("documents", ["pkm", "files", "scratchpad", "drafts"]),
  workspace("official", ["studio"]),
  workspace("knowledge", ["graph", "diagram"]),
  workspace("hub", ["sites"]),
];

export function getWorkspaceForMode(mode: MaruAppMode): WorkspaceDescriptor | null {
  return WORKSPACES.find((entry) => entry.modes.includes(mode)) ?? null;
}

export function getWorkspaceModes(id: WorkspaceId): readonly MaruAppMode[] {
  return WORKSPACES.find((entry) => entry.id === id)?.modes ?? [];
}
