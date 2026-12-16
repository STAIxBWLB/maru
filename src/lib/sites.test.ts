import { describe, expect, it } from "vitest";
import {
  candidateToSite,
  faviconUrlFor,
  filterSitesByQuery,
  findSiteBookmark,
  groupSitesByCategory,
  newSiteId,
  normalizeSiteUrl,
  parseSiteCandidates,
  parseSitesDocument,
  removeSite,
  resolveSiteEntry,
  reorderSites,
  serializeSitesDocument,
  shouldShowSiteView,
  siteViewBoundsFromRect,
  sortSites,
  touchSiteUsage,
  upsertSite,
  upsertSiteByProviderKey,
  upsertSitesByProviderKey,
  ACON_RESIDENT_CONNECTION,
  ACON_SITE_LAUNCH,
  type SiteEntry,
} from "./sites";

function site(overrides: Partial<SiteEntry>): SiteEntry {
  return {
    id: "id-1",
    label: "Example",
    url: "https://example.com",
    category: null,
    favicon: null,
    localPath: null,
    devUrl: null,
    order: 0,
    createdAt: null,
    lastUsedAt: null,
    notes: null,
    ...overrides,
  };
}

it("matches a linked bookmark in Prod and Dev but allows bookmarking another page", () => {
  const production = "https://docs.example";
  const development = "http://localhost:4321";
  const linked = site({
    id: "linked",
    url: production,
    connection: { kind: "static-url", url: production, devUrl: development, preferDev: true },
  });
  const other = site({ id: "other", url: development });
  const sites = [other, linked];
  expect(findSiteBookmark(sites, `${development}/`, linked.id)).toBe(linked);
  expect(findSiteBookmark(sites, `${production}/`, linked.id)).toBe(linked);
  expect(findSiteBookmark(sites, `${development}/new-page`, linked.id)).toBeUndefined();
});

describe("resolveSiteEntry", () => {
  it.each([
    ["/#/local/inbox", "/?palette=maru#/local/inbox"],
    ["/?ticket=a%20b&tag=one&tag=two#/custom", "/?ticket=a%20b&tag=one&tag=two&palette=maru#/custom"],
    ["/?ticket=keep?&palette=system#/custom", "/?ticket=keep?&palette=system#/custom"],
    ["/?palette=#/custom", "/?palette=#/custom"],
    ["/?%70alette=system#/custom", "/?%70alette=system#/custom"],
  ])("resolves the console route %s to %s", (route, expected) => {
    const connection = { ...ACON_RESIDENT_CONNECTION, route };
    const entry = site({ connection });
    const before = JSON.stringify(serializeSitesDocument([entry]));
    expect(resolveSiteEntry(entry)).toEqual({
      url: connection.origin + expected,
      connection: { ...connection, route: expected },
    });
    expect(JSON.stringify(serializeSitesDocument([entry]))).toBe(before);
  });

  it("recognizes the canonical provider key, including direct URLs", () => {
    const url = "https://console.example/?ticket=keep?#/inbox";
    expect(resolveSiteEntry(site({ url, providerKey: "family:acon" })).url)
      .toBe("https://console.example/?ticket=keep?&palette=maru#/inbox");
  });

  it("preserves unrelated static URLs and launch connections", () => {
    const url = "https://example.com/?token=a%20b#/inbox";
    const resident = { ...ACON_RESIDENT_CONNECTION, route: "/?token=a%20b#/inbox", fallbackPreset: null };
    const managed = { kind: "managed-launcher", preset: "acon-local", route: "/#/inbox" } as const;
    expect(resolveSiteEntry(site({ url })).url).toBe(url);
    expect(resolveSiteEntry(site({ url, connection: { kind: "static-url", url, devUrl: url, preferDev: true } })).url).toBe(url);
    expect(resolveSiteEntry(site({ connection: resident })))
      .toEqual({ url: resident.origin + resident.route, connection: resident });
    expect(resolveSiteEntry(site({ url, connection: managed }))).toEqual({ url, connection: managed });
  });
});

