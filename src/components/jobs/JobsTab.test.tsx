// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { JobStatus, JobRunReceipt } from "../../lib/api";
const mocks = vi.hoisted(() => ({ list: vi.fn() }));
vi.mock("../../lib/api", async (original) => ({
  ...await original<typeof import("../../lib/api")>(), jobsList: mocks.list,
}));
vi.mock("./DotSyncPanel", () => ({ DotSyncPanel: () => null }));
vi.mock("./SystemJobsPanel", () => ({ SystemJobsPanel: () => null }));
import { loadLocale, LocaleContext, t, type Locale } from "../../lib/i18n";
import { JobsTab } from "./JobsTab";
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let container: HTMLDivElement;
let root: Root;
const row: JobRunReceipt = {
  requestId: "request", runId: "run-0", source: "manual", jobRevision: "frozen",
  admittedAt: 1, scheduledFireAt: 0, startedAt: 1, finishedAt: 2,
  processOutcome: "exited", exitCode: 0, verificationOutcome: "notRequested",
  ledgerRecorded: true, coalescedInto: null, owner: null, child: null,
};
const job: JobStatus = {
  id: "test", title: "Test", description: "", installed: false, loaded: false,
  enabled: false, plistPath: "/fixture", label: "fixture", lastExitCode: 0,
  lastRunAt: null, schedule: { hour: 0, minute: 0, recoveryIntervalSeconds: 0,
    recoveryMode: "repeat", runAtLoad: false }, receipts: [row],
};
beforeEach(() => { container = document.createElement("div"); document.body.append(container); root = createRoot(container); });
afterEach(async () => { await act(async () => root.unmount()); container.remove(); vi.clearAllMocks(); });
async function render(value: JobStatus, locale?: Locale) {
  mocks.list.mockResolvedValue([value]);
  if (locale) await loadLocale(locale);
  await act(async () => {
    root.render(
      <LocaleContext.Provider value={{
        locale: locale ?? "en",
        setLocale: () => {},
        t: (key, values) => locale ? t(locale, key, values) : `${key}${values ? JSON.stringify(values) : ""}`,
      }}>
        <JobsTab workPath="/fixture" />
      </LocaleContext.Provider>,
    );
  });
}

it.each([
  ["en", "Mon, Wed at 09:15"],
  ["ko", "월, 수 09:15"],
] as const)("shows the weekday schedule label in %s", async (locale, label) => {
  await render({ ...job, schedule: { ...job.schedule, hour: 9, minute: 15, daysOfWeek: [1, 3] } }, locale);
  expect(container.textContent).toContain(label);
});
it("shows independent task verification when a process exits successfully", async () => {
  await render(job);
  const history = container.querySelector("details")!;
  expect(history.textContent).toContain("manual: exited");
  expect(history.textContent).toContain('system.jobs.history.process{"code":0}');
  expect(history.textContent).toContain("system.jobs.history.notRequested");
  expect(history.textContent).toContain("run-0");
});
it("shows skipped and deduplicated requests without inventing exit success", async () => {
  await render({ ...job, receipts: [
    { ...row, runId: "skip", processOutcome: "skipped_active", exitCode: null, coalescedInto: "running-id", source: "recovery" },
    { ...row, runId: "dedup", processOutcome: "deduplicated", exitCode: null, source: "calendar" },
  ] });
  const history = container.querySelector("details")!;
  expect(history.querySelectorAll("li")).toHaveLength(2);
  expect(history.textContent).toContain("recovery: skipped_active");
  expect(history.textContent).toContain("calendar: deduplicated");
  expect(history.textContent).toContain('system.jobs.history.process{"code":"-"}');
  expect(history.textContent).toContain("running-id");
});
it("has explicit empty history for legacy jobs", async () => {
  await render({ ...job, receipts: undefined });
  expect(container.querySelector("details")!.textContent).toContain("system.jobs.history.empty");
});
