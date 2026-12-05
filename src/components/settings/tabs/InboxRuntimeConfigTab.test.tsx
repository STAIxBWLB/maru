// @vitest-environment jsdom
import { act, StrictMode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { DEFAULT_INBOX_RUNTIME_CONFIG } from "../../../lib/api";
import { LocaleContext } from "../../../lib/i18n";
import { DEFAULT_MARU_SETTINGS } from "../../../lib/settings";
import { unmountReactRoot } from "../../../lib/testing/unmountReactRoot";
import type { InboxRuntimeConfig } from "../../../lib/types";
import { InboxRuntimeConfigTab } from "./InboxRuntimeConfigTab";

const mocks = vi.hoisted(() => ({
  readRuntime: vi.fn(),
  saveRuntime: vi.fn(),
  saveMonitor: vi.fn(),
  saveSettings: vi.fn(),
  onSaved: vi.fn(),
  reloadWorkspace: vi.fn(),
}));

vi.mock("../../../lib/api", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../../lib/api")>(),
  readInboxRuntimeConfig: mocks.readRuntime,
  saveInboxRuntimeConfig: mocks.saveRuntime,
  saveTelegramMonitorConfig: mocks.saveMonitor,
}));

vi.mock("../../../lib/useWorkspaceConfigLoad", () => ({
  useWorkspaceConfigLoad: () => ({
    state: { workPath: "/work", status: "ready", config: null, error: null },
    reload: mocks.reloadWorkspace,
  }),
}));

let root: Root;
let container: HTMLDivElement;

beforeEach(() => {
  vi.clearAllMocks();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await unmountReactRoot(root);
  container.remove();
});

async function fill(id: string, value: string) {
  const input = container.querySelector<HTMLInputElement | HTMLTextAreaElement>(`#${id}`)!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

it.each(["channel first", "Gmail first"])("saves both sections in one write (%s)", async (order) => {
  let persisted = structuredClone(DEFAULT_INBOX_RUNTIME_CONFIG);
  mocks.readRuntime.mockImplementation(async () => persisted);
  mocks.saveRuntime.mockImplementation(async (_workspace: string, next: InboxRuntimeConfig) => {
    persisted = structuredClone(next);
    return persisted;
  });
  mocks.saveMonitor.mockResolvedValue(undefined);
  await act(async () => {
    root.render(
      <StrictMode>
        <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key) => key }}>
          <InboxRuntimeConfigTab
            workPath="/work"
            settings={DEFAULT_MARU_SETTINGS}
            onSettingsChange={mocks.saveSettings}
            onSaved={mocks.onSaved}
            onOpenSkills={() => {}}
          />
        </LocaleContext.Provider>
      </StrictMode>,
    );
  });

  const editChannel = () => fill("inbox-channel-drop-paths", "drop/team");
  const editGmail = () => fill("comms-gmail-query-override", "label:team");
  if (order === "channel first") {
    await editChannel();
    await editGmail();
  } else {
    await editGmail();
    await editChannel();
  }
  await fill("comms-kakao-relay-ui-url", "https://relay.example.com");
  expect(mocks.readRuntime).toHaveBeenCalledExactlyOnceWith("/work");
  const save = container.querySelector<HTMLButtonElement>(".mode-header .button-primary")!;
  expect(save.disabled).toBe(false);
  await act(async () => save.click());

  expect(mocks.saveRuntime).toHaveBeenCalledExactlyOnceWith("/work", {
    ...DEFAULT_INBOX_RUNTIME_CONFIG,
    channels: {
      ...DEFAULT_INBOX_RUNTIME_CONFIG.channels,
      incoming: { ...DEFAULT_INBOX_RUNTIME_CONFIG.channels.incoming, drop_paths: ["drop/team"] },
    },
    gmail: { ...DEFAULT_INBOX_RUNTIME_CONFIG.gmail, query: "label:team" },
  });
  expect(persisted.channels.incoming.drop_paths).toEqual(["drop/team"]);
  expect(persisted.gmail.query).toBe("label:team");
  expect(mocks.onSaved).toHaveBeenCalledExactlyOnceWith(persisted);
  expect(mocks.saveMonitor).toHaveBeenCalledTimes(1);
  expect(mocks.saveSettings).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    comms: expect.objectContaining({
      kakao: expect.objectContaining({ relayUiUrl: "https://relay.example.com" }),
    }),
  }));
});
