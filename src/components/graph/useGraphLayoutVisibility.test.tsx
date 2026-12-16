// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useGraphLayoutVisibility } from "./useGraphLayoutVisibility";

describe("graph layout visibility", () => {
  let mount: HTMLDivElement;
  let render: (visible: boolean) => void;
  let unmount: () => void;

  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    mount = document.createElement("div");
    const root = createRoot(document.createElement("div"));
    function Probe({ visible }: { visible: boolean }) {
      useGraphLayoutVisibility(mount, visible);
      return null;
    }
    render = visible => void act(() => root.render(<Probe visible={visible} />));
    unmount = () => void act(() => root.unmount());
  });
  afterEach(() => {
    unmount();
    vi.unstubAllGlobals();
  });

  function toolbar(label = "Pause layout") {
    const bar = document.createElement("div");
    bar.className = "vmem-graph-bar";
    const button = document.createElement("button");
    button.textContent = label;
    const click = vi.fn();
    button.addEventListener("click", click);
    bar.append(button);
    mount.append(bar);
    return { button, click };
  }

  it("pauses a late worker once and waits for its acknowledgement on a quick reveal", async () => {
    const unrelated = document.createElement("button");
    unrelated.textContent = "Pause layout";
    const otherClick = vi.fn();
    unrelated.addEventListener("click", otherClick);
    mount.append(unrelated);
    render(false);
    const { button, click } = toolbar();
    await Promise.resolve();
    expect(click).toHaveBeenCalledTimes(1);
    mount.append("stale progress update");
    await Promise.resolve();
    render(true);
    expect(click).toHaveBeenCalledTimes(1);
    button.textContent = "Resume layout";
    await Promise.resolve();
    expect(click).toHaveBeenCalledTimes(2);
    expect(otherClick).not.toHaveBeenCalled();
  });

  it("respects a manual pause even if the surface hides before the worker replies", async () => {
    const { button, click } = toolbar();
    render(true);
    button.click();
    render(false);
    button.textContent = "Resume layout";
    await Promise.resolve();
    render(true);
    expect(click).toHaveBeenCalledTimes(1);
  });

  it("does not resume a different worker after suspension replaces the surface", () => {
    const original = toolbar();
    render(false);
    expect(original.click).toHaveBeenCalledTimes(1);
    mount.replaceChildren();
    const replacement = toolbar("Resume layout");
    render(true);
    expect(replacement.click).not.toHaveBeenCalled();
  });
});
