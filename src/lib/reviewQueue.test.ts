import { clearedSkillRunsKey } from "./clearedSkillRuns";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ajobErrorKey, compareReviewItems, jobReviewsHeld, loadReviewFailureLog, loadReviewSources, waitingReviewItems, type ReviewResults, type ReviewSourceResult } from "./reviewQueue";

const data = vi.hoisted(() => ({
  scanInboxEntries: vi.fn(), listDrafts: vi.fn(), listMeetingSourceSessions: vi.fn(),
  vmemProposalList: vi.fn(), ajobJobList: vi.fn(), jobsList: vi.fn(), listAiMissionsWithIssues: vi.fn(), jobsReadLog: vi.fn(), readAiMissionLog: vi.fn(),
}));
vi.mock("./api", () => data);
vi.mock("./meetingSources", () => data);

beforeEach(() => {
  vi.resetAllMocks();
  data.scanInboxEntries.mockResolvedValue([]);
  data.listDrafts.mockResolvedValue([]);
  data.listMeetingSourceSessions.mockResolvedValue([]);
  data.jobsList.mockResolvedValue([]);
  data.vmemProposalList.mockResolvedValue([]);
  data.ajobJobList.mockResolvedValue({ jobs: [], panel: null });
  data.listAiMissionsWithIssues.mockResolvedValue({ records: [], issues: [] });
});

