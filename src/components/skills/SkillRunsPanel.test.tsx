// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vitest";
import { LocaleContext } from "../../lib/i18n";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import { SkillRunsPanel } from "./SkillRunsPanel";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("offers the run summary without retired export controls", async () => {
  const container = document.createElement("div");
  const root = createRoot(container);
  document.body.appendChild(container);
  try {
    await act(async () => root.render(
      <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key) => key }}>
        <SkillRunsPanel
          workPath="/workspace"
          missions={[{
            id: "summary-test",
            kind: "skill",
            startedAt: "2026-05-12T00:00:00.000Z",
            lastOutputAt: "2026-05-12T00:00:05.000Z",
            status: "done",
            exitCode: 0,
            outputLogPath: null,
          }]}
          logLines={{}}
          runtimeCommands={{}}
          onRefresh={() => {}}
          onStopMission={() => {}}
          onMissionStarted={() => {}}
          onConfirmApproval={async () => null}
        />
      </LocaleContext.Provider>,
    ));
    const buttons = [...container.querySelectorAll("button")].map((button) => button.textContent);
    expect(buttons).toContain("skillRuns.summary");
    expect(buttons).not.toContain("skillRuns.export.title");
  } finally {
    await unmountReactRoot(root);
    container.remove();
  }
});
