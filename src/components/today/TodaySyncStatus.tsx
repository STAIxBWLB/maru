// Maru Today — Execute panel section: Google Tasks integration outbox, plus
// the web-action receipts the Maru web app commits for the desktop to apply.
// Lists outbox records with per-row op + status badges (icon + text, never
// color-only), attempts, and last-error tooltips. Every control sends only the
// requests it names (#782): Retry sends its row, and "Refresh all" and applying
// web actions send the rows of the list the person confirmed. For the web
// actions the question comes after they are applied, and lists only their
// requests. Applying is a deliberate, separate button: it never commits or
// pushes, so the resulting working-tree changes ride the user's normal Git
// Sync. What a run did is kept per workspace in
// todaySyncStore; a request that the last run names shows the answer of that
// run, not a guess from its stored status. Renders nothing when the outbox and the pending
// receipts are empty and no result is shown; problem rows, pending receipts,
// a failed read of the outbox and a file in it that cannot be read surface as
// badges on the collapsed header.

import {
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  CloudDownload,
  Loader2,
  RefreshCw,
  TriangleAlert,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import { ipcErrorMessage } from "../../lib/ipcError";
import type {
  OutboxListing,
  OutboxRecord,
  OutboxStatus,
  UnfinishedRequest,
  WebActionSummary,
} from "../../lib/today";
import {
  isExternalReconciliation,
  isInsertUnconfirmed,
  readTaskIntegrations,
  taskIntegrationsDrain,
  webActionRepairTaskListLinkage,
  webActionsApply,
  webActionsImportTop,
  webActionsScan,
} from "../../lib/today";
import {
  claimSync,
  finishSyncRun,
  followRequests,
  nextRead,
  releaseSync,
  startSyncRun,
  type SyncRun,
  updateSync,
  useSyncState,
} from "../../lib/todaySyncStore";
import { refreshIds, TodaySyncRefreshDialog } from "./TodaySyncRefreshDialog";
import { useToday } from "./todayContext";

const PROBLEM_STATUSES: ReadonlySet<OutboxStatus> = new Set(["retryNeeded", "authBlocked"]);

// Ordinary retry is disabled while the provider task id is unverified; a known
// id keeps retry available.
function ordinaryRetryBlocked(record: OutboxRecord): boolean {
  return isExternalReconciliation(record) && !record.googleTaskId.trim();
}

/** The line Maru leaves in the note of an insert, and the field for the ID
 *  (today_outbox/send_gate.rs). */
function insertNames(record: OutboxRecord): { line: string; field: string } {
  return record.op === "calendarUpsert"
    ? { line: `calendarEventInsert: ${record.id}`, field: "calendarEventId" }
    : { line: `googleTaskInsert: ${record.id}`, field: "googleTaskId" };
}

/** One error of a run can join several, one below the other (today_outbox.rs). */
function saysAll(error: string | undefined, text: string): boolean {
  return `\n${error ?? ""}\n`.includes(`\n${text}\n`);
}

/** The messages of a run, with the notes that share one. */
function reasonLines(entries: UnfinishedRequest[], error: string | undefined) {
  const lines = new Map<string, string[]>();
  for (const { state, reason, relPath, signInRequired } of entries) {
    // The sign-in notice and the error line of the run say these.
    if (!reason || signInRequired || (state === "notSent" && saysAll(error, reason))) continue;
    lines.set(reason, [...(lines.get(reason) ?? []), relPath]);
  }
  return Array.from(lines, ([reason, notes]) => ({ reason, note: notes.join(", ") }));
}

/** File stem of the task note path (no directory, no extension). */
function taskStem(taskPath: string): string {
  const fileName = taskPath.split("/").pop() ?? taskPath;
  return fileName.replace(/\.md$/i, "");
}

/** Badge vocabulary: only a request that is being sent reads as "syncing". */
function badgeStatus(status: OutboxStatus): Exclude<OutboxStatus, "prepared" | "ready"> | "waiting" {
  return status === "prepared" || status === "ready" ? "waiting" : status;
}

function StatusBadge({ status, labelOverride }: { status: OutboxStatus; labelOverride?: string }) {
  const { t } = useTranslation();
  const badge = badgeStatus(status);
  const warn = badge === "retryNeeded" || badge === "authBlocked" || Boolean(labelOverride);
  return (
    <span className={warn ? "today-sync-badge warn" : "today-sync-badge"} role="status">
      {badge === "syncing" && !labelOverride ? (
        <Loader2 size={12} strokeWidth={1.9} className="today-spin" aria-hidden="true" />
      ) : badge === "synced" && !labelOverride ? (
        <Check size={12} strokeWidth={2.2} aria-hidden="true" />
      ) : badge === "waiting" && !labelOverride ? (
        <Clock size={12} strokeWidth={1.9} aria-hidden="true" />
      ) : (
        <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
      )}
      {labelOverride ?? t(`today.sync.status.${badge}`)}
    </span>
  );
}

/** Keep the local affordance as narrow as the Rust guard. This is only a
 * discoverability check; the command always re-validates every condition. */
function hasUnusableTaskList(record: OutboxRecord) {
  return (
    record.taskListRefused === true &&
    record.op === "upsert" &&
    PROBLEM_STATUSES.has(record.status) &&
    !record.googleTaskId.trim() &&
    Boolean(record.webActionId?.trim()) &&
    Boolean(record.recordRevision?.trim()) &&
    // Google may already have this item; a repair would insert it again.
    !ordinaryRetryBlocked(record)
  );
}

const isUnsent = (record: OutboxRecord) => record.status !== "synced";

interface SendQuestion {
  control: "refresh" | "apply";
  records: OutboxRecord[];
}

/** A new instance per workspace: lists, late reads and the open question of
 *  another workspace never reach this one. */
export function TodaySyncStatus() {
  const { workPath } = useToday();
  return <WorkspaceSyncStatus key={workPath ?? ""} />;
}

function WorkspaceSyncStatus() {
  const { t } = useTranslation();
  const {
    workPath,
    gwsBinary,
    defaultTaskList,
    taskListFromWorkspace,
    snapshot,
    reload,
    settings,
    refreshEpoch,
  } = useToday();
  const topLaneSize = settings.topLaneSize;
  const logicalDay = snapshot?.logicalDay ?? null;

  const [records, setRecords] = useState<OutboxRecord[]>([]);
  const [webActions, setWebActions] = useState<WebActionSummary[]>([]);
  /** True when the day plan's Top lane differs from the snapshot's, i.e. the
   *  web rewrote it. A Top-3 reorder carries no action receipt, so this is the
   *  only signal that there is web work to apply. */
  const [topPending, setTopPending] = useState(false);
  const [topTruncated, setTopTruncated] = useState(0);
  /** Files of the outbox that cannot be read. Their requests are in no list. */
  const [unreadable, setUnreadable] = useState<OutboxListing["unreadable"]>([]);
  const [unchecked, setUnchecked] = useState<string>();
  /** The last read of the requests failed: what is on screen can be old, or missing. */
  const [listError, setListError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(false);
  /** The open question, with the requests it lists. */
  const [question, setQuestion] = useState<SendQuestion | null>(null);
  const { busy, changes, run, webOutcome, topProblem, repairResult, listProblem } =
    useSyncState(workPath);

  // A read that was overtaken by a later one must not replace its answer.
  const readSeq = useRef(0);
  const loadSeq = useRef(0);
  /** Counts the folds of the section: a list asked for before one asks nothing. */
  const folds = useRef(0);

  /** The requests. When they cannot be read, the last known list stays. */
  const readRequests = useCallback(async (): Promise<OutboxListing> => {
    if (!workPath) return { records: [], unreadable: [] };
    const seq = ++readSeq.current;
    const read = nextRead();
    try {
      const current = await readTaskIntegrations(workPath);
      if (seq === readSeq.current) {
        setRecords(current.records);
        setUnreadable(current.unreadable);
        setUnchecked(current.unchecked);
        setListError(null);
        followRequests(workPath, current, read);
      }
      return current;
    } catch (reason) {
      if (seq === readSeq.current) setListError(ipcErrorMessage(reason));
      throw reason;
    }
  }, [workPath]);

  const load = useCallback(async () => {
    if (!workPath) return;
    const seq = ++loadSeq.current;
    const overtaken = () => seq !== loadSeq.current;
    await readRequests().catch(() => {});
    try {
      const actions = await webActionsScan(workPath);
      if (!overtaken()) setWebActions(actions);
    } catch {
      // A failed scan keeps the last known receipts.
    }
    let preview = { changed: false, truncated: 0 };
    try {
      if (logicalDay) preview = await webActionsImportTop(workPath, logicalDay, true, topLaneSize);
    } catch {
      // Without a preview there is nothing to offer.
    }
    if (overtaken()) return;
    setTopPending(preview.changed);
    setTopTruncated(preview.truncated);
  }, [workPath, logicalDay, topLaneSize, readRequests]);

  // Also after each run, whichever panel started it, each queued request, and each
  // reload of the day, which settles the requests that an earlier run left open.
  useEffect(() => {
    void load();
  }, [load, changes, refreshEpoch]);

  /** What the last run says about each request, unless a later sync changed it. */
  const entries = useMemo(() => {
    const live = run?.unfinished.filter(({ id }) => run.later?.[id] !== null) ?? [];
    return new Map(live.map((entry) => [entry.id, entry]));
  }, [run]);

  const problemCount = useMemo(
    () =>
      records.filter((record) => PROBLEM_STATUSES.has(record.status) || entries.has(record.id))
        .length,
    [records, entries],
  );

  /** How the list has a request, for a run that was rejected and says nothing. */
  const rowState = (id: string): Pick<UnfinishedRequest, "updatedAt" | "attempts"> => {
    const row = records.find((record) => record.id === id);
    return { updatedAt: row?.updatedAt, attempts: row?.attempts };
  };

  /** Send these requests and no other. */
  const send = async (control: SyncRun["control"], ids: string[]): Promise<SyncRun> => {
    const at = new Date().toISOString();
    const nothing = { control, at, refused: [], drained: 0, unfinished: [] };
    try {
      const outcome = await taskIntegrationsDrain(workPath!, at, gwsBinary, ids);
      return {
        ...nothing,
        error: outcome.error,
        lockProblem: outcome.lockProblem,
        refused: outcome.refused ?? [],
        drained: outcome.drained,
        unfinished: outcome.unfinished ?? [],
      };
    } catch (reason) {
      // Maru rejects the call only when it sent nothing.
      const error = ipcErrorMessage(reason);
      const unfinished = ids.map((id) => ({
        ...rowState(id),
        id,
        relPath: "",
        state: "notSent" as const,
        reason: error,
        signInRequired: false,
      }));
      return { ...nothing, error, unfinished };
    }
  };

  /** Per-row recovery: Rust sends this row whatever its next try. */
  const retryRecord = async (id: string) => {
    if (!workPath || !startSyncRun(workPath)) return;
    finishSyncRun(workPath, { run: await send("retry", [id]) });
  };

  /** Local-only repair. A successful repair deliberately stops before Retry:
   * only the person sends the request. */
  const repairTaskListLinkage = async (record: OutboxRecord) => {
    const taskListId = defaultTaskList?.trim();
    if (!workPath || !taskListId || !startSyncRun(workPath)) return;
    try {
      await webActionRepairTaskListLinkage(workPath, record, taskListId);
      finishSyncRun(workPath, { repairResult: "success" });
    } catch (err) {
      finishSyncRun(workPath, { repairResult: { error: ipcErrorMessage(err) } });
    }
  };

  /** Folding the section answers "no", also to a list that is still being read. */
  const ask = (next: SendQuestion, foldsBefore: number) => {
    if (folds.current === foldsBefore) setQuestion(next);
  };

  /** List what waits and ask. Nothing is written or sent before the answer, and
   *  the last result stays until a new one replaces it. */
  const askRefresh = async () => {
    if (!workPath || !claimSync(workPath)) return;
    const asked = folds.current;
    const waiting = await readRequests().then(({ records }) => records.filter(isUnsent), () => null);
    releaseSync(workPath);
    if (waiting) updateSync(workPath, { listProblem: null });
    if (waiting?.length) ask({ control: "refresh", records: waiting }, asked);
    else if (waiting && startSyncRun(workPath)) {
      const at = new Date().toISOString();
      finishSyncRun(workPath, {
        run: { control: "refresh", at, refused: [], drained: 0, unfinished: [] },
      });
    }
  };

  const confirmSend = async ({ control, records: listed }: SendQuestion) => {
    setQuestion(null);
    if (!workPath || !startSyncRun(workPath)) return;
    // What the apply did stays beside the result of its requests.
    if (control === "apply") updateSync(workPath, { webOutcome, topProblem });
    finishSyncRun(workPath, { run: await send(control, refreshIds(listed)) });
  };

  /**
   * One "apply what came from the web" action: the pending action receipts,
   * then the web-selected Top 3 back into the day snapshot. The requests that
   * the actions queued are listed and sent only after a yes; without one they
   * wait for "Refresh all". Never commits or pushes.
   */
  const applyWebActions = async () => {
    if (!workPath || !startSyncRun(workPath)) return;
    const at = new Date().toISOString();
    const asked = folds.current;
    let failed: SyncRun | null = null;
    updateSync(workPath, { listProblem: null });
    let queued: string[] = [];
    const notListed = new Set<string>();
    try {
      const outcome = await webActionsApply(workPath, at, defaultTaskList);
      updateSync(workPath, { webOutcome: outcome });
      queued = outcome.outboxIds;
      if (outcome.listProblem) notListed.add(outcome.listProblem);
    } catch (reason) {
      const error = ipcErrorMessage(reason);
      failed = {
        control: "apply", at, error, applyStopped: true, refused: [], drained: 0, unfinished: [],
      };
    }
    if (logicalDay) {
      try {
        const top = await webActionsImportTop(workPath, logicalDay, false, topLaneSize);
        if (top.reason === "conflict") updateSync(workPath, { topProblem: "conflict" });
        if (top.changed) void reload();
      } catch (reason) {
        // A failed import leaves the snapshot untouched by construction.
        updateSync(workPath, { topProblem: { reason: ipcErrorMessage(reason) } });
      }
    }
    let listed: OutboxRecord[] = [];
    try {
      if (queued.length) {
        const { records: current, unreadable: files } = await readRequests();
        listed = current.filter((record) => queued.includes(record.id) && isUnsent(record));
        const missing = queued.filter((id) => !current.some((record) => record.id === id));
        for (const id of missing) {
          notListed.add(
            files.find(({ file }) => file.split(/[\\/]/).pop() === `${id}.json`)?.reason ??
              `The request file ${id}.json is not in the list.`,
          );
        }
      }
    } catch (reason) {
      notListed.add(ipcErrorMessage(reason));
    }
    if (notListed.size) updateSync(workPath, { listProblem: [...notListed].join("\n") });
    finishSyncRun(workPath, { run: failed });
    if (listed.length) ask({ control: "apply", records: listed }, asked);
  };

  const webPending = webActions.length > 0 || topPending;

  // Keep rendering while a result is on screen: applying the last receipt can
  // empty every list, and the outcome is the only confirmation the user gets
  // that the working tree changed and still needs Git Sync.
  if (
    records.length === 0 &&
    unreadable.length === 0 &&
    !webPending &&
    webOutcome === null &&
    run === null &&
    topTruncated === 0 &&
    topProblem === null &&
    repairResult === null &&
    listProblem === null &&
    listError === null
  ) {
    return null;
  }

  const live = [...entries.values()];
  const reasons = reasonLines(live, run?.error);
  const unexplained = live.filter((entry) => !entry.reason && !entry.signInRequired).length;
  // A request that names an error says it with its note.
  const errorLines = (run?.error?.split("\n") ?? []).filter(
    (line) => !reasons.some(({ reason }) => reason.includes(line)),
  );
  // Several lines can share one cause: the line about the interrupted request names
  // it, or else the first of these.
  const cause = run?.lockProblem;
  const names = (text?: string) => Boolean(cause && text?.includes(cause));
  const naming = [unchecked, ...errorLines].some(names)
    ? null
    : reasons.find(({ reason }) => names(reason));
  const problems = reasons.map((line) =>
    line === naming || !names(line.reason)
      ? line
      : { ...line, reason: line.reason.replace(`${cause}. `, "") },
  );
  const succeeded =
    run !== null && run.error === undefined && !run.unfinished.length && !run.refused.length;

  return (
    <section className="today-sync-status" aria-label={t("today.sync.title")}>
      <button
        type="button"
        className="today-sync-status-header"
        aria-expanded={expanded}
        onClick={() => {
          if (expanded) folds.current += 1;
          setExpanded(!expanded);
          setQuestion(null);
        }}
      >
        <span className="today-sync-status-title">{t("today.sync.title")}</span>
        {webPending ? (
          <span className="today-sync-status-count neutral">
            <CloudDownload size={11} strokeWidth={1.9} aria-hidden="true" />
            {webActions.length > 0
              ? t("today.sync.web.pendingCount", { count: webActions.length })
              : t("today.sync.web.topPendingCount")}
          </span>
        ) : null}
        {problemCount > 0 ? (
          <span className="today-sync-status-count">
            <TriangleAlert size={11} strokeWidth={1.9} aria-hidden="true" />
            {t("today.sync.problemCount", { count: problemCount })}
          </span>
        ) : null}
        {listError !== null || unreadable.length > 0 || unchecked ? (
          <span className="today-sync-status-count">
            <TriangleAlert size={11} strokeWidth={1.9} aria-hidden="true" />
            {t(
              listError !== null || unreadable.length > 0
                ? "today.sync.unreadable"
                : "today.sync.notChecked",
            )}
          </span>
        ) : null}
        {expanded ? (
          <ChevronUp size={13} strokeWidth={1.9} aria-hidden="true" />
        ) : (
          <ChevronDown size={13} strokeWidth={1.9} aria-hidden="true" />
        )}
      </button>
      {expanded ? (
        <div className="today-sync-status-body">
          {webPending ? (
            <div className="today-sync-web">
              <span className="today-sync-web-summary">
                {webActions.length > 0
                  ? t("today.sync.web.pending", { count: webActions.length })
                  : t("today.sync.web.topPending")}
              </span>
              <button
                type="button"
                className="today-panel-link"
                disabled={busy}
                onClick={() => void applyWebActions()}
              >
                <CloudDownload size={12} strokeWidth={1.9} aria-hidden="true" />
                {t("today.sync.web.apply")}
              </button>
            </div>
          ) : null}
          {topTruncated > 0 ? (
            <p className="today-sync-web-result" role="status">
              {t("today.sync.web.topTruncated", {
                count: topTruncated,
                lane: topLaneSize,
              })}
            </p>
          ) : null}
          {webOutcome ? (
            <p className="today-sync-web-result" role="status">
              {t("today.sync.web.result", {
                applied: webOutcome.applied,
                skipped: webOutcome.skipped,
                stale: webOutcome.stale,
                invalid: webOutcome.invalid,
              })}
            </p>
          ) : null}
          {topProblem !== null ? (
            <p className="today-sync-web-result" role="alert">
              {topProblem === "conflict"
                ? t("today.sync.web.topConflict")
                : t("today.sync.web.topFailed", topProblem)}
            </p>
          ) : null}
          {listProblem !== null ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.web.notListed", { reason: listProblem })}
            </p>
          ) : null}
          {listError !== null ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.listUnreadable", { reason: listError })}
            </p>
          ) : null}
          {unreadable.map((entry) => (
            <p key={entry.file} className="today-sync-web-result" role="alert">
              {t("today.sync.fileUnreadable", entry)}
            </p>
          ))}
          {unchecked && !saysAll(run?.error, unchecked) ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.unchecked", { reason: unchecked })}
            </p>
          ) : null}
          <div className="today-sync-status-toolbar">
            <button
              type="button"
              className="today-panel-link"
              disabled={busy}
              onClick={() => void askRefresh()}
            >
              <RefreshCw size={12} strokeWidth={1.9} aria-hidden="true" />
              {t("today.sync.refresh")}
            </button>
          </div>
          <ul className="today-sync-status-list" aria-live="polite">
            {records.map((record) => {
              // What another process does with the request now, the row says itself.
              const said = entries.get(record.id);
              const entry = said?.otherSync || run?.later?.[record.id] ? undefined : said;
              const problem = PROBLEM_STATUSES.has(record.status);
              // The last run says what the row is; its stored status and text may
              // be older.
              const shown: OutboxRecord = entry
                ? { ...record, status: "authBlocked", lastError: entry.reason }
                : record;
              const unverified = isExternalReconciliation(shown);
              // Either text means that Google may have the item, so neither
              // control may send it again.
              const unconfirmed = [shown, record].find(ordinaryRetryBlocked);
              const defaultList = defaultTaskList?.trim();
              const refusedList = !unconfirmed && hasUnusableTaskList(record);
              const badList = refusedList && Boolean(defaultList);
              // The request keeps the list of its last call, so the default can
              // be the one that Google refused.
              const sameList = badList && record.googleTaskListId?.trim() === defaultList;
              // After a repair the refusal is about the list before it. A record of
              // an older version does not say if that happened.
              const repairable = badList && !sameList && record.listRepaired === false;
              const retryFirst = refusedList && record.listRepaired == null;
              const signIn = entry
                ? entry.signInRequired
                : record.status === "authBlocked" && record.signInRequired !== false;
              const requestFailed = entry
                ? entry.state === "failed" && !signIn
                : record.status === "authBlocked" && !signIn;
              const label = unverified
                ? "verifyExternal"
                : requestFailed
                  ? "requestFailed"
                  : entry
                    ? signIn
                      ? "authBlocked"
                      : "notSent"
                    : null;
              return (
                <li
                  key={record.id}
                  className="today-sync-status-row"
                  // While a request is sent, the text is only for a crash.
                  title={
                    (entry || record.status !== "syncing" ? shown.lastError : null) || undefined
                  }
                >
                  <span className="today-sync-status-task">{taskStem(record.taskPath)}</span>
                  <span className="today-sync-status-op">{t(`today.sync.op.${record.op}`)}</span>
                  <StatusBadge
                    status={record.status}
                    labelOverride={label ? t(`today.sync.status.${label}`) : undefined}
                  />
                  <span className="today-sync-status-attempts">
                    {t("today.sync.attempts", { count: record.attempts })}
                  </span>
                  {(problem || (entry && record.status !== "syncing")) && !unconfirmed ? (
                    <button
                      type="button"
                      className="today-panel-link"
                      disabled={busy}
                      onClick={() => void retryRecord(record.id)}
                    >
                      {t("today.sync.retry")}
                    </button>
                  ) : null}
                  {repairable ? (
                    <button
                      type="button"
                      className="today-panel-link"
                      disabled={busy}
                      onClick={() => void repairTaskListLinkage(record)}
                    >
                      {t("today.sync.repairTaskList")}
                    </button>
                  ) : null}
                  {!unverified && !unconfirmed && (signIn || requestFailed) ? (
                    <p className="today-sync-status-hint">
                      {t(signIn ? "today.sync.authHint" : "today.sync.requestFailedHint")}
                    </p>
                  ) : null}
                  {unconfirmed ? (
                    <p className="today-sync-status-hint">
                      {isInsertUnconfirmed(unconfirmed)
                        ? t("today.sync.unconfirmedInsertHint", insertNames(record))
                        : t("today.sync.verifyExternalHint")}
                    </p>
                  ) : null}
                  {repairable ? (
                    <p className="today-sync-status-hint">{t("today.sync.repairTaskListHint")}</p>
                  ) : null}
                  {sameList ? (
                    <p className="today-sync-status-hint">
                      {t(
                        taskListFromWorkspace
                          ? "today.sync.sameTaskListWorkspaceHint"
                          : "today.sync.sameTaskListHint",
                      )}
                    </p>
                  ) : null}
                  {retryFirst ? (
                    <p className="today-sync-status-hint">{t("today.sync.retryTaskListHint")}</p>
                  ) : null}
                </li>
              );
            })}
          </ul>
          {repairResult ? (
            <p
              className="today-sync-web-result"
              role={repairResult === "success" ? "status" : "alert"}
            >
              {repairResult === "success"
                ? t("today.sync.repairTaskListSuccess")
                : t("today.sync.repairTaskListError", { reason: repairResult.error })}
            </p>
          ) : null}
          {run && errorLines.length > 0 ? (
            <p className="today-sync-web-result" role="alert">
              {t(run.applyStopped ? "today.sync.applyFailed" : "today.sync.failed", {
                reason: errorLines.join("\n"),
              })}
            </p>
          ) : null}
          {live.some((entry) => entry.signInRequired) ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.authHint")}
            </p>
          ) : null}
          {problems.map((item) => (
            <p key={item.reason} className="today-sync-web-result" role="alert">
              {t("today.sync.notSent", item)}
            </p>
          ))}
          {run?.refused.map((item, index) => (
            <p key={index} className="today-sync-web-result" role="alert">
              {t("today.sync.refused", { note: item.relPath, reason: item.reason })}
            </p>
          ))}
          {unexplained > 0 ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.unfinished", { count: unexplained })}
            </p>
          ) : null}
          {succeeded ? (
            <p className="today-sync-web-result" role="status">
              {run.control === "retry"
                ? t("today.sync.retrySuccess")
                : run.drained
                  ? t("today.sync.refreshDone", { count: run.drained })
                  : t("today.sync.refreshNothing")}
            </p>
          ) : null}
        </div>
      ) : null}
      {question ? (
        <TodaySyncRefreshDialog
          records={question.records}
          applied={question.control === "apply"}
          listProblem={listProblem}
          onCancel={() => setQuestion(null)}
          onConfirm={() => void confirmSend(question)}
        />
      ) : null}
    </section>
  );
}