describe("parseSitesDocument", () => {
  it("returns an empty document for garbage input", () => {
    expect(parseSitesDocument(null)).toEqual({ version: 2, sites: [] });
    expect(parseSitesDocument("nope")).toEqual({ version: 2, sites: [] });
    expect(parseSitesDocument({ version: 9, sites: "x" })).toEqual({ version: 2, sites: [] });
  });

  it("drops rows without a url and fills defaults", () => {
    const doc = parseSitesDocument({
      version: 1,
      sites: [
        { label: "no url" },
        { url: " https://a.example ", order: "3", notes: 7 },
      ],
    });
    expect(doc.sites).toHaveLength(1);
    expect(doc.sites[0].url).toBe("https://a.example");
    expect(doc.sites[0].label).toBe("https://a.example");
    expect(doc.sites[0].order).toBe(3);
    expect(doc.sites[0].notes).toBeNull();
    expect(doc.sites[0].id).toBeTruthy();
  });

  it("round-trips through serializeSitesDocument", () => {
    const sites = [site({ id: "a", order: 1 }), site({ id: "b", order: 0 })];
    const doc = parseSitesDocument(serializeSitesDocument(sites));
    expect(doc.sites.map((entry) => entry.id)).toEqual(["b", "a"]);
  });
});

describe("sites.json v2 migration", () => {
  it("migrates v1 acon launch strings to the resident acon connection", () => {
    for (const launch of ["acon ui --no-open --json", "acon ui --json"]) {
      const [entry] = parseSitesDocument({
        version: 1,
        sites: [{ id: "c", label: "Console", url: "http://127.0.0.1", launch, category: "Tools" }],
      }).sites;
      expect(entry.connection).toEqual(ACON_RESIDENT_CONNECTION);
      expect(entry.sourceKind).toBe("family-tool");
      expect(entry.providerKey).toBe("family:acon");
      expect(entry.openPolicy).toBe("embedded");
      expect(entry.category).toBe("Tools");
      // The current launcher keeps working until T2.
      expect(entry.launch).toBe(ACON_SITE_LAUNCH);
    }
  });

  it("migrates v1 url entries to static-url with devUrl", () => {
    const [a, b] = parseSitesDocument({
      version: 1,
      sites: [
        { id: "a", url: "https://x.example", devUrl: "http://localhost:4321", order: 0 },
        { id: "b", url: "https://y.example", order: 1 },
      ],
    }).sites;
    expect(a.connection).toEqual({ kind: "static-url", url: "https://x.example", devUrl: "http://localhost:4321" });
    expect(a.devUrl).toBe("http://localhost:4321");
    expect(a.sourceKind).toBe("external-web");
    expect(a.providerKey).toBeNull();
    expect(b.connection).toEqual({ kind: "static-url", url: "https://y.example" });
  });

  it("serializes v2 without a launch string and round-trips", () => {
    const doc = parseSitesDocument({
      version: 1,
      sites: [
        { id: "c", label: "Console", url: "http://127.0.0.1", launch: "acon ui --no-open --json", order: 0 },
        { id: "s", label: "Site", url: "https://x.example", devUrl: "http://localhost:3000", order: 1, pinned: true },
      ],
    });
    const disk = serializeSitesDocument(doc.sites);
    expect(disk.version).toBe(2);
    expect(disk.sites[0]).not.toHaveProperty("launch");
    expect(disk.sites[0].connection).toEqual(ACON_RESIDENT_CONNECTION);
    expect(disk.sites[0].providerKey).toBe("family:acon");
    expect(disk.sites[1].connection).toEqual({ kind: "static-url", url: "https://x.example", devUrl: "http://localhost:3000" });
    expect(disk.sites[1].pinned).toBe(true);
    const again = serializeSitesDocument(parseSitesDocument(JSON.parse(JSON.stringify(disk))).sites);
    expect(again).toEqual(disk);
  });

  it("keeps v2 managed-launcher and resident connections and passes unknown launches through for Rust to refuse", () => {
    const doc = parseSitesDocument({
      version: 2,
      sites: [
        { id: "v", url: "http://127.0.0.1", connection: { kind: "managed-launcher", preset: "vmem-ui", route: null }, openPolicy: "system-browser", sourceKind: "family-tool", providerKey: "family:vmem-ui", order: 0 },
        { id: "x", url: "https://e.example", launch: "sh -c 'acon ui'", order: 1 },
      ],
    });
    expect(doc.sites[0].connection).toEqual({ kind: "managed-launcher", preset: "vmem-ui", route: null });
    expect(doc.sites[0].openPolicy).toBe("system-browser");
    expect(doc.sites[0].launch).toBeUndefined();
    const disk = serializeSitesDocument(doc.sites);
    expect(disk.sites[0].connection).toEqual({ kind: "managed-launcher", preset: "vmem-ui", route: null });
    expect(disk.sites[1].launch).toBe("sh -c 'acon ui'");
  });

  it("round-trips v2 connection fields without legacy URL fields", () => {
    const connections = [
      { kind: "static-url", url: "https://v2.example", devUrl: "http://localhost:3000", preferDev: true },
      { kind: "resident-loopback", origin: "http://[::1]:8790", healthPath: "/healthz", route: "/#/local/space" },
      { kind: "managed-launcher", preset: "vmem-ui" },
    ];
    const doc = parseSitesDocument({
      version: 2,
      sites: connections.map((connection, order) => ({ id: String(order), connection, order })),
    });
    expect(doc.sites[0].devUrl).toBe("http://localhost:3000");
    expect(serializeSitesDocument(doc.sites).sites.map((entry) => entry.connection)).toEqual(connections);
  });

  it("turns an edited-away launch back into a static-url connection", () => {
    const [entry] = parseSitesDocument({ version: 1, sites: [{ id: "c", url: "http://127.0.0.1", launch: "acon ui --json" }] }).sites;
    const disk = serializeSitesDocument([{ ...entry, launch: null, url: "https://z.example" }]);
    expect(disk.sites[0].connection).toEqual({ kind: "static-url", url: "https://z.example" });
    expect(disk.sites[0].providerKey).toBeNull();
  });

  it("gives family:acon to only the first of several legacy acon entries", () => {
    const doc = parseSitesDocument({
      version: 1,
      sites: [
        { id: "a", url: "http://127.0.0.1", launch: "acon ui --no-open --json", order: 0 },
        { id: "b", url: "http://127.0.0.1", launch: "acon ui --json", order: 1 },
      ],
    });
    expect(doc.sites.map((entry) => entry.providerKey)).toEqual(["family:acon", null]);
    const disk = serializeSitesDocument(doc.sites);
    expect(disk.sites.map((entry) => entry.providerKey)).toEqual(["family:acon", null]);
  });
});

