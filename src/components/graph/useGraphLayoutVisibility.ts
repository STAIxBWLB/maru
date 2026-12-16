import { useLayoutEffect, useRef } from "react";

// ponytail: vault-mem-ui 0.5.1 only exposes pause through .vmem-graph-bar > button
// with the exact English labels "Pause layout" and "Resume layout". Replace this
// adapter with GraphHostHooks.layoutPaused when STAIxBWLB/vault-mem-ui#73 AC5 ships.
// Removing layoutWorkerUrl destroys the worker and resets its iteration budget.
const CONTROL = ".vmem-graph-bar > button";
const PAUSE = "Pause layout";
const RESUME = "Resume layout";

export function useGraphLayoutVisibility(mount: HTMLElement | null, visible: boolean) {
  const pending = useRef<HTMLButtonElement | null>(null);
  const pausedByHost = useRef<HTMLButtonElement | null>(null);

  useLayoutEffect(() => {
    if (!mount) return;
    const sync = () => {
      // The same button changes label when the worker acknowledges a pause.
      // A replacement canvas must never inherit a previous worker's resume.
      if (pending.current && (!mount.contains(pending.current) || pending.current.textContent !== PAUSE)) {
        pending.current = null;
      }
      if (pausedByHost.current && !mount.contains(pausedByHost.current)) pausedByHost.current = null;
      if (pending.current) return;

      if (visible) {
        observer.disconnect();
        const button = pausedByHost.current;
        pausedByHost.current = null;
        if (button?.textContent === RESUME) button.click();
      } else {
        const button = Array.from(mount.querySelectorAll<HTMLButtonElement>(CONTROL))
          .find(item => item.textContent === PAUSE);
        if (!button) return;
        pending.current = pausedByHost.current = button;
        button.click();
      }
    };
    const observer = new MutationObserver(sync);
    const observe = () => observer.observe(mount, { childList: true, characterData: true, subtree: true });
    const manualPause = (event: MouseEvent) => {
      const button = event.target;
      if (button instanceof HTMLButtonElement && button.matches(CONTROL) && button.textContent === PAUSE) {
        pending.current = button;
        pausedByHost.current = null;
        observe();
      }
    };
    if (visible) mount.addEventListener("click", manualPause, true);
    // Observe late worker startup while hidden and a late pause on quick reveal.
    if (!visible || pending.current || pausedByHost.current) {
      observe();
      sync();
    }
    return () => {
      observer.disconnect();
      mount.removeEventListener("click", manualPause, true);
    };
  }, [mount, visible]);
}
