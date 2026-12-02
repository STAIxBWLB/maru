import { beforeEach, describe, expect, it, vi } from "vitest";
import { compareReviewItems, loadReviewFailureLog, loadReviewSources, type ReviewSourceResult } from "./reviewQueue";

const data = vi.hoisted(() => ({
  scanInboxEntries: vi.fn(), listDrafts: vi.fn(), listMeetingSourceSessions: vi.fn(),
  jobsList: vi.fn(), listAiMissions: vi.fn(), jobsReadLog: vi.fn(), readAiMissionLog: vi.fn(),
}));
vi.mock("./api", () => data);
vi.mock("./meetingSources", () => data);

beforeEach(() => {
  vi.resetAllMocks();
  data.scanInboxEntries.mockResolvedValue([]);
  data.listDrafts.mockResolvedValue([]);
  data.listMeetingSourceSessions.mockResolvedValue([]);
  data.jobsList.mockResolvedValue([]);
  data.listAiMissions.mockResolvedValue([]);
});

describe("review queue sources", () => {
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
    data.listAiMissions.mockResolvedValue([
      { id: "run", kind: "skill", status: "failed", exitCode: 2, startedAt: "2026-12-02T00:00Z",
        lastOutputAt: "2026-12-02T03:00Z", metadata: { workspacePath: "/work", skillName: "writer" } },
      { id: "other", status: "failed", metadata: { workspacePath: "/other" } },
    ]);
    const results = new Map<string, ReviewSourceResult>();
    const loaded = loadReviewSources("/work", (source, result) => results.set(source, result));
    await vi.waitFor(() => expect(results.size).toBe(4));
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
    expect(results.get("runs")).toMatchObject({ items: [{ title: "writer", detail: { exitCode: 2 } }] });
    finishJobs([
      { id: "failed", title: "Weekly", lastExitCode: 1, receipts: [{ exitCode: 1, processOutcome: "failed" }] },
      { id: "success", lastExitCode: 0 },
      { id: "new", lastExitCode: null },
    ]);
    await loaded;
    expect(results.get("jobs")).toMatchObject({
      items: [{ title: "Weekly", detail: { errorCode: "failed", exitCode: 1 }, open: { jobId: "failed" } }],
    });
  });

  it("reads a bounded failure tail from the owning surface", async () => {
    data.jobsReadLog.mockResolvedValue({ stdout: "a\nb\nc\nd\ne\n", stderr: "boom\n" });
    await expect(loadReviewFailureLog("/work", { mode: "jobs", jobId: "job" })).resolves.toEqual(["b", "c", "d", "e", "boom"]);
    data.readAiMissionLog.mockResolvedValue({ lines: ["run failed"] });
    await expect(loadReviewFailureLog("/work", { mode: "runs", invocationId: "run" })).resolves.toEqual(["run failed"]);
    expect(data.readAiMissionLog).toHaveBeenCalledWith("run", 8);
  });
});
