// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { LocaleContext } from "../../lib/i18n";
import { upsertSitesByProviderKey, type SiteEntry } from "../../lib/sites";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import { ImportExternalUisDialog } from "./ImportExternalUisDialog";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("previews installed family UIs and upserts selected candidates without launching them", async () => {
  invoke.mockResolvedValue([{ id: "ahub", uiCandidates: [{
    providerKey: "family:ahub-ui",
    label: "Agent Hub",
    connection: { kind: "managed-launcher", preset: "ahub-all" },
  }, {
    providerKey: "family:vmem-ui",
    label: "Vault Memory UI",
    connection: { kind: "managed-launcher", preset: "vmem-ui" },
  }] }]);
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  let sites: SiteEntry[] = [];
  const render = async (open: boolean) => {
    await act(async () => root.render(
      <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key) => key }}>
        <ImportExternalUisDialog
          open={open}
          existingSites={sites}
          nextOrder={sites.length}
          onClose={() => {}}
          onImport={(entries) => { sites = upsertSitesByProviderKey(sites, entries); }}
        />
      </LocaleContext.Provider>,
    ));
  };

  try {
    for (let attempt = 0; attempt < 2; attempt++) {
      await render(true);
      const familyTab = [...document.querySelectorAll<HTMLButtonElement>('button[role="tab"]')]
        .find((button) => button.textContent === "sites.import.family")!;
      await act(async () => familyTab.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })));
      const candidates = [...document.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')];
      expect(candidates).toHaveLength(2);
      await act(async () => candidates[1].click());
      const add = [...document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')]
        .find((button) => button.textContent === "sites.import.addSelected")!;
      await act(async () => add.click());
      expect(sites).toHaveLength(1);
      expect(sites[0]).toMatchObject({
        providerKey: "family:ahub-ui", sourceKind: "family-tool",
        connection: { kind: "managed-launcher", preset: "ahub-all" },
      });
      await render(false);
    }
    expect(invoke.mock.calls).toEqual([["family_tools_status"], ["family_tools_status"]]);
  } finally {
    await unmountReactRoot(root);
    container.remove();
  }
});