describe("upsertSiteByProviderKey", () => {
  const candidate = (overrides: Partial<SiteEntry>) =>
    site({ providerKey: "family:vmem-ui", connection: { kind: "managed-launcher", preset: "vmem-ui" }, ...overrides });

  it("is idempotent across repeated runs and keeps the user's arrangement", () => {
    let sites = [site({ id: "other", order: 0 })];
    sites = upsertSitesByProviderKey(sites, [candidate({ id: "new-1", order: 5 })]);
    expect(sites).toHaveLength(2);
    sites = sites.map((entry) => (entry.id === "new-1" ? { ...entry, category: "Mine", pinned: true, order: 9 } : entry));
    for (const id of ["new-2", "new-3"]) {
      sites = upsertSitesByProviderKey(sites, [candidate({ id, label: "vmem UI", order: 1 })]);
    }
    expect(sites).toHaveLength(2);
    const vmem = sites.find((entry) => entry.providerKey === "family:vmem-ui");
    expect(vmem).toMatchObject({ id: "new-1", label: "vmem UI", category: "Mine", pinned: true, order: 9 });
  });

  it("collapses existing duplicates of a key and falls back to id without a key", () => {
    const sites = [candidate({ id: "a" }), candidate({ id: "b", order: 1 })];
    const next = upsertSiteByProviderKey(sites, candidate({ id: "c", label: "New" }));
    expect(next.map((entry) => entry.id)).toEqual(["a"]);
    expect(next[0].label).toBe("New");
    const plain = upsertSiteByProviderKey([site({ id: "p" })], site({ id: "p", label: "Renamed" }));
    expect(plain).toHaveLength(1);
    expect(plain[0].label).toBe("Renamed");
  });
});

