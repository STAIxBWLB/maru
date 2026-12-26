import { clearedSkillRunsKey, readClearedRunIds } from "./clearedSkillRuns";
import { ajobJobList, jobsList, jobsReadLog, listAiMissionsWithIssues, listDrafts, readAiMissionLog, scanInboxEntries, vmemProposalList, type MissionLoadIssue } from "./api";
import { listMeetingSourceSessions } from "./meetingSources";
import { trackedMissionSnapshot } from "./useActiveMissions";
import { isTrackedAgentMission, skillRunView } from "./skillRuns";

export type ReviewKind = "inbox" | "draft" | "meeting" | "task" | "jobFailure" | "runFailure" | "vaultProposal";

export type ReviewTarget =
  | { mode: "inbox"; entryId: string }
  | { mode: "drafts"; draftId: string }
  | { mode: "meetings"; sourceSessionId: string }
  | { mode: "jobs"; jobId: string }
  | { mode: "runs"; invocationId: string }
  | { mode: "vaultProposal"; vaultId: string; proposalId: string }
  | { mode: "ajob"; jobId: string; workspaceId: string };

export interface ReviewItem {
  id: string;
  kind: ReviewKind;
  title: string;
  sourcePath: string | null;
  waitingSince: string | null;
  detail?: { exitCode: number | null; errorCode: string };
  /** Null when no view on this Mac shows the item. */
  open: ReviewTarget | null;
}

export const reviewSources = ["inbox", "drafts", "meetings", "jobs", "runs", "vaultProposal", "ajob"] as const;
export type ReviewSource = typeof reviewSources[number];
type ReadyReviewSource = { status: "ready"; items: ReviewItem[]; missionIssues?: MissionLoadIssue[]; registeredJobs?: string[] };

export type ReviewSourceResult =
  | ReadyReviewSource
  | { status: "error"; message: string };

export type ReviewResults = Partial<Record<ReviewSource, ReviewSourceResult>>;

/** Maru's failed jobs wait for the first answer about `ajob`, which can own them. */
export function jobReviewsHeld(results: ReviewResults): boolean {
  return !results.ajob && results.jobs?.status === "ready" && results.jobs.items.length > 0;
}

/** Items of every loaded source, without Maru's entry for a job that `ajob` runs or may run. */
export function waitingReviewItems(results: ReviewResults): ReviewItem[] {
  const ajob = results.ajob;
  if (jobReviewsHeld(results)) return waitingReviewItems({ ...results, jobs: undefined });
  const moved = new Set(ajob?.status === "ready" ? ajob.registeredJobs?.map((id) => `job:${id}`) : []);
  return Object.values(results).flatMap((result) => result?.status === "ready" ? result.items : [])
    .filter((item) => !moved.has(item.id));
}

export async function loadReviewSources(
  workPath: string,
  onSourceResult: (source: ReviewSource, result: ReviewSourceResult) => void,
  sources: readonly ReviewSource[] = reviewSources,
  draftsWorkPath: string | null = workPath,
): Promise<void> {
  const loaders: Record<Exclude<ReviewSource, "runs" | "ajob">, () => Promise<ReviewItem[]>> = {
    inbox: async () => (await scanInboxEntries(workPath, undefined, "all"))
      .filter((entry) => entry.kind === "pendingItem")
      .map((entry) => ({
        id: `inbox:${entry.id}`, kind: "inbox", title: entry.title,
        sourcePath: entry.manifestPath ?? entry.path, waitingSince: entry.receivedAt,
        open: { mode: "inbox", entryId: entry.id },
      })),
    drafts: async () => (workPath === draftsWorkPath ? await listDrafts(workPath, { readOnly: true }) : [])
      .filter((draft) => draft.status === "new" || draft.status === "in-review")
      .map((draft) => ({
        id: `draft:${draft.id}`, kind: draft.kind === "task" ? "task" : "draft",
        title: draft.title, sourcePath: draft.bodyPath, waitingSince: draft.createdAt,
        open: { mode: "drafts", draftId: draft.id },
      })),
    meetings: async () => (await listMeetingSourceSessions(workPath))
      .filter((session) => !session.confirmedVersionId)
      .map((session) => ({
        id: `meeting:${session.id}`, kind: "meeting", title: session.draft.title || session.id,
        sourcePath: session.draft.sources[0]?.originalPath ?? null, waitingSince: session.createdAt,
        open: { mode: "meetings", sourceSessionId: session.id },
      })),
    jobs: async () => (await jobsList(workPath)).flatMap((job) => {
      const receipt = job.receipts?.reduce<NonNullable<typeof job.receipts>[number] | undefined>((latest, entry) =>
        entry.finishedAt !== null && (entry.processOutcome === "exited" || entry.processOutcome === "failed" || entry.processOutcome === "interrupted")
          && (latest?.finishedAt == null || entry.finishedAt > latest.finishedAt) ? entry : latest,
      undefined);
      const exitCode = receipt ? receipt.exitCode : job.lastExitCode;
      if (receipt?.processOutcome === "exited" || !receipt) {
        if (exitCode === null || exitCode === 0) return [];
      }
      const processOutcome = receipt?.exitCode === exitCode ? receipt.processOutcome : undefined;
      const finishedAt = receipt?.finishedAt;
      return [{
        id: `job:${job.id}`, kind: "jobFailure", title: job.title,
        sourcePath: job.plistPath,
        waitingSince: finishedAt == null ? job.lastRunAt : new Date(finishedAt * 1000).toISOString(),
        detail: { exitCode, errorCode: processOutcome && processOutcome !== "exited" ? processOutcome : "job_failed" },
        open: { mode: "jobs", jobId: job.id },
      }];
    }),
    vaultProposal: async () => (await vmemProposalList(workPath)).map((proposal) => ({
      id: `vaultProposal:${proposal.vault}:${proposal.id}`,
      kind: "vaultProposal",
      title: proposal.path.split(/[\\/]/).at(-1)?.replace(/\.md$/i, "") || proposal.id,
      sourcePath: proposal.path,
      waitingSince: proposal.createdAt,
      open: { mode: "vaultProposal", vaultId: proposal.vault, proposalId: proposal.id },
    })),
  };

  await Promise.all(sources.map(async (source) => {
    let result: ReviewSourceResult;
    try {
      result = source === "runs"
        ? await loadRunReviews(workPath)
        : source === "ajob" ? await loadAjobReviews(workPath)
        : { status: "ready", items: await loaders[source]() };
    } catch (error) {
      result = { status: "error", message: error instanceof Error ? error.message : String(error) };
    }
    onSourceResult(source, result);
  }));
}

