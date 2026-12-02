import { useCallback, useEffect, useState } from "react";

import { DraftsPane } from "../../components/drafts/DraftsPane";
import { GapPane } from "../../components/gap/GapPane";
import { useAgentRegistrySlice } from "../agentRuntimeModeStore";
import { knowledgeModeController, useDraftsModeSlice, useGapModeSlice } from "../knowledgeModeStore";
import { useReviewTarget } from "../reviewNavigation";
import type { ModeAdapterProps } from "../modeRegistry";
import { useShellAiSlice, useShellLayoutSlice } from "../shellSettingsStore";
import { useWorkspaceEntries, useWorkspaceRegistry } from "../workspaceStore";

/** Dedicated lazy Drafts surface composed from canonical workspace, agent, and visual owners. */
export function DraftsModeAdapter({ commands }: ModeAdapterProps) {
  const workspaceRegistry = useWorkspaceRegistry();
  const review = useReviewTarget(undefined, "drafts");
  const [reviewWorkPath, setReviewWorkPath] = useState<string | null>(null);
  useEffect(() => {
    if (review) setReviewWorkPath(review.workPath);
  }, [review]);
  const workPath = review?.workPath ?? reviewWorkPath ??
    workspaceRegistry.activeByVisibility.private ??
    workspaceRegistry.workspaces.find((workspace) => workspace.visibility === "private")?.path ??
    workspaceRegistry.activeByVisibility.public ??
    workspaceRegistry.workspaces[0]?.path ??
    null;
  const entries = useWorkspaceEntries(workPath);
  const agents = useAgentRegistrySlice();
  const ai = useShellAiSlice();
  const { layout } = useShellLayoutSlice();
  const slice = useDraftsModeSlice();
  const gapSlice = useGapModeSlice();
  // DraftsPane resets its selection when this callback changes because a
  // graph-focus change is a new workspace context. Keep the adapter bridge
  // stable across its own store publications so opening an item cannot reset
  // the detail editor before its save action runs.
  const exitReferenceFocus = useCallback(() => {
    knowledgeModeController.clearGraphReference("drafts");
  }, []);
  const exitGapReferenceFocus = useCallback(() => {
    knowledgeModeController.clearGraphReference("gap");
  }, []);
  const openGapAnalysis = useCallback((draftId: string) => {
    knowledgeModeController.requestGapDraft(draftId);
    commands.onDraftsTabChange?.("gap");
  }, [commands]);

  useEffect(() => {
    knowledgeModeController.setDraftsWorkspace(workPath);
  }, [workPath]);

  useEffect(() => {
    knowledgeModeController.setGapWorkspace(workPath);
  }, [workPath]);

  const consumeInitialDraft = useCallback(() => {
    knowledgeModeController.consumeGapDraft(gapSlice.initialDraftRequest);
  }, [gapSlice.initialDraftRequest]);

  if (slice.workspacePath !== null && slice.workspacePath !== workPath) return null;
  if (commands.draftsTab === "gap" && gapSlice.workspacePath !== null && gapSlice.workspacePath !== workPath) return null;
  return (
    <DraftsPane
      workPath={workPath}
      entries={entries}
      skills={[...agents.skills]}
      defaultRuntime={ai.defaultRuntime}
      agents={[...agents.agents]}
      ai={ai}
      taskIngestMinImportance={ai.taskIngestMinImportance}
      onTaskIngestMinImportanceChange={(taskIngestMinImportance) => commands.updateSettings?.((current) => ({
        ...current,
        ai: { ...current.ai, taskIngestMinImportance },
      }))}
      onConfirmApproval={(input) => commands.confirmApproval?.(input) ?? Promise.resolve(null)}
      onOpenOfficeAi={() => commands.openOfficeAi?.()}
      activeTab={commands.draftsTab ?? "ideas"}
      onTabChange={(tab) => commands.onDraftsTabChange?.(tab)}
      onOpenGapAnalysis={openGapAnalysis}
      gapPane={
        <GapPane
          workPath={workPath}
          entries={entries}
          initialDraftId={gapSlice.initialDraftId}
          initialDraftRequest={gapSlice.initialDraftRequest}
          onConsumeInitialDraftId={consumeInitialDraft}
          onOpenInGraph={(request) => {
            if (knowledgeModeController.openGraphReference("gap", request, workPath)) {
              commands.openGraphPanel?.();
            }
          }}
          onExitReferenceFocus={exitGapReferenceFocus}
        />
      }
      onOpenInGraph={(request) => {
        if (knowledgeModeController.openGraphReference("drafts", request, workPath)) {
          commands.openGraphPanel?.();
        }
      }}
      onExitReferenceFocus={exitReferenceFocus}
      layout={{ draftsListWidth: layout.draftsListWidth }}
      onLayoutChange={(patch) => commands.updateSettings?.((current) => ({
        ...current,
        ui: { ...current.ui, layout: { ...current.ui.layout, ...patch } },
      }))}
    />
  );
}