describe("sortSites / upsertSite / removeSite / touchSiteUsage", () => {
  it("sorts by order then label", () => {
    const sorted = sortSites([
      site({ id: "c", order: 1, label: "C" }),
      site({ id: "b", order: 0, label: "나" }),
      site({ id: "a", order: 0, label: "가" }),
    ]);
    expect(sorted.map((entry) => entry.id)).toEqual(["a", "b", "c"]);
  });

  it("upserts by id and removes by id", () => {
    const start = [site({ id: "a" })];
    const updated = upsertSite(start, site({ id: "a", label: "Renamed" }));
    expect(updated).toHaveLength(1);
    expect(updated[0].label).toBe("Renamed");
    expect(removeSite(updated, "a")).toEqual([]);
  });

  it("stamps lastUsedAt on the touched site only", () => {
    const when = new Date("2026-06-11T00:00:00Z");
    const next = touchSiteUsage([site({ id: "a" }), site({ id: "b" })], "a", when);
    expect(next.find((entry) => entry.id === "a")?.lastUsedAt).toBe(when.toISOString());
    expect(next.find((entry) => entry.id === "b")?.lastUsedAt).toBeNull();
  });
});

describe("groupSitesByCategory", () => {
  it("sorts categories and puts uncategorized last", () => {
    const groups = groupSitesByCategory([
      site({ id: "a", category: null }),
      site({ id: "b", category: "work" }),
      site({ id: "c", category: "blog" }),
    ]);
    expect(groups.map((group) => group.category)).toEqual(["blog", "work", null]);
  });
});

describe("filterSitesByQuery", () => {
  it("matches label, url, and category case-insensitively", () => {
    const sites = [
      site({ id: "a", label: "제주 블로그", url: "https://jeju.ai" }),
      site({ id: "b", label: "Docs", category: "Work" }),
    ];
    expect(filterSitesByQuery(sites, "제주").map((entry) => entry.id)).toEqual(["a"]);
    expect(filterSitesByQuery(sites, "JEJU").map((entry) => entry.id)).toEqual(["a"]);
    expect(filterSitesByQuery(sites, "work").map((entry) => entry.id)).toEqual(["b"]);
    expect(filterSitesByQuery(sites, "  ")).toHaveLength(2);
  });
});

describe("faviconUrlFor / normalizeSiteUrl", () => {
  it("prefers the explicit favicon and derives origin fallback", () => {
    expect(faviconUrlFor(site({ favicon: "https://x/i.png" }))).toBe("https://x/i.png");
    expect(faviconUrlFor(site({ url: "https://jeju.ai/blog" }))).toBe(
      "https://jeju.ai/favicon.ico",
    );
    expect(faviconUrlFor(site({ url: "not a url" }))).toBeNull();
  });

  it("normalizes scheme-less input and rejects non-http", () => {
    expect(normalizeSiteUrl("Example.com/x/")).toBe("https://example.com/x");
    expect(normalizeSiteUrl("http://localhost:4321/")).toBe("http://localhost:4321");
    expect(normalizeSiteUrl("ftp://x")).toBeNull();
    expect(normalizeSiteUrl("   ")).toBeNull();
  });
});

describe("parseSiteCandidates / candidateToSite", () => {
  it("tolerates garbage rows and falls back to devUrl", () => {
    const candidates = parseSiteCandidates([
      null,
      { dirName: "demo", localPath: "/w/sites/demo", devUrl: "http://localhost:3000" },
    ]);
    expect(candidates).toHaveLength(1);
    const entry = candidateToSite(candidates[0], {}, 5);
    expect(entry?.url).toBe("http://localhost:3000");
    expect(entry?.order).toBe(5);
    expect(candidateToSite({ ...candidates[0], devUrl: null }, {}, 0)).toBeNull();
  });
});

