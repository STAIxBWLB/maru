import { useEffect, useState } from "react";
import { CatalogPane } from "../../components/catalog/CatalogPane";
import { ProjectsPane } from "../../components/catalog/ProjectsPane";
import type { CatalogAttentionKind } from "../catalog";
import { documentOpsModeController, useCatalogModeSlice } from "../documentOpsModeStore";
import type { ModeAdapterProps } from "../modeRegistry";
import { useTasksModeSlice } from "../planningModeStore";
import { useWorkspaceEntries } from "../workspaceStore";

/** Catalog normally opens Projects. Today can target a filtered signal list. */
export function CatalogModeAdapter(_props: ModeAdapterProps) {
  const { host, attentionRequest } = useCatalogModeSlice();
  const workspaceRoot = host?.workspaceRoot ?? null;
  const entries = useWorkspaceEntries(workspaceRoot);
  const taskRoot = useTasksModeSlice().host?.effectiveSettings.root;
  const [selected, setSelected] = useState<{ workPath: string; kind: CatalogAttentionKind } | null>(null);
  const request = attentionRequest?.workPath === workspaceRoot ? attentionRequest : null;
  const kind = request?.kind ?? (selected?.workPath === workspaceRoot ? selected.kind : null);

  useEffect(() => {
    if (!request) return;
    setSelected(request);
    documentOpsModeController.consumeCatalogAttention(request);
  }, [request]);

  if (!host) return null;
  if (kind) {
    return <CatalogPane key={kind} workspaceRoot={workspaceRoot} signal={kind} onOpenProjects={() => setSelected(null)} />;
  }
  return <ProjectsPane {...host} entries={entries} taskRoot={taskRoot} />;
}
