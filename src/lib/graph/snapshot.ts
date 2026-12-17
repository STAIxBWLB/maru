import type { GraphSnapshotPage } from "@staix/vault-mem-ui/graph-client";
import type { GraphModel } from "./model";

// The shared client consumes a node stream followed by edges indexed into
// the complete node stream. A continuation belongs to exactly one projection.
const PAGE_SIZE = 512;

export function projectGraph(model: GraphModel, vault: string, revision: string) {
  const { nodes, edges } = model;
  const indices = new Map(nodes.map((node, i) => [node.id, i]));
  const totals = {
    nodes: nodes.length,
    edges: edges.length,
    placeholders: nodes.filter(node => node.relPath === null).length,
    placeholdersOmitted: 0,
  };
  const graph = {
    directed: true, multigraph: true, partitioner: model.enriched ? "report" : "none",
    resolution: 0, modularity: 0, iterations: 0, max_iterations: 0,
  };
  const pages = new Map<string, GraphSnapshotPage>();
  const token = (kind: string, offset: number) => `${revision}:${kind}:${offset}`;
  const first = token("nodes", 0);
  for (let offset = 0; offset < Math.max(nodes.length, 1); offset += PAGE_SIZE) {
    const rows = nodes.slice(offset, offset + PAGE_SIZE);
    const end = offset + rows.length;
    pages.set(token("nodes", offset), {
      schema: 1, vault, revision, graph, totals, kind: "nodes", offset, count: rows.length,
      next: end < nodes.length ? token("nodes", end) : edges.length ? token("edges", 0) : null,
      columns: {
        id: rows.map(n => n.id), label: rows.map(n => n.label),
        type: rows.map(n => n.type), domain: rows.map(n => n.domain),
        source_file: rows.map(n => n.relPath), community: rows.map(n => n.community),
        degree: rows.map(n => n.degree), updated: rows.map(n => n.updatedAt),
        date: rows.map(n => n.date), placeholder: rows.map(n => n.relPath === null),
        description: rows.map(() => null), confidence: rows.map(() => null), topics: rows.map(() => null),
      },
    });
  }
  for (let offset = 0; offset < edges.length; offset += PAGE_SIZE) {
    const rows = edges.slice(offset, offset + PAGE_SIZE);
    const end = offset + rows.length;
    const kinds = rows.map(e => e.relation === "superseded_by" ? "supersedes" : e.relation);
    const relations = [...new Set(kinds)];
    const relationIndex = new Map(relations.map((kind, i) => [kind, i]));
    pages.set(token("edges", offset), {
      schema: 1, vault, revision, graph, totals, kind: "edges", offset, count: rows.length,
      next: end < edges.length ? token("edges", end) : null,
      columns: {
        source: rows.map(e => indices.get(e.source)!), target: rows.map(e => indices.get(e.target)!),
        relations, relation: kinds.map(kind => relationIndex.get(kind)!),
        field: rows.map(e => e.fromFrontmatter ? e.relation : null),
        rel: rows.map(() => null), confidence_tag: "EXTRACTED", confidence: 1,
      },
    });
  }
  return (page = first) => pages.get(page);
}
