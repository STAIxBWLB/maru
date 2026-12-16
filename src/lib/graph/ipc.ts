import { invoke } from "@tauri-apps/api/core";
import { isTauri } from "../api";
import { invokeE2EOverride } from "../e2eInvoke";

export interface GraphSnapshotRequest {
  page?: string;
  semanticK?: number;
  minScore?: number;
}

export interface GraphLinkRequest {
  action: "link";
  from: string;
  to: string;
  relation: string;
  bidirectional: boolean;
  confirmed?: boolean;
  fingerprint?: string;
}

export type GraphLinkResult = import("@staix/vault-mem-ui/graph-client").ActionResult & { stale?: boolean };
export type GraphPage = import("@staix/vault-mem-ui/graph-client").GraphSnapshotPage
  | import("@staix/vault-mem-ui/graph-client").SemanticGraphPage;

export async function vmemGraphSnapshot(vault: string, request: GraphSnapshotRequest): Promise<GraphPage> {
  const args = { request: { ...request, vault } };
  if (isTauri()) return invoke<GraphPage>("vmem_graph_snapshot", args);
  const mock = await invokeE2EOverride<GraphPage>("vmem_graph_snapshot", args);
  if (mock) return mock;
  throw new Error("The vmem graph worker requires the desktop app.");
}

export async function vmemGraphLink(vault: string, request: GraphLinkRequest): Promise<GraphLinkResult> {
  const args = { request: { ...request, vault } };
  if (isTauri()) return invoke<GraphLinkResult>("vmem_graph_link", args);
  const mock = await invokeE2EOverride<GraphLinkResult>("vmem_graph_link", args);
  if (mock) return mock;
  throw new Error("To link vault notes, open Graph in the desktop app.");
}
