import { ProjectsPane } from "../../components/catalog/ProjectsPane";
import { useCatalogModeSlice } from "../documentOpsModeStore";
import type { ModeAdapterProps } from "../modeRegistry";
import { useTasksModeSlice } from "../planningModeStore";
import { useWorkspaceEntries } from "../workspaceStore";

/** Projects keeps the Catalog mode ID and uses the existing workspace indexes. */
export function CatalogModeAdapter(_props: ModeAdapterProps) {
  const { host } = useCatalogModeSlice();
  const entries = useWorkspaceEntries(host?.workspaceRoot ?? null);
  const taskRoot = useTasksModeSlice().host?.effectiveSettings.root;
  return host ? <ProjectsPane {...host} entries={entries} taskRoot={taskRoot} /> : null;
}
