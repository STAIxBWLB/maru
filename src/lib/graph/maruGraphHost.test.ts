import { beforeEach, describe, expect, it, vi } from "vitest";
import { vaultGraphRead } from "../api";
import { vmemGraphLink, vmemGraphSnapshot, type GraphPage } from "./ipc";
import { generateGraphEntries } from "./fixtures";
import { createMaruGraphHost, type GraphStatus } from "./maruGraphHost";
import { buildVaultGraph } from "./model";
import { projectGraph } from "./snapshot";

vi.mock("../api", () => ({ vaultGraphRead: vi.fn() }));
vi.mock("./ipc", () => ({ vmemGraphLink: vi.fn(), vmemGraphSnapshot: vi.fn() }));

const entries = generateGraphEntries(3, 6);
const pages = projectGraph(buildVaultGraph(entries), "registered", "r1");
const first = pages()!;
const edges = pages(first.next!)!;
const link = { action: "link", from: entries[0].relPath, to: entries[1].relPath, relation: "supports", bidirectional: false };
const read = { panel: "graph" };
const onGraphChanged = vi.fn();
const onStatus = vi.fn<(status: GraphStatus) => void>();

function setup(source: "vault" | "workspace" = "vault") {
  return createMaruGraphHost({
    source, mount: {} as HTMLElement, workspacePath: "/root", entries,
    theme: { mode: "light" }, onGraphChanged, onStatus,
  });
}
async function loadVault() {
  vi.mocked(vmemGraphSnapshot).mockResolvedValueOnce(first).mockResolvedValueOnce(edges);
  const host = setup();
  expect(await host.snapshot(read)).toMatchObject({ capabilities: { actions: ["link"] } });
  await host.snapshot({ ...read, page: first.next, vault: first.vault });
  return host;
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(vaultGraphRead).mockResolvedValue(null);
});

