import { consumeReviewTarget, useReviewTarget } from "../../lib/reviewNavigation";
// JobsTab — scheduled jobs (launchd) declared in `<work>/.maru/jobs.json`.
// Maru owns install/uninstall/start/stop/run-now plus a log tail view.

import { useCallback, useEffect, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronRight,
  Download,
  Play,
  RefreshCcw,
  RotateCw,
  Square,
  Trash2,
} from "lucide-react";
import { useTranslation } from "../../lib/i18n";
import { ModeHeader } from "../ui/ModeChrome";
import { SettingsSection } from "../settings/SettingsSection";
import { DotSyncPanel } from "./DotSyncPanel";
import { SystemJobsPanel } from "./SystemJobsPanel";
import {
  jobsInstall,
  jobsList,
  jobsReadLog,
  jobsRunNow,
  jobsStart,
  jobsStop,
  jobsUninstall,
  scheduledJobsAvailable,
  type JobLogsTail,
  type JobStatus,
} from "../../lib/api";

interface JobsTabProps {
  workPath: string;
  embedded?: boolean;
  revision?: number;
}

export function JobsTab({ workPath: defaultWorkPath, embedded = false, revision }: JobsTabProps) {
  const request = useReviewTarget(undefined, "jobs");
  const reviewRequest = embedded ? null : request;
  const [reviewWorkPath, setReviewWorkPath] = useState<string | null>(null);
  const workPath = reviewRequest?.workPath ?? reviewWorkPath ?? defaultWorkPath;
  const { t, locale } = useTranslation();
  const available = scheduledJobsAvailable();
  const [jobs, setJobs] = useState<JobStatus[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [openLogs, setOpenLogs] = useState<Set<string>>(() => new Set());
  const [logs, setLogs] = useState<Record<string, JobLogsTail>>({});
  const revisionRequest = useRef(0);
  const loadedWorkPath = useRef<string | null>(null);

  const refresh = useCallback(async () => {
    const request = ++revisionRequest.current;
    try {
      const result = await jobsList(workPath);
      if (revisionRequest.current === request) {
        loadedWorkPath.current = workPath;
        setJobs(result);
        setError(null);
      }
    } catch (err) {
      if (revisionRequest.current === request) setError(String(err));
    }
  }, [workPath]);

  useEffect(() => {
    void refresh();
    return () => { revisionRequest.current += 1; };
  }, [refresh, revision]);

  const runAction = async (
    jobId: string,
    action: (path: string, id: string) => Promise<JobStatus>,
  ) => {
    setBusyId(jobId);
    try {
      await action(workPath, jobId);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusyId(null);
    }
  };

  const toggleLogs = useCallback(async (jobId: string) => {
    const next = new Set(openLogs);
    if (next.has(jobId)) {
      next.delete(jobId);
      setOpenLogs(next);
      return;
    }
    next.add(jobId);
    setOpenLogs(next);
    try {
      const tail = await jobsReadLog(workPath, jobId);
      setLogs((prev) => ({ ...prev, [jobId]: tail }));
    } catch (err) {
      setError(String(err));
    }
  }, [openLogs, workPath]);

  const reviewJobRef = useRef<HTMLLIElement>(null);
  const [reviewJobId, setReviewJobId] = useState<string | null>(null);
  useEffect(() => {
    if (!reviewRequest || loadedWorkPath.current !== workPath || !jobs?.some((job) => job.id === reviewRequest.target.jobId)) return;
    consumeReviewTarget(reviewRequest);
    const jobId = reviewRequest.target.jobId;
    setReviewWorkPath(workPath);
    setReviewJobId(jobId);
    if (!openLogs.has(jobId)) void toggleLogs(jobId);
  }, [jobs, openLogs, reviewRequest, toggleLogs, workPath]);
  useEffect(() => { reviewJobRef.current?.scrollIntoView?.({ block: "nearest" }); }, [reviewJobId]);

  const jobList = (
      <SettingsSection
        title={t(embedded ? "system.officeAi.schedules" : "system.jobs.title")}
        description={t(embedded ? "system.officeAi.schedulesHelp" : "system.jobs.description")}
        padded
      >
        {!available ? <p className="muted">{t("system.jobs.macOnly")}</p> : null}
        {error ? <p className="jobs-error">{error}</p> : null}
        {jobs === null ? (
          <p className="muted">{t("system.jobs.loading")}</p>
        ) : jobs.length === 0 ? (
          <p className="muted">{t("system.jobs.empty")}</p>
        ) : (
          <ul className="jobs-list">
            {jobs.map((job) => (
              <li key={job.id} className="jobs-list-item" aria-current={reviewJobId === job.id || undefined} ref={reviewJobId === job.id ? reviewJobRef : undefined}>
                <div className="jobs-list-header">
                  <div className="jobs-list-title">
                    <strong>{job.title}</strong>
                    <span className="muted">{scheduleSummary(job, t)}</span>
                    <span className="muted">{job.lastRunAt
                      ? t("system.jobs.lastRun", { time: new Date(job.lastRunAt).toLocaleString(locale) })
                      : t("system.jobs.neverRun")}</span>
                  </div>
                  <div className="jobs-list-badges">
                    <span
                      className="status-pill"
                      data-status={job.installed ? "active" : "draft"}
                    >
                      {job.installed
                        ? t("system.jobs.badge.installed")
                        : t("system.jobs.badge.notInstalled")}
                    </span>
                    <span className="status-pill" data-status={job.loaded ? "active" : ""}>
                      {job.loaded
                        ? t("system.jobs.badge.loaded")
                        : t("system.jobs.badge.notLoaded")}
                    </span>
                    <span className="status-pill" data-status={job.enabled ? "active" : "draft"}>
                      {job.enabled
                        ? t("system.jobs.badge.enabled")
                        : t("system.jobs.badge.disabled")}
                    </span>
                    {job.lastExitCode !== null ? (
                      <span
                        className="status-pill"
                        data-status={job.lastExitCode === 0 ? "active" : "draft"}
                      >
                        {t("system.jobs.badge.lastExit", { code: job.lastExitCode })}
                      </span>
                    ) : <span className="muted">{t("system.jobs.noResult")}</span>}
                  </div>
                </div>
                {job.description ? <p className="muted">{job.description}</p> : null}
                <div className="comms-settings-actions">
                  {available ? <>
                  {job.installed ? (
                    <button
                      type="button"
                      className="secondary-button"
                      disabled={busyId !== null}
                      onClick={() => void runAction(job.id, jobsUninstall)}
                    >
                      <Trash2 size={14} />
                      <span>{t("system.jobs.uninstall")}</span>
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="secondary-button"
                      disabled={busyId !== null}
                      onClick={() => void runAction(job.id, jobsInstall)}
                    >
                      <Download size={14} />
                      <span>{t("system.jobs.install")}</span>
                    </button>
                  )}
                  {job.enabled ? (
                    <button
                      type="button"
                      className="secondary-button"
                      disabled={busyId !== null}
                      onClick={() => void runAction(job.id, jobsStop)}
                    >
                      <Square size={14} />
                      <span>{t("system.jobs.stop")}</span>
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="secondary-button"
                      disabled={busyId !== null || !job.installed}
                      onClick={() => void runAction(job.id, jobsStart)}
                    >
                      <Play size={14} />
                      <span>{t("system.jobs.start")}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={busyId !== null || !job.installed}
                    onClick={() => void runAction(job.id, jobsRunNow)}
                  >
                    <RotateCw size={14} />
                    <span>{t("system.jobs.runNow")}</span>
                  </button>
                  </> : null}
                  <button
                    type="button"
                    className="secondary-button"
                    onClick={() => void toggleLogs(job.id)}
                  >
                    {openLogs.has(job.id) ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                    <span>{t("system.jobs.logs")}</span>
                  </button>
                </div>
                <details className="jobs-logs">
                  <summary>{t("system.jobs.history")}</summary>
                  {(job.receipts ?? []).length === 0 ? <p className="muted">{t("system.jobs.history.empty")}</p> : (
                    <ol>
                      {(job.receipts ?? []).map((receipt) => (
                        <li key={receipt.runId}>
                          <strong>{receipt.source}: {receipt.processOutcome}</strong>
                          <p>{new Date(receipt.admittedAt * 1000).toLocaleString()}</p>
                          <p>{t("system.jobs.history.process", { code: receipt.exitCode ?? "-" })}</p>
                          <p>{t("system.jobs.history.verification")}: {receipt.verificationOutcome === "notRequested" ? t("system.jobs.history.notRequested") : receipt.verificationOutcome}</p>
                          <p className="muted">{receipt.runId}</p>
                          {receipt.coalescedInto ? <p>{t("system.jobs.history.coalesced")}: {receipt.coalescedInto}</p> : null}
                        </li>
                      ))}
                    </ol>
                  )}
                </details>
                {embedded && job.lastExitCode !== null && job.lastExitCode !== 0 && !openLogs.has(job.id)
                  ? <FailedJobLog workPath={workPath} jobId={job.id} lastRunAt={job.lastRunAt} />
                  : null}
                {openLogs.has(job.id) ? (
                  <div className="jobs-logs">
                    <strong className="muted">{t("system.jobs.logs.stdout")}</strong>
                    <pre>{logs[job.id]?.stdout || t("system.jobs.logs.empty")}</pre>
                    <strong className="muted">{t("system.jobs.logs.stderr")}</strong>
                    <pre>{logs[job.id]?.stderr || t("system.jobs.logs.empty")}</pre>
                  </div>
                ) : null}
              </li>
            ))}
          </ul>
        )}
      </SettingsSection>
  );
  if (embedded) return jobList;

  return (
    <div className="settings-tab wide jobs-settings-form">
      <ModeHeader
        title={t("system.tab.jobs")}
        subtitle={t("system.jobs.pageDescription")}
        actions={
          <button
            type="button"
            className="secondary-button"
            onClick={() => void refresh()}
            disabled={busyId !== null}
          >
            <RefreshCcw size={14} />
            <span>{t("system.jobs.refresh")}</span>
          </button>
        }
      />
      <DotSyncPanel />
      {jobList}
      {available ? <SystemJobsPanel /> : null}
    </div>
  );
}

function FailedJobLog({ workPath, jobId, lastRunAt }: {
  workPath: string;
  jobId: string;
  lastRunAt: string | null;
}) {
  const { t } = useTranslation();
  const [tail, setTail] = useState<JobLogsTail | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    void jobsReadLog(workPath, jobId).then(
      (logs) => { if (!cancelled) { setTail(logs); setError(null); } },
      (reason: unknown) => { if (!cancelled) { setTail(null); setError(String(reason)); } },
    );
    return () => { cancelled = true; };
  }, [workPath, jobId, lastRunAt]);
  return (
    <div className="jobs-logs">
      <strong className="muted">{t("system.jobs.logs")}</strong>
      {error ? <p role="alert">{error}</p> : tail ? (
        <pre>{tail.stderr || tail.stdout || t("system.jobs.logs.empty")}</pre>
      ) : <p className="muted">{t("system.jobs.loading")}</p>}
    </div>
  );
}

function scheduleSummary(job: JobStatus, t: ReturnType<typeof useTranslation>["t"]): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  const time = `${pad(job.schedule.hour)}:${pad(job.schedule.minute)}`;
  const days = job.schedule.daysOfWeek ?? [];
  const calendar = days.length > 0
    ? t("system.jobs.schedule.weekdays", {
        days: days.map((day) => t(`drafts.weekday.${day}`)).join(", "),
        time,
      })
    : time;
  if (job.schedule.recoveryIntervalSeconds <= 0) {
    return calendar;
  }
  return job.schedule.recoveryMode === "missedFire"
    ? t("system.jobs.schedule.missedFire", { calendar, seconds: job.schedule.recoveryIntervalSeconds })
    : t("system.jobs.schedule.interval", { calendar, seconds: job.schedule.recoveryIntervalSeconds });
}
