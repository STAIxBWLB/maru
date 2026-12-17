import type {
  ActionInput, GraphNoteTarget, Host, SnapshotInput, SnapshotReply, Theme,
} from "@staix/vault-mem-ui/graph-client";
import { vaultGraphRead } from "../api";
import { vmemGraphLink, vmemGraphSnapshot, type GraphPage } from "./ipc";
import type { GraphSource } from "../settings";
import type { VaultEntry } from "../types";
import { buildVaultGraph, enrichGraph, knowledgeRootFor } from "./model";
import { projectGraph } from "./snapshot";

const RELATIONS = new Set(["supports", "contradicts", "extends", "applies-to", "context-for"]);
const expired = { error: "Graph changed. Restart from the first page." };

export type GraphNote = GraphNoteTarget & { label: string };
export interface GraphStatus {
  mode: "workspace" | "fallback" | "vault";
  /** Identifies the displayed graph, stable across identical refreshes. */
  graphVersion: number;
  notes: GraphNote[];
  overlayFailed?: boolean;
}

export interface MaruGraphHostOptions {
  mount: HTMLElement;
  workspacePath: string;
  source: GraphSource;
  entries: VaultEntry[];
  theme: Theme;
  onGraphChanged(workspacePath: string): void;
  onStatus(status: GraphStatus): void;
}

export interface MaruGraphHost extends Host {
  updateEntries(entries: VaultEntry[]): void;
  updateTheme(theme: Theme): void;
  refresh(): void;
}

function semanticRequest(value: unknown) {
  if (!value || typeof value !== "object") return null;
  const { k, minScore } = value as Record<string, unknown>;
  if (typeof k !== "number" || !Number.isInteger(k) || k < 1 || k > 20 ||
      typeof minScore !== "number" || !(minScore >= 0 && minScore <= 1)) return null;
  return { semanticK: k, minScore };
}

/** One host per resolved root and source. The client can supply a page token,
 * never a filesystem root. The IPC worker owns preview, fingerprint and write. */
