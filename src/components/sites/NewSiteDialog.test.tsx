// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleContext } from "../../lib/i18n";
import { ACON_SITE_LAUNCH, parseSitesDocument, serializeSitesDocument, type SiteEntry } from "../../lib/sites";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import { NewSiteDialog } from "./NewSiteDialog";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe("site launch selection", () => {
  let root: Root;
  let container: HTMLDivElement;
  beforeEach(() => { container = document.createElement("div"); document.body.appendChild(container); root = createRoot(container); });
  afterEach(async () => { await unmountReactRoot(root); container.remove(); });
  const initial: SiteEntry = { id: "console", label: "Console", url: "http://127.0.0.1", category: null, favicon: null, localPath: null, devUrl: null, order: 0, createdAt: null, lastUsedAt: null, notes: null };
  async function render(site: SiteEntry, save: (entry: SiteEntry) => void) {
    await act(async () => root.render(<LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key) => key }}><NewSiteDialog open initial={site} nextOrder={0} onClose={() => {}} onSave={save} /></LocaleContext.Provider>));
  }
  async function submit() { const button = [...document.querySelectorAll("button")].find((button) => button.textContent === "sites.dialog.save"); expect(button).toBeTruthy(); await act(async () => button!.click()); }
  it("saves explicit console intent without calling a launcher", async () => {
    const save = vi.fn();
    await render(initial, save);
    const select = document.querySelector("select")!;
    await act(async () => { select.value = ACON_SITE_LAUNCH; select.dispatchEvent(new Event("change", { bubbles: true })); });
    await submit();
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ launch: ACON_SITE_LAUNCH, url: "http://127.0.0.1" }));
  });
  it("allows an absent URL for explicit console launch but refuses a malformed nonempty URL", async () => {
    const save = vi.fn();
    await render({ ...initial, url: "file:///tmp/not-http", launch: ACON_SITE_LAUNCH }, save);
    await submit();
    expect(save).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("sites.dialog.urlInvalid");
    await render({ ...initial, url: "", launch: ACON_SITE_LAUNCH }, save);
    await submit();
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ launch: ACON_SITE_LAUNCH, url: "http://127.0.0.1" }));
  });
  it("trims stored supported launcher spellings before saving", async () => {
    for (const launch of [`  ${ACON_SITE_LAUNCH}  `, "  acon ui --json  "]) {
      const save = vi.fn();
      await render({ ...initial, launch }, save);
      await submit();
      expect(save).toHaveBeenCalledWith(expect.objectContaining({ launch: ACON_SITE_LAUNCH }));
    }
  });
  it("requires an explicit supported selection before saving malformed launch configuration", async () => {
    const save = vi.fn();
    await render({ ...initial, launch: "sh -c 'echo unsafe'" }, save);
    await submit();
    expect(save).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("sites.dialog.launchInvalid");
    const select = document.querySelector("select")!;
    await act(async () => { select.value = ""; select.dispatchEvent(new Event("change", { bubbles: true })); });
    await submit();
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ launch: null }));
  });
});

it("preserves a managed family entry when renaming it", async () => {
  const initial = parseSitesDocument({ version: 2, sites: [{
    id: "hub", label: "Workspace dashboard",
    connection: { kind: "managed-launcher", preset: "ahub-workspace" },
    openPolicy: "embedded", sourceKind: "family-tool", providerKey: "family:ahub-ui", pinned: true,
  }] }).sites[0];
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const onSave = vi.fn<(entry: SiteEntry) => void>();
  try {
    await act(async () => root.render(
      <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key) => key }}>
        <NewSiteDialog open initial={initial} nextOrder={1} onClose={() => {}} onSave={onSave} />
      </LocaleContext.Provider>,
    ));
    const input = document.querySelector<HTMLInputElement>('[role="dialog"] input')!;
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => {
      setValue.call(input, "Renamed dashboard");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const save = [...document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')]
      .find((button) => button.textContent === "sites.dialog.save")!;
    await act(async () => save.click());
    expect(onSave).toHaveBeenCalledOnce();
    const [saved] = onSave.mock.calls[0];
    expect(serializeSitesDocument([saved]).sites[0]).toMatchObject({
      id: initial.id,
      label: "Renamed dashboard",
      connection: initial.connection,
      openPolicy: initial.openPolicy,
      sourceKind: initial.sourceKind,
      providerKey: initial.providerKey,
      pinned: true,
    });
  } finally {
    await unmountReactRoot(root);
    container.remove();
  }
});