describe("siteViewBoundsFromRect / shouldShowSiteView", () => {
  it("rounds bounds and rejects collapsed rects", () => {
    expect(siteViewBoundsFromRect({ x: 1.4, y: 2.6, width: 100.5, height: 50.2 })).toEqual({
      x: 1,
      y: 3,
      width: 101,
      height: 50,
    });
    expect(siteViewBoundsFromRect({ x: 0, y: 0, width: 0, height: 0 })).toBeNull();
  });

  it("hides for overlays and dialogs", () => {
    expect(
      shouldShowSiteView({ hasActiveSite: true, overlayOpen: false, localDialogOpen: false }),
    ).toBe(true);
    expect(
      shouldShowSiteView({ hasActiveSite: true, overlayOpen: true, localDialogOpen: false }),
    ).toBe(false);
    expect(
      shouldShowSiteView({ hasActiveSite: true, overlayOpen: false, localDialogOpen: true }),
    ).toBe(false);
    expect(
      shouldShowSiteView({ hasActiveSite: false, overlayOpen: false, localDialogOpen: false }),
    ).toBe(false);
  });
});

describe("newSiteId", () => {
  it("produces unique non-empty ids", () => {
    const ids = new Set(Array.from({ length: 50 }, () => newSiteId()));
    expect(ids.size).toBe(50);
  });
});

describe("reorderSites", () => {
  const base = [
    { ...site({ id: "a" }), order: 0, category: "Work" },
    { ...site({ id: "b" }), order: 1, category: "Work" },
    { ...site({ id: "c" }), order: 2, category: "Personal" },
  ];

  it("moves an entry into the target slot and renumbers order", () => {
    const next = reorderSites(base, "c", "a");
    expect(next.map((site) => site.id)).toEqual(["c", "a", "b"]);
    expect(next.map((site) => site.order)).toEqual([0, 1, 2]);
  });

  it("adopts the target's category when dragging across groups", () => {
    const next = reorderSites(base, "c", "a");
    expect(next.find((site) => site.id === "c")?.category).toBe("Work");
  });

  it("is a no-op for unknown or identical ids", () => {
    expect(reorderSites(base, "a", "a")).toBe(base);
    expect(reorderSites(base, "missing", "a")).toBe(base);
  });
});

describe("optional local console launch entries", () => {
  it("does not request a favicon from a launch-only placeholder before Open", () => {
    expect(faviconUrlFor({ url: "http://127.0.0.1", favicon: null, launch: "acon ui --no-open --json" })).toBeNull();
    expect(faviconUrlFor({ url: "https://example.com", favicon: null })).toBe("https://example.com/favicon.ico");
  });

  it("round-trips launcher intent without discarding ordinary URL entries", () => {
    const parsed = parseSitesDocument({ version: 1, sites: [
      { id: "console", label: "Console", launch: "acon ui --no-open --json" },
      { id: "remote", url: "https://console.example.com" },
    ] });
    expect(parsed.sites).toHaveLength(2);
    expect(parsed.sites.find((entry) => entry.id === "console")?.launch).toBe("acon ui --no-open --json");
    expect(parseSitesDocument(serializeSitesDocument(parsed.sites)).sites).toEqual(parsed.sites);
    expect(parsed.sites.find((entry) => entry.id === "remote")?.launch).toBeUndefined();
  });

  it("keeps unsupported intent visible for backend refusal instead of opening its fallback URL", () => {
    const sites = parseSitesDocument({ sites: [
      { id: "shell", url: "https://example.com", launch: "sh -c 'acon ui'" },
      { id: "bad", url: "https://example.com", launch: { executable: "sh" } },
    ] }).sites;
    expect(sites[0].launch).not.toBeNull();
    expect(sites[1].launch).toBeTruthy();
    expect(sites[1].launch).not.toBe("acon ui --no-open --json");
  });
});