describe("Maru graph host", () => {
  it("changes the focus version only after completing a different vault revision", async () => {
    const host = await loadVault();
    const before = onStatus.mock.lastCall![0].graphVersion;
    expect(before).toBeDefined();
    const readRevision = async (revision: string) => {
      vi.mocked(vmemGraphSnapshot).mockResolvedValueOnce({ ...first, revision })
        .mockResolvedValueOnce({ ...edges, revision });
      onStatus.mockClear();
      await host.snapshot(read);
      expect(onStatus).not.toHaveBeenCalled();
      await host.snapshot({ ...read, page: first.next });
      return onStatus.mock.lastCall![0].graphVersion;
    };
    expect(await readRevision("r1")).toBe(before);
    const changed = await readRevision("r2");
    expect(changed).not.toBe(before);
    expect(await readRevision("r2")).toBe(changed);
  });

  it("keeps local focus across cursor changes and re-arms it after an overlay change", async () => {
    const host = setup("workspace");
    const load = async () => {
      onStatus.mockClear();
      const nodes = await host.snapshot(read);
      expect(onStatus).not.toHaveBeenCalled();
      await host.snapshot({ ...read, page: nodes.next });
      return onStatus.mock.lastCall![0];
    };
    const before = await load();
    expect(await load()).toBe(before);
    vi.mocked(vaultGraphRead).mockResolvedValueOnce({ nodes: [{ id: "note-0", community: 0 }], edges: [] });
    const changed = await load();
    expect(changed.notes).toEqual(before.notes);
    expect(changed.graphVersion).not.toBe(before.graphVersion);
    // Returning to the first graph is another rebuild, not a duplicate.
    expect((await load()).graphVersion).toBeGreaterThan(changed.graphVersion);
  });

  it("reads opaque pages and semantic options against the resolved root", async () => {
    const host = await loadVault();
    expect(onStatus.mock.lastCall?.[0].notes).toHaveLength(first.totals.nodes);
    expect(vmemGraphSnapshot).toHaveBeenNthCalledWith(2, "/root", { page: first.next });
    const semantic: GraphPage = { schema: 1, revision: "r1", vault: first.vault, kind: "semantic",
      count: 0, offset: 0, next: null, semantic: { source: [], target: [], score: [] } };
    vi.mocked(vmemGraphSnapshot).mockResolvedValue(semantic);
    expect(await host.snapshot({ ...read, page: "opaque", semantic: { k: 8, minScore: 0.75 } })).toEqual(semantic);
    expect(vmemGraphSnapshot).toHaveBeenLastCalledWith("/root", { page: "opaque", semanticK: 8, minScore: 0.75 });
    for (const k of [0, 21, 1.5]) {
      expect(await host.snapshot({ ...read, semantic: { k, minScore: 0 } })).toHaveProperty("error");
    }
    expect(vmemGraphSnapshot).toHaveBeenCalledTimes(3);
  });

  it("confirms only a link, passes fresh previews through, and refreshes only after a write", async () => {
    const host = await loadVault();
    expect(host.confirm).toBe("client");
    for (const invalid of [{ action: "delete" }, { vault: "/other" }, { from: "../no" }, { relation: "related" }, { relation: "supersedes" }]) {
      expect(await host.action({ ...link, ...invalid })).toMatchObject({ ok: false });
    }
    expect(vmemGraphLink).not.toHaveBeenCalled();
    const preview = { ok: true, needsConfirm: true, fingerprint: "p1", changes: [{ op: "link", target: link.to }] };
    vi.mocked(vmemGraphLink).mockResolvedValueOnce(preview)
      .mockResolvedValueOnce({ ...preview, fingerprint: "p2", stale: true })
      .mockResolvedValueOnce({ ok: true, applied: true });
    expect(await host.action(link)).toMatchObject({ ...preview, preview: [expect.stringContaining("supports")] });
    expect(vmemGraphLink).toHaveBeenCalledWith("/root", link);
    expect(await host.action({ ...link, confirmed: true, fingerprint: "p1" }))
      .toMatchObject({ needsConfirm: true, fingerprint: "p2", warnings: [expect.any(String)] });
    expect(onGraphChanged).not.toHaveBeenCalled();
    await host.action({ ...link, confirmed: true, fingerprint: "p2" });
    expect(vmemGraphLink).toHaveBeenLastCalledWith("/root", { ...link, confirmed: true, fingerprint: "p2" });
    expect(onGraphChanged).toHaveBeenCalledExactlyOnceWith("/root");
  });

  it.each(["workspace", "vault"] as const)("projects %s with links and report communities but no write capability", async source => {
    vi.mocked(vmemGraphSnapshot).mockRejectedValue(new Error("missing"));
    vi.mocked(vaultGraphRead).mockResolvedValue({ nodes: [{ id: "note-0", community: 42 }], edges: [] });
    const host = setup(source);
    const reply = await host.snapshot(read);
    expect(reply).toMatchObject({ kind: "nodes", capabilities: { actions: [] }, columns: { community: expect.arrayContaining([42]) } });
    expect(await host.snapshot({ ...read, page: reply.next })).toMatchObject({ kind: "edges", count: edges.count });
    expect(vaultGraphRead).toHaveBeenCalledWith("/root", source);
    expect(vmemGraphSnapshot).toHaveBeenCalledTimes(source === "vault" ? 1 : 0);
    expect(await host.action(link)).toMatchObject({ ok: false });
    expect(vmemGraphLink).not.toHaveBeenCalled();
    expect(onStatus.mock.lastCall?.[0].mode).toBe(source === "vault" ? "fallback" : source);
    await host.snapshot(read);
    expect(await host.snapshot({ ...read, page: reply.next })).toHaveProperty("error");
  });

  it("does not mix a failed continuation with scanner pages or accept a link from an old session", async () => {
    const host = await loadVault();
    vi.mocked(vmemGraphSnapshot).mockResolvedValueOnce(first).mockRejectedValueOnce(new Error("expired"));
    await host.snapshot(read);
    expect(await host.snapshot({ ...read, page: first.next })).toHaveProperty("error");
    expect(vaultGraphRead).not.toHaveBeenCalled();
    expect(await host.action(link)).toMatchObject({ ok: false });
  });

  it("drops a stale reply after unmount and never enables a detached link action", async () => {
    const host = setup();
    const stop = host.subscribe!(vi.fn());
    vi.mocked(vmemGraphSnapshot).mockResolvedValueOnce({ ...first, next: null, totals: { ...first.totals, edges: 0 } });
    const pending = host.snapshot(read);
    stop();
    expect(await pending).toHaveProperty("error");
    expect(onStatus).not.toHaveBeenCalled();
    expect(await host.action(link)).toMatchObject({ ok: false });
    expect(vmemGraphLink).not.toHaveBeenCalled();
  });

  it("updates a mounted session from the watcher and follows theme changes until teardown", async () => {
    const host = setup("workspace");
    const theme = vi.fn();
    const publish = vi.fn();
    const stop = host.subscribe!(publish);
    const stopTheme = host.onTheme!(theme);
    host.updateTheme({ mode: "dark" });
    expect(theme).toHaveBeenCalledWith({ mode: "dark" });
    expect(host.theme()).toEqual({ mode: "dark" });
    host.updateEntries(entries);
    expect(vaultGraphRead).not.toHaveBeenCalled();
    host.updateEntries([]);
    await vi.waitFor(() => expect(publish).toHaveBeenCalledWith(expect.objectContaining({ count: 0 })));
    stop();
    stopTheme();
    host.updateTheme({ mode: "light" });
    host.updateEntries(entries);
    expect(theme).toHaveBeenCalledTimes(1);
    expect(vaultGraphRead).toHaveBeenCalledTimes(1);
  });

  it("paginates an empty graph and keeps global edge indices across page boundaries", () => {
    expect(projectGraph(buildVaultGraph([]), "w", "empty")()).toMatchObject({ count: 0, next: null });
    const model = buildVaultGraph(generateGraphEntries(1200, 6000));
    const page = projectGraph(model, "w", "dense");
    const nodes: string[] = [];
    const links: string[][] = [];
    for (let p = page(); p; p = p.next ? page(p.next) : undefined) {
      const c = p.columns;
      expect(p.count).toBeLessThanOrEqual(512);
      if ("id" in c) nodes.push(...c.id);
      else links.push(...c.source.map((i, j) => [nodes[i], nodes[c.target[j]], c.relations[c.relation[j]]]));
    }
    expect(nodes).toEqual(model.nodes.map(n => n.id));
    expect(links).toEqual(model.edges.map(e => [e.source, e.target, e.relation]));
  });
});