describe("review queue sources", () => {
  it("lists pending vault proposals using the target filename and preserves the route identifiers", async () => {
    data.vmemProposalList.mockResolvedValue([{ id: "p1", vault: "private", path: "notes/test-note.md", createdAt: "2026-12-04T00:00Z" }]);
    const receive = vi.fn();
    await loadReviewSources("/work", receive, ["vaultProposal"]);
    expect(receive).toHaveBeenCalledWith("vaultProposal", { status: "ready", items: [{
      id: "vaultProposal:private:p1", kind: "vaultProposal", title: "test-note", sourcePath: "notes/test-note.md",
      waitingSince: "2026-12-04T00:00Z", open: { mode: "vaultProposal", vaultId: "private", proposalId: "p1" },
    }] });
  });

  it("reports empty and unavailable proposal sources independently", async () => {
    const receive = vi.fn();
    await loadReviewSources("/work", receive, ["vaultProposal"]);
    expect(receive).toHaveBeenLastCalledWith("vaultProposal", { status: "ready", items: [] });
    for (const message of ["vmem not installed", "vmem exited with status 1"]) {
      data.vmemProposalList.mockRejectedValue(new Error(message));
      await loadReviewSources("/work", receive, ["vaultProposal"]);
      expect(receive).toHaveBeenLastCalledWith("vaultProposal", { status: "error", message });
    }
  });

  it("lists failures of ajob once and drops Maru's entries for the jobs that ajob runs", async () => {
    const receipt = { processOutcome: "exited", exitCode: 3, finishedAt: 1_766_600_000 };
    data.jobsList.mockResolvedValue(["backup", "digest", "local"].map((id) => ({ id, title: id, plistPath: "", receipts: [receipt] })));
    const failure = { outcome: "timed_out", exitCode: null, finishedAt: 1_766_700_000 };
    const jobs = [
      { id: "backup", registered: true, failure },
      { id: "digest", registered: true, failure: null },
      { id: "local", registered: false, failure: null },
    ];
    data.ajobJobList.mockResolvedValue({ jobs, panel: "5e1f" });
    const results: ReviewResults = {};
    const load = () => loadReviewSources("/work", (source, result) => { results[source] = result; }, ["jobs", "ajob"]);
    const ids = () => waitingReviewItems(results).map((item) => item.id);

    // Before the first answer about ajob, a Maru entry can be a leftover.
    await loadReviewSources("/work", (source, result) => { results[source] = result; }, ["jobs"]);
    expect(ids()).toEqual([]);
    expect(jobReviewsHeld(results)).toBe(true);

    await load();
    expect(jobReviewsHeld(results)).toBe(false);
    expect(data.ajobJobList).toHaveBeenCalledWith("/work");
    expect(ids()).toEqual(["job:local", "ajob:backup"]);
    expect(waitingReviewItems(results)[1]).toEqual({
      id: "ajob:backup", kind: "jobFailure", title: "backup", sourcePath: null,
      waitingSince: new Date(1_766_700_000_000).toISOString(),
      detail: { exitCode: null, errorCode: "timed_out" }, open: { mode: "ajob", jobId: "backup", workspaceId: "5e1f" },
    });

    // No console panel shows this workspace, so the item has nowhere to open.
    data.ajobJobList.mockResolvedValue({ jobs, panel: null });
    await load();
    expect(waitingReviewItems(results)[1]?.open).toBeNull();

    // A later success removes the item.
    data.ajobJobList.mockResolvedValue({ jobs: jobs.map((job) => ({ ...job, failure: null })), panel: "5e1f" });
    await load();
    expect(ids()).toEqual(["job:local"]);

    // Without an answer from ajob, Maru's own entries stay.
    data.ajobJobList.mockRejectedValue("ajob_missing: run it");
    await load();
    expect(ids()).toEqual(["job:backup", "job:digest", "job:local"]);
  });

  it("gives each ajob fault a fixed line", () => {
    expect(ajobErrorKey("ajob_missing: x")).toBe("reviewQueue.ajobMissing");
    expect(ajobErrorKey("ajob_too_old: x")).toBe("reviewQueue.ajobTooOld");
    expect(ajobErrorKey("/private/path went wrong")).toBe("reviewQueue.ajobFailed");
  });

  it("publishes available sources independently and keeps only waiting items", async () => {
    let finishJobs!: (jobs: unknown[]) => void;
    data.jobsList.mockReturnValue(new Promise((resolve) => { finishJobs = resolve; }));
    data.scanInboxEntries.mockRejectedValue(new Error("inbox unavailable"));
    data.listDrafts.mockResolvedValue([
      { id: "task", kind: "task", title: "Task candidate", status: "new", createdAt: "2026-12-02T02:00Z" },
      { id: "idea", kind: "idea", title: "Idea candidate", status: "in-review", createdAt: "2026-12-02T01:00Z" },
      { id: "done", kind: "task", status: "accepted" },
    ]);
    data.listMeetingSourceSessions.mockResolvedValue([
      { id: "meeting", draft: { title: "Notes", sources: [] } },
      { id: "confirmed", confirmedVersionId: "v1" },
    ]);
    data.listAiMissionsWithIssues.mockResolvedValue({ records: [
      { id: "run", kind: "skill", status: "failed", exitCode: 2, startedAt: "2026-12-02T00:00Z",
        lastOutputAt: "2026-12-02T03:00Z", metadata: { workspacePath: "/work", skillName: "writer" } },
      { id: "other", status: "failed", metadata: { workspacePath: "/other" } },
    ], issues: [{ file: "broken.json", error: "trailing characters" }] });
    const results = new Map<string, ReviewSourceResult>();
    const loaded = loadReviewSources("/work", (source, result) => results.set(source, result));
    await vi.waitFor(() => expect(results.size).toBe(6));
    expect(results.get("inbox")).toEqual({ status: "error", message: "inbox unavailable" });
    expect(data.listDrafts).toHaveBeenCalledWith("/work", { readOnly: true });
    expect(results.get("drafts")).toMatchObject({ status: "ready", items: [
      { kind: "task", open: { mode: "drafts", draftId: "task" } },
      { kind: "draft", open: { mode: "drafts", draftId: "idea" } },
    ] });
    const drafts = results.get("drafts");
    if (drafts?.status !== "ready") throw new Error("Expected draft items");
    expect([...drafts.items].sort(compareReviewItems).map(({ id }) => id)).toEqual(["draft:idea", "draft:task"]);
    expect(results.get("meetings")).toMatchObject({ items: [{ open: { sourceSessionId: "meeting" } }] });
    expect(results.get("runs")).toMatchObject({
      status: "ready",
      items: [{ title: "writer", detail: { exitCode: 2 } }],
      missionIssues: [{ file: "broken.json", error: "trailing characters" }],
    });
    finishJobs([
      { id: "failed", title: "Weekly", lastExitCode: 1, receipts: [{ exitCode: 1, processOutcome: "failed", finishedAt: 100 }] },
      { id: "success", lastExitCode: 0 },
      { id: "new", lastExitCode: null },
    ]);
    await loaded;
    expect(results.get("jobs")).toMatchObject({
      items: [{ title: "Weekly", detail: { errorCode: "failed", exitCode: 1 }, open: { jobId: "failed" } }],
    });
  });

  it("treats drafts as unavailable by scope in non-primary workspaces", async () => {
    const receive = vi.fn();
    await loadReviewSources("/public", receive, ["drafts"], "/private");
    expect(data.listDrafts).not.toHaveBeenCalled();
    expect(receive).toHaveBeenCalledExactlyOnceWith("drafts", { status: "ready", items: [] });

    await loadReviewSources("/private", receive, ["drafts"], "/private");
    expect(data.listDrafts).toHaveBeenCalledExactlyOnceWith("/private", { readOnly: true });
  });

  it("uses the latest finished receipt over a stale launchd exit", async () => {
    data.jobsList.mockResolvedValue([
      { id: "new-failure", title: "Manual failure", lastExitCode: 0, receipts: [
        { finishedAt: 10, exitCode: 0, processOutcome: "exited" },
        { finishedAt: 20, exitCode: 23, processOutcome: "exited" },
        { finishedAt: 40, exitCode: null, processOutcome: "skipped_active" },
      ] },
      { id: "new-success", title: "Manual success", lastExitCode: 23, receipts: [{ finishedAt: 30, exitCode: 0, processOutcome: "exited" }] },
    ]);
    const receive = vi.fn();
    await loadReviewSources("/work", receive, ["jobs"]);
    expect(receive).toHaveBeenCalledExactlyOnceWith("jobs", {
      status: "ready", items: [expect.objectContaining({ id: "job:new-failure", detail: { exitCode: 23, errorCode: "job_failed" } })],
    });
    expect(data.scanInboxEntries).not.toHaveBeenCalled();
  });

  it("lists a failed spawn with no exit code and looks past skipped receipts", async () => {
    data.jobsList.mockResolvedValue([{ id: "spawn", lastExitCode: 0, receipts: [
      { finishedAt: 30, exitCode: null, processOutcome: "disabled" },
      { finishedAt: 20, exitCode: null, processOutcome: "failed" },
    ] }]);
    const receive = vi.fn();
    await loadReviewSources("/work", receive, ["jobs"]);
    expect(receive).toHaveBeenCalledExactlyOnceWith("jobs", {
      status: "ready", items: [expect.objectContaining({ id: "job:spawn", detail: { exitCode: null, errorCode: "failed" } })],
    });
  });

  it("limits failed runs to the same mission history as Skill Runs", async () => {
    data.listAiMissionsWithIssues.mockResolvedValue({ records: Array.from({ length: 81 }, (_, index) => ({
      id: `run-${index}`, kind: "skill", status: "failed", exitCode: 1,
      startedAt: new Date(index * 1_000).toISOString(), lastOutputAt: new Date(index * 1_000).toISOString(),
      metadata: { workspacePath: "/work" },
    })), issues: [] });
    const receive = vi.fn();
    await loadReviewSources("/work", receive, ["runs"]);
    const items = receive.mock.calls[0][1].items;
    expect(items).toHaveLength(80);
    expect(items.map(({ id }: { id: string }) => id)).not.toContain("run:run-0");
  });

  it("omits a failed run cleared in its owning workspace without writing storage", async () => {
    const getItem = vi.fn((key: string) => key === clearedSkillRunsKey("/work") ? '["hidden"]' : null);
    const setItem = vi.fn();
    vi.stubGlobal("window", { localStorage: { getItem, setItem } });
    try {
      data.listAiMissionsWithIssues.mockResolvedValue({ records: ["hidden", "visible"].map((id) => ({
        id, kind: "skill", status: "failed", exitCode: 1,
        startedAt: "2026-12-02T00:00Z", lastOutputAt: "2026-12-02T01:00Z",
        metadata: { workspacePath: "/work" },
      })), issues: [] });
      const receive = vi.fn();
      await loadReviewSources("/work", receive, ["runs"]);
      expect(receive).toHaveBeenCalledExactlyOnceWith("runs", {
        status: "ready", items: [expect.objectContaining({ id: "run:visible" })],
      });
      expect(getItem).toHaveBeenCalledWith(clearedSkillRunsKey("/work"));
      expect(setItem).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("reads a bounded failure tail from the owning surface", async () => {
    data.jobsReadLog.mockResolvedValue({ stdout: "a\nb\nc\nd\ne\n", stderr: "boom\n" });
    await expect(loadReviewFailureLog("/work", { mode: "jobs", jobId: "job" })).resolves.toEqual(["b", "c", "d", "e", "boom"]);
    data.readAiMissionLog.mockResolvedValue({ lines: ["run failed"] });
    await expect(loadReviewFailureLog("/work", { mode: "runs", invocationId: "run" })).resolves.toEqual(["run failed"]);
    expect(data.readAiMissionLog).toHaveBeenCalledWith("run", 8);
  });
});