async function loadAjobReviews(workPath: string): Promise<ReadyReviewSource> {
  const { jobs, panel } = await ajobJobList(workPath);
  return {
    status: "ready",
    registeredJobs: jobs.filter((job) => job.registered).map((job) => job.id),
    items: jobs.flatMap(({ id, failure }) => failure ? [{
      id: `ajob:${id}`, kind: "jobFailure", title: id, sourcePath: null,
      waitingSince: failure.finishedAt === null ? null : new Date(failure.finishedAt * 1000).toISOString(),
      detail: { exitCode: failure.exitCode, errorCode: failure.outcome },
      open: panel ? { mode: "ajob", jobId: id, workspaceId: panel } : null,
    }] : []),
  };
}

/** The status line for an `ajob` fault. It never carries tool output or a path. */
export function ajobErrorKey(message: string) {
  if (message.startsWith("ajob_missing:")) return "reviewQueue.ajobMissing";
  if (message.startsWith("ajob_too_old:")) return "reviewQueue.ajobTooOld";
  return "reviewQueue.ajobFailed";
}

async function loadRunReviews(workPath: string): Promise<ReadyReviewSource> {
  const { records, issues } = await listAiMissionsWithIssues();
  const missions = trackedMissionSnapshot(records);
  const cleared = readClearedRunIds(clearedSkillRunsKey(workPath));
  const items: ReviewItem[] = missions.filter((mission) => isTrackedAgentMission(mission) && mission.status === "failed"
    && mission.metadata?.workspacePath === workPath && !cleared.has(mission.id)).map((mission) => {
    const metadata = mission.metadata;
    const errorCode = metadata && "errorCode" in metadata && typeof metadata.errorCode === "string"
      ? metadata.errorCode : "run_failed";
    return {
      id: `run:${mission.id}`, kind: "runFailure", title: skillRunView(mission).skillName,
      sourcePath: mission.outputLogPath, waitingSince: mission.lastOutputAt,
      detail: { exitCode: mission.exitCode, errorCode },
      open: { mode: "runs", invocationId: mission.id },
    };
  });
  return { status: "ready", items, ...(issues.length > 0 ? { missionIssues: issues } : {}) };
}

export function compareReviewItems(left: ReviewItem, right: ReviewItem): number {
  const leftTime = Date.parse(left.waitingSince ?? "");
  const rightTime = Date.parse(right.waitingSince ?? "");
  const byWaitingTime = (Number.isFinite(leftTime) ? leftTime : Infinity)
    - (Number.isFinite(rightTime) ? rightTime : Infinity);
  return byWaitingTime || left.id.localeCompare(right.id);
}

export async function loadReviewFailureLog(workPath: string, target: ReviewTarget): Promise<string[]> {
  if (target.mode === "runs") return (await readAiMissionLog(target.invocationId, 8)).lines;
  if (target.mode !== "jobs") return [];

  const { stdout, stderr } = await jobsReadLog(workPath, target.jobId);
  return [stdout, stderr].flatMap((stream) => stream.trimEnd().split(/\r?\n/).filter(Boolean).slice(-4));
}
