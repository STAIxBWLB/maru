// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  getCurrentWindow: vi.fn(),
  availableMonitors: vi.fn(),
  setSize: vi.fn(),
  setPosition: vi.fn(),
  maximize: vi.fn(),
  onResized: vi.fn(),
  onMoved: vi.fn(),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: mocks.getCurrentWindow,
  availableMonitors: mocks.availableMonitors,
}));

vi.mock("@tauri-apps/api/dpi", () => ({
  PhysicalPosition: class { constructor(public x: number, public y: number) {} },
  PhysicalSize: class { constructor(public width: number, public height: number) {} },
}));

import { restoreMainWindowLayout, subscribeMainWindowLayout } from "./windowLayout";

const layout = {
  windowBounds: { x: 20, y: 30, width: 900, height: 700 },
  windowMaximized: true,
} as const;

function setTauriAvailable(available: boolean) {
  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = available ? {} : undefined;
}

describe("main window layout routing", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setTauriAvailable(true);
    mocks.availableMonitors.mockResolvedValue([{
      workArea: { position: { x: 0, y: 0 }, size: { width: 1600, height: 1000 } },
    }]);
    mocks.setSize.mockResolvedValue(undefined);
    mocks.setPosition.mockResolvedValue(undefined);
    mocks.maximize.mockResolvedValue(undefined);
    mocks.onResized.mockResolvedValue(vi.fn());
    mocks.onMoved.mockResolvedValue(vi.fn());
  });

  afterEach(() => setTauriAvailable(false));

  it("restores saved layout only in the main window", async () => {
    mocks.getCurrentWindow.mockReturnValue({ label: "settings", setSize: mocks.setSize, setPosition: mocks.setPosition, maximize: mocks.maximize });

    await restoreMainWindowLayout(layout as never);

    expect(mocks.availableMonitors).not.toHaveBeenCalled();
    expect(mocks.setSize).not.toHaveBeenCalled();
    expect(mocks.setPosition).not.toHaveBeenCalled();
    expect(mocks.maximize).not.toHaveBeenCalled();
  });

  it("applies saved layout in the main window", async () => {
    mocks.getCurrentWindow.mockReturnValue({ label: "main", setSize: mocks.setSize, setPosition: mocks.setPosition, maximize: mocks.maximize });

    await restoreMainWindowLayout(layout as never);

    expect(mocks.setSize).toHaveBeenCalledWith(expect.objectContaining({ width: 900, height: 700 }));
    expect(mocks.setPosition).toHaveBeenCalledWith(expect.objectContaining({ x: 20, y: 30 }));
    expect(mocks.maximize).toHaveBeenCalledOnce();
  });

  it("subscribes to geometry changes only in the main window", async () => {
    mocks.getCurrentWindow.mockReturnValue({ label: "settings", onResized: mocks.onResized, onMoved: mocks.onMoved });

    const unsubscribe = await subscribeMainWindowLayout(vi.fn());

    expect(mocks.onResized).not.toHaveBeenCalled();
    expect(mocks.onMoved).not.toHaveBeenCalled();
    unsubscribe();
  });
});
