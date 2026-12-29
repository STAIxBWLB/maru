// Maru Today — Execute panel section: Google Tasks integration outbox, plus
// the web-action receipts the Maru web app commits for the desktop to apply.
// Lists outbox records with per-row op + status badges (icon + text, never
// color-only), attempts, and last-error tooltips. Every control sends only the
// requests it names (#782): Retry sends its row, "Refresh all" sends the rows
// of the list the person confirmed, and applying web actions sends the requests
// of the actions it applied. Applying is a deliberate, separate button: it
// never commits or pushes, so the resulting working-tree changes ride the
// user's normal Git Sync. Renders nothing when the outbox and the pending
// receipts are read and empty and no result is shown; problem rows, pending
// receipts and a failed read surface as badges on the collapsed header.

import {
  Check,
  ChevronDown,
  ChevronUp,
  CloudDownload,
  Loader2,
  RefreshCw,
  TriangleAlert,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import { ipcErrorMessage } from "../../lib/ipcError";
import type {
  OutboxRecord,
  RefusedInsert,
  OutboxStatus,
  WebActionSummary,
  WebActionsOutcome,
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
import { refreshIds, TodaySyncRefreshDialog } from "./TodaySyncRefreshDialog";
import { useToday } from "./todayContext";

const PROBLEM_STATUSES: ReadonlySet<OutboxStatus> = new Set(["retryNeeded", "authBlocked"]);

// Ordinary retry is disabled while the provider task id is unverified; a known
// id keeps retry available.
function ordinaryRetryBlocked(record: OutboxRecord): boolean {
  return isExternalReconciliation(record) && !record.googleTaskId.trim();
}

/** The line Maru leaves in the note of an insert (today_outbox/send_gate.rs). */
function insertLine(record: OutboxRecord): string {
  const key = record.op === "calendarUpsert" ? "calendarEventInsert" : "googleTaskInsert";
  return `${key}: ${record.id}`;
}

/** File stem of the task note path (no directory, no extension). */
function taskStem(taskPath: string): string {
  const fileName = taskPath.split("/").pop() ?? taskPath;
  return fileName.replace(/\.md$/i, "");
}

/** Badge vocabulary: in-flight states all read as "syncing". */
function badgeStatus(status: OutboxStatus): "syncing" | "synced" | "retryNeeded" | "authBlocked" {
  switch (status) {
    case "synced":
      return "synced";
    case "retryNeeded":
      return "retryNeeded";
    case "authBlocked":
      return "authBlocked";
    default:
      return "syncing";
  }
}

function StatusBadge({ status, labelOverride }: { status: OutboxStatus; labelOverride?: string }) {
  const { t } = useTranslation();
  const badge = badgeStatus(status);
  const warn = badge === "retryNeeded" || badge === "authBlocked" || Boolean(labelOverride);
  return (
    <span className={warn ? "today-sync-badge warn" : "today-sync-badge"} role="status">
      {badge === "syncing" ? (
        <Loader2 size={12} strokeWidth={1.9} className="today-spin" aria-hidden="true" />
      ) : badge === "synced" && !labelOverride ? (
        <Check size={12} strokeWidth={2.2} aria-hidden="true" />
      ) : (
        <TriangleAlert size={12} strokeWidth={1.9} aria-hidden="true" />
      )}
      {labelOverride ?? t(`today.sync.status.${badge}`)}
    </span>
  );
}

/** Keep the local affordance as narrow as the Rust guard. This is only a
 * discoverability check; the command always re-validates every condition. */
function canRepairTaskListLinkage(record: OutboxRecord, defaultTaskList: string | null | undefined) {
  const list = defaultTaskList?.trim();
  if (
    !list ||
    record.op !== "upsert" ||
    record.status !== "authBlocked" ||
    Boolean(record.googleTaskId.trim()) ||
    !record.webActionId?.trim() ||
    !record.recordRevision?.trim() ||
    // Google may already have this item; a repair would insert it again.
    ordinaryRetryBlocked(record)
  ) {
    return false;
  }
  if (!record.googleTaskListId?.trim()) return true;
  const error = record.lastError?.toLowerCase() ?? "";
  return (
    error.includes("invalid task list") ||
    error.includes("invalid tasklist") ||
    error.includes("task list not found") ||
    error.includes("tasklist not found")
  );
}

/** What the last run did, for the message lines below the list. */
interface RunResult {
  control: "retry" | "refresh" | "apply";
  /** The run stopped with this error. */
  error?: string;
  /** The error came from the apply: nothing was sent, and some web changes may
   *  be applied already. */
  applyFailed?: boolean;
  signInRequired?: boolean;
  /** Chosen requests that were not sent, or failed. */
  problems?: { note: string; reason: string }[];
  /** Why this run held or failed a request, by ID. A hold is not saved, so the
   *  row can still carry the error of an earlier run. */
  reasons?: Record<string, string>;
  /** New items Google refused for good: their rows are gone after the reload. */
  refused?: RefusedInsert[];
  drained?: number;
  /** Requests that failed or are held, with or without a reason above. */
  unfinished?: number;
}

/** A new instance per workspace: results and late answers of another workspace
 *  never reach this one. */
export function TodaySyncStatus() {
  const { workPath } = useToday();
  return <WorkspaceSyncStatus key={workPath ?? ""} />;
}

function WorkspaceSyncStatus() {
  const { t } = useTranslation();
  const { workPath, gwsBinary, defaultTaskList, snapshot, reload, settings } = useToday();
  const topLaneSize = settings.topLaneSize;
  const logicalDay = snapshot?.logicalDay ?? null;

  const [records, setRecords] = useState<OutboxRecord[]>([]);
  const [webActions, setWebActions] = useState<WebActionSummary[]>([]);
  const [webOutcome, setWebOutcome] = useState<WebActionsOutcome | null>(null);
  /** True when the day plan's Top lane differs from the snapshot's, i.e. the
   *  web rewrote it. A Top-3 reorder carries no action receipt, so this is the
   *  only signal that there is web work to apply. */
  const [topPending, setTopPending] = useState(false);
  const [topTruncated, setTopTruncated] = useState(0);
  /** The apply could not take over the Top lane of the web. */
  const [topError, setTopError] = useState<string | null>(null);
  /** The last read failed: what is on screen can be old, or missing. */
  const [listError, setListError] = useState<string | null>(null);
  const [webError, setWebError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [repairResult, setRepairResult] = useState<"success" | "error" | null>(null);
  const [run, setRun] = useState<RunResult | null>(null);
  /** The requests listed in the open "Refresh all" question. */
  const [refreshList, setRefreshList] = useState<OutboxRecord[] | null>(null);
  // State updates do not disable a button until React commits. Keep the
  // provider boundary single-flight across rapid clicks in that short window.
  const busyRef = useRef(false);
  const shownRef = useRef(false);
  useEffect(() => {
    shownRef.current = true;
    return () => {
      shownRef.current = false;
    };
  }, []);

  const load = useCallback(async (): Promise<OutboxRecord[]> => {
    if (!workPath) return [];
    let current: OutboxRecord[] = [];
    try {
      current = await readTaskIntegrations(workPath);
      setRecords(current);
      setListError(null);
    } catch (reason) {
      // Keep the last known list; the next action retries the load.
      setListError(ipcErrorMessage(reason));
    }
    let webFailure: string | null = null;
    try {
      setWebActions(await webActionsScan(workPath));
    } catch (reason) {
      // Same: a failed scan keeps the last known receipts.
      webFailure = ipcErrorMessage(reason);
    }
    if (!logicalDay) {
      setTopPending(false);
      setTopTruncated(0);
      setWebError(webFailure);
      return current;
    }
    try {
      const preview = await webActionsImportTop(workPath, logicalDay, true, topLaneSize);
      setTopPending(preview.changed);
      setTopTruncated(preview.truncated);
    } catch (reason) {
      setTopPending(false);
      setTopTruncated(0);
      webFailure ??= ipcErrorMessage(reason);
    }
    setWebError(webFailure);
    return current;
  }, [workPath, logicalDay, topLaneSize]);

  useEffect(() => {
    void load();
  }, [load]);

  const problemCount = useMemo(
    () => records.filter((record) => PROBLEM_STATUSES.has(record.status)).length,
    [records],
  );

  /** Single-flight for every control. */
  const claim = () => {
    if (!workPath || busyRef.current) return false;
    busyRef.current = true;
    setBusy(true);
    return true;
  };
  const clearResult = () => {
    setRun(null);
    setRepairResult(null);
    setWebOutcome(null);
    setTopError(null);
  };
  /** A new run clears the last result. */
  const start = () => {
    if (!claim()) return false;
    clearResult();
    return true;
  };
  const finish = () => {
    busyRef.current = false;
    setBusy(false);
  };

  /** Send these requests and no other. `show` says what happened. */
  const send = async (
    control: RunResult["control"],
    ids: string[],
  ): Promise<{ result: RunResult; reasons: Record<string, string> }> => {
    try {
      const outcome = await taskIntegrationsDrain(
        workPath!,
        new Date().toISOString(),
        gwsBinary,
        ids,
      );
      return {
        result: {
          control,
          signInRequired: outcome.signInRequired,
          refused: outcome.refused,
          drained: outcome.drained,
          unfinished: outcome.failed + outcome.blocked,
        },
        reasons: outcome.blockedReasons ?? {},
      };
    } catch (reason) {
      return { result: { control, error: ipcErrorMessage(reason) }, reasons: {} };
    }
  };

  /** Reload, then show the result with the reason of each chosen request that
   *  was not sent or failed. */
  const show = async (
    { result, reasons }: Awaited<ReturnType<typeof send>>,
    ids: string[],
  ) => {
    const current = await load();
    const problems = ids.flatMap((id) => {
      const record = current.find((item) => item.id === id);
      const failed = record?.status === "retryNeeded" && result.unfinished;
      const reason = reasons[id] ?? (failed ? record.lastError : null);
      // After a failed reload the old row still names the note, but its own
      // reason can be of an earlier run.
      const known = record ?? records.find((item) => item.id === id);
      return reason ? [{ note: known?.taskPath ?? id, reason }] : [];
    });
    setRun({ ...result, problems, reasons });
  };

  /** Per-row recovery: Rust sends this row whatever its next try. */
  const retryRecord = async (id: string) => {
    if (!start()) return;
    await show(await send("retry", [id]), [id]);
    finish();
  };

  /** Local-only repair. A successful repair deliberately stops before Retry:
   * Retry is the single control that can requeue and drain the provider op. */
  const repairTaskListLinkage = async (record: OutboxRecord) => {
    const taskListId = defaultTaskList?.trim();
    if (!workPath || !taskListId || !start()) return;
    try {
      await webActionRepairTaskListLinkage(workPath, record, taskListId);
      setRepairResult("success");
    } catch {
      setRepairResult("error");
    } finally {
      await load();
      finish();
    }
  };

  /** List what waits and ask. Nothing is written or sent before the answer, and
   *  the last result stays until a new one replaces it. */
  const askRefresh = async () => {
    if (!workPath || !claim()) return;
    try {
      const current = await readTaskIntegrations(workPath);
      setRecords(current);
      setListError(null);
      const waiting = current.filter((record) => record.status !== "synced");
      if (waiting.length > 0) setRefreshList(waiting);
      else {
        clearResult();
        await show({ result: { control: "refresh" }, reasons: {} }, []);
      }
    } catch (reason) {
      clearResult();
      setRun({ control: "refresh", error: ipcErrorMessage(reason) });
    } finally {
      finish();
    }
  };

  const confirmRefresh = async (listed: OutboxRecord[]) => {
    setRefreshList(null);
    if (!start()) return;
    const ids = refreshIds(listed);
    await show(await send("refresh", ids), ids);
    finish();
  };

  /**
   * One "apply what came from the web" action: the pending action receipts,
   * then a drain of the requests they queued and no other in the same click,
   * then the web-selected Top 3 back into the day snapshot. Never commits or
   * pushes.
   */
  const applyWebActions = async () => {
    if (!workPath || !start()) return;
    let sent: Awaited<ReturnType<typeof send>> | null = null;
    let ids: string[] = [];
    try {
      const outcome = await webActionsApply(
        workPath,
        new Date().toISOString(),
        defaultTaskList,
      );
      setWebOutcome(outcome);
      ids = outcome.outboxIds;
      if (ids.length > 0) sent = await send("apply", ids);
    } catch (reason) {
      sent = {
        result: { control: "apply", error: ipcErrorMessage(reason), applyFailed: true },
        reasons: {},
      };
    }
    if (logicalDay) {
      try {
        const top = await webActionsImportTop(workPath, logicalDay, false, topLaneSize);
        setTopTruncated(top.truncated);
        // The snapshot on screen can be of another workspace by now.
        if (top.changed && shownRef.current) await reload();
      } catch (reason) {
        // A failed import leaves the snapshot untouched by construction.
        setTopError(ipcErrorMessage(reason));
      }
    }
    if (sent) await show(sent, ids);
    else await load();
    finish();
  };

  const webPending = webActions.length > 0 || topPending;

  // Keep rendering while a result is on screen: applying the last receipt can
  // empty every list, and the outcome is the only confirmation the user gets
  // that the working tree changed and still needs Git Sync.
  if (
    records.length === 0 &&
    !webPending &&
    webOutcome === null &&
    run === null &&
    topTruncated === 0 &&
    topError === null &&
    listError === null &&
    webError === null
  ) {
    return null;
  }

  const runSettled =
    run !== null &&
    run.error === undefined &&
    !run.signInRequired &&
    !run.problems?.length &&
    !run.refused?.length;

  return (
    <section className="today-sync-status" aria-label={t("today.sync.title")}>
      <button
        type="button"
        className="today-sync-status-header"
        aria-expanded={expanded}
        onClick={() => setExpanded((prev) => !prev)}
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
        {listError !== null || webError !== null ? (
          <span className="today-sync-status-count">
            <TriangleAlert size={11} strokeWidth={1.9} aria-hidden="true" />
            {t("today.sync.unreadable")}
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
          {topError !== null ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.web.topFailed", { reason: topError })}
            </p>
          ) : null}
          {webError !== null ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.web.unreadable", { reason: webError })}
            </p>
          ) : null}
          {listError !== null ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.listUnreadable", { reason: listError })}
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
              const problem = PROBLEM_STATUSES.has(record.status);
              const repairable = canRepairTaskListLinkage(record, defaultTaskList);
              const externalReconciliation = isExternalReconciliation(record);
              const retryBlocked = ordinaryRetryBlocked(record);
              const reason = problem ? run?.reasons?.[record.id] : undefined;
              // The last run held this row for a cause of its own, never for
              // the sign-in, whatever the saved error says.
              const held = Boolean(reason) && reason !== record.lastError;
              const requestFailed =
                record.status === "authBlocked" && (held || record.signInRequired === false);
              return (
                <li
                  key={record.id}
                  className="today-sync-status-row"
                  // While a request is sent, the text is only for a crash.
                  title={record.status === "syncing" ? undefined : (reason || record.lastError || undefined)}
                >
                  <span className="today-sync-status-task">{taskStem(record.taskPath)}</span>
                  <span className="today-sync-status-op">{t(`today.sync.op.${record.op}`)}</span>
                  <StatusBadge
                    status={record.status}
                    labelOverride={
                      externalReconciliation
                        ? t("today.sync.status.verifyExternal")
                        : requestFailed
                          ? t("today.sync.status.requestFailed")
                          : undefined
                    }
                  />
                  <span className="today-sync-status-attempts">
                    {t("today.sync.attempts", { count: record.attempts })}
                  </span>
                  {problem && !retryBlocked ? (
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
                  {record.status === "authBlocked" && !externalReconciliation && !held ? (
                    <p className="today-sync-status-hint">
                      {t(requestFailed ? "today.sync.requestFailedHint" : "today.sync.authHint")}
                    </p>
                  ) : null}
                  {retryBlocked ? (
                    <p className="today-sync-status-hint">
                      {isInsertUnconfirmed(record)
                        ? t("today.sync.unconfirmedInsertHint", { line: insertLine(record) })
                        : t("today.sync.verifyExternalHint")}
                    </p>
                  ) : null}
                  {repairable ? (
                    <p className="today-sync-status-hint">{t("today.sync.repairTaskListHint")}</p>
                  ) : null}
                </li>
              );
            })}
          </ul>
          {repairResult ? (
            <p className="today-sync-web-result" role="status">
              {t(
                repairResult === "success"
                  ? "today.sync.repairTaskListSuccess"
                  : "today.sync.repairTaskListError",
              )}
            </p>
          ) : null}
          {run?.error !== undefined ? (
            <p className="today-sync-web-result" role="alert">
              {t(run.applyFailed ? "today.sync.applyFailed" : "today.sync.failed", {
                reason: run.error,
              })}
            </p>
          ) : null}
          {run?.signInRequired ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.authHint")}
            </p>
          ) : null}
          {run?.problems?.map((item, index) => (
            <p key={index} className="today-sync-web-result" role="alert">
              {t("today.sync.notSent", item)}
            </p>
          ))}
          {run?.refused?.map((item, index) => (
            <p key={index} className="today-sync-web-result" role="alert">
              {t("today.sync.refused", { note: item.relPath, reason: item.reason })}
            </p>
          ))}
          {runSettled && run.unfinished ? (
            <p className="today-sync-web-result" role="alert">
              {t("today.sync.unfinished", { count: run.unfinished })}
            </p>
          ) : null}
          {runSettled && !run.unfinished && run.control !== "apply" ? (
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
      {refreshList ? (
        <TodaySyncRefreshDialog
          records={refreshList}
          onCancel={() => setRefreshList(null)}
          onConfirm={() => void confirmRefresh(refreshList)}
        />
      ) : null}
    </section>
  );
}
