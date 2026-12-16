// Type-only subset of @staix/vault-mem 0.14.0, src/ui/panel-types.ts (MIT).
// Its ui-plugin barrel imports the Bun server. Keep the browser type graph
// isolated and check these declarations against the installed dependency.
export interface GraphNodeColumns {
  id: string[]; label: string[]; type: (string | null)[]; domain: (string | null)[];
  source_file: (string | null)[]; community: (number | null)[]; degree: number[];
  updated: (string | null)[]; date: (string | null)[]; placeholder: boolean[];
  description: (string | null)[]; confidence: (string | null)[]; topics: (string | null)[];
}
export interface GraphEdgeColumns {
  source: number[]; target: number[]; relations: string[]; relation: number[];
  field: (string | null)[]; rel: (string | null)[];
  confidence_tag: string | string[]; confidence: number | number[];
}
export interface GraphSnapshotPage {
  schema: 1; vault: string; revision: string;
  graph: { directed: boolean; multigraph: boolean; partitioner: string; resolution: number; modularity: number; iterations: number; max_iterations: number };
  totals: { nodes: number; edges: number; placeholders: number; placeholdersOmitted: number };
  kind: "nodes" | "edges"; offset: number; count: number;
  columns: GraphNodeColumns | GraphEdgeColumns; next: string | null;
  enrichment?: { model: string | null; embedded: number; total: number };
}
export interface SemanticGraphPage {
  schema: 1; vault: string; revision: string; kind: "semantic"; offset: number; count: number;
  semantic: { source: number[]; target: number[]; score: number[] }; next: string | null;
}
/** The provider attaches a numeric cursor for console conditional polling. */
export type GraphPanelPage = GraphSnapshotPage & { cursor: number };