export function createMaruGraphHost(options: MaruGraphHostOptions): MaruGraphHost {
  const { workspacePath: root, source, mount, onStatus, onGraphChanged } = options;
  let { entries, theme } = options;
  let publish: ((reply: SnapshotReply) => void) | undefined;
  let notifyTheme: ((theme: Theme) => void) | undefined;
  let generation = 0;
  let displayed: GraphStatus | undefined;
  let identity: string | undefined;
  let projection: ReturnType<typeof projectGraph> | undefined;
  let vault: string | undefined;
  let revision: string | undefined;
  let notes: GraphNote[] = [];
  let writable = false;
  let paths = new Set<string>();

  // A new read invalidates old page cursors, but should not replay focus
  // unless the graph itself changed. Publish only on the final page.
  function complete(key: string, status: Omit<GraphStatus, "graphVersion">) {
    if (!displayed || key !== identity) {
      identity = key;
      displayed = { ...status, graphVersion: generation };
    } else if (displayed.overlayFailed !== status.overlayFailed) {
      displayed = { ...displayed, overlayFailed: status.overlayFailed };
    }
    onStatus(displayed);
  }

  async function local(current: number) {
    let overlayFailed = false;
    const overlay = await vaultGraphRead(root, source).catch(() => { overlayFailed = true; return null; });
    if (current !== generation) return expired;
    const live = buildVaultGraph(entries, undefined, knowledgeRootFor(source));
    const model = overlay ? enrichGraph(live, overlay) : live;
    const project = projectGraph(model, source, `local-${current}`);
    projection = token => {
      const page = project(token);
      if (page?.next === null) {
        // Release the full scanner model once only the projected pages are needed.
        projection = project;
        // Scanner projections have no content revision. Exclude the scan
        // timestamp and the per-read cursor, but include edges and communities.
        complete(JSON.stringify([model.nodes, model.edges]), {
          mode: source === "workspace" ? "workspace" : "fallback", overlayFailed,
          notes: model.nodes.map(node => ({ id: node.id, path: node.relPath ?? "", label: node.label })),
        });
      }
      return page;
    };
    return { ...projection(), capabilities: { actions: [] } };
  }

  async function snapshot(input: SnapshotInput): Promise<SnapshotReply> {
    if (input.panel !== "graph" || input.similar !== undefined) {
      return { error: "Only graph snapshots are available here. Open vmem to search similar notes." };
    }
    const page = input.page;
    if (page !== undefined && (typeof page !== "string" || !page)) return expired;
    const semantic = semanticRequest(input.semantic);
    if (input.semantic !== undefined && (!semantic || source !== "vault" || !writable)) {
      return { error: "Semantic layout requires a live vault. Reload the graph and retry." };
    }
    const first = !page && !semantic;
    if (first) {
      ++generation;
      projection = undefined;
      writable = false;
      notes = [];
    }
    const current = generation;
    if (source === "workspace" && first) return local(current);
    if (projection && page) {
      const projected = projection(page);
      return projected ? { ...projected, capabilities: { actions: [] } } : expired;
    }
    if (source !== "vault" || (!first && input.vault !== undefined && input.vault !== vault)) return expired;
    let reply: GraphPage;
    try {
      reply = await vmemGraphSnapshot(root, { ...(page ? { page } : {}), ...semantic });
    } catch {
      // Never splice a scanner page into a provider revision.
      if (first && current === generation) return local(current);
      return expired;
    }
    if (current !== generation) return expired;
    if (reply?.schema !== 1 || !reply.revision || !reply.vault || (first && reply.kind !== "nodes")) {
      return first ? local(current) : expired;
    }
    if (first) {
      vault = reply.vault;
      revision = reply.revision;
    }
    if (reply.vault !== vault || reply.revision !== revision) return expired;
    if (semantic) return reply.kind === "semantic" ? { ...reply } : expired;
    if (reply.kind === "semantic") return expired;
    if (reply.kind === "nodes") {
      const c = reply.columns;
      if (!c || !("id" in c) || reply.offset !== notes.length ||
          ![c.id, c.label, c.placeholder, c.source_file].every(column =>
            Array.isArray(column) && column.length === reply.count)) return expired;
      for (const [i, id] of c.id.entries()) {
        notes.push({ id, label: c.label[i], path: c.placeholder[i] ? "" : c.source_file[i] ?? "", vault });
      }
    }
    if (reply.next === null && notes.length === reply.totals?.nodes) {
      paths = new Set(notes.map(n => n.path).filter(Boolean));
      writable = true;
      complete(JSON.stringify([reply.vault, reply.revision]), { mode: "vault", notes });
    }
    return { ...reply, capabilities: { actions: ["link"] } };
  }

  async function action(input: ActionInput) {
    const { action, from, to, relation, bidirectional, confirmed, fingerprint } = input;
    if (source !== "vault" || !writable || (input.vault !== undefined && input.vault !== vault)) {
      return { ok: false, error: "Graph is read-only. Load a registered vault with vmem to link notes." };
    }
    if (action !== "link" || typeof from !== "string" || !paths.has(from) ||
        typeof to !== "string" || !paths.has(to) || typeof relation !== "string" ||
        !RELATIONS.has(relation) || typeof bidirectional !== "boolean") {
      return { ok: false, error: "Choose two vault notes and a supported link relation." };
    }
    const result = await vmemGraphLink(root, {
      action, from, to, relation, bidirectional,
      ...(confirmed === true ? { confirmed, fingerprint } : {}),
    });
    if (result.needsConfirm) {
      return {
        ...result, preview: [`${from} ${bidirectional ? "↔" : "→"} ${to} (${relation})`],
        ...(result.stale ? { warnings: ["The preview changed. Review the new changes before confirming."] } : {}),
      };
    }
    if (result.ok && result.applied) onGraphChanged(root);
    return result;
  }

  function refresh() {
    const listener = publish;
    if (!listener) return;
    const pending = snapshot({ panel: "graph" });
    const current = generation;
    void pending.then((reply) => {
      if (generation === current && publish === listener) listener(reply);
    }).catch(() => {
      if (generation === current && publish === listener) listener({ error: "Graph refresh failed. Reload the workspace." });
    });
  }
  return {
    mount, theme: () => theme, confirm: "client", snapshot, action, refresh,
    subscribe(listener) {
      publish = listener;
      return () => { publish = undefined; ++generation; writable = false; };
    },
    onTheme(listener) {
      notifyTheme = listener;
      return () => { notifyTheme = undefined; };
    },
    updateEntries(next) {
      if (entries === next) return;
      entries = next;
      refresh();
    },
    updateTheme(next) {
      theme = next;
      notifyTheme?.(next);
    },
  };
}
