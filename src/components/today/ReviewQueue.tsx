import { ArrowUpRight } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "../../lib/i18n";
import { ajobErrorKey, compareReviewItems, jobReviewsHeld, loadReviewFailureLog, reviewSources, waitingReviewItems, type ReviewItem, type ReviewKind, type ReviewSource, type ReviewTarget } from "../../lib/reviewQueue";
import { useReviewQueueResults } from "../../lib/useReviewQueue";
import { Button } from "../ui/Button";
import { EmptyState, ModeHeader, StatusBanner } from "../ui/ModeChrome";
import "./reviewQueue.css";

const kinds: ReviewKind[] = ["inbox", "draft", "meeting", "task", "jobFailure", "runFailure", "vaultProposal"];
// These sources come from tools that are optional on a Mac.
const optionalSources: ReviewSource[] = ["vaultProposal", "ajob"];
const coreSources = reviewSources.filter((source) => !optionalSources.includes(source));
const sourceForKind: Record<ReviewKind, ReviewSource> = {
  inbox: "inbox",
  draft: "drafts",
  meeting: "meetings",
  task: "drafts",
  jobFailure: "jobs",
  runFailure: "runs",
  vaultProposal: "vaultProposal",
};

let lastSelection: { workPath: string; id: string } | null = null;

export function ReviewQueue({ workPath, onOpen }: {
  workPath: string | null;
  onOpen?: (target: ReviewTarget) => void;
}) {
  const { t, locale } = useTranslation();
  const results = useReviewQueueResults(workPath);
  const coreLoaded = coreSources.every((source) => results[source]) && !jobReviewsHeld(results);
  const rows = waitingReviewItems(results);
  const ordered = kinds.flatMap((kind) => rows.filter((row) => row.kind === kind).sort(compareReviewItems));
  const [selectedId, setSelectedId] = useState(() => lastSelection?.workPath === workPath ? lastSelection?.id : undefined);
  const selected = ordered.find((row) => row.id === selectedId) ?? ordered[0];
  const queue = useRef<HTMLElement | null>(null);
  const restoration = useRef(lastSelection?.workPath === workPath && !!lastSelection);
  useEffect(() => {
    if (!restoration.current || !selected || selected.id !== selectedId) return;
    restoration.current = false;
    queue.current?.querySelector<HTMLButtonElement>('[data-review-item][tabindex="0"]')?.focus();
  }, [selected, selectedId]);
  const pick = (item: ReviewItem) => {
    if (!workPath) return;
    lastSelection = { workPath, id: item.id };
    setSelectedId(item.id);
  };
  const move = (event: KeyboardEvent) => {
    if (!selected) return;
    const index = ordered.indexOf(selected);
    const target = event.key === "ArrowUp" ? ordered[index - 1]
      : event.key === "ArrowDown" ? ordered[index + 1] : undefined;
    if (!target) return;
    event.preventDefault();
    pick(target);
    const buttons = event.currentTarget.querySelectorAll<HTMLButtonElement>("[data-review-item]");
    buttons[ordered.indexOf(target)]?.focus();
  };
  const errors = reviewSources.flatMap((source) => {
    const result = results[source];
    return result?.status === "error" ? [{ source, message: result.message }] : [];
  });
  const runs = results.runs;
  const missionIssues = runs?.status === "ready" ? runs.missionIssues : undefined;
  const hasCoreError = errors.some(({ source }) => !optionalSources.includes(source));

  return (
    <section ref={queue} className="review-queue" onKeyDown={move}>
      <ModeHeader
        title={t("mode.review")}
        subtitle={workPath && (coreLoaded || ordered.length > 0)
          ? t("reviewQueue.waiting", { count: ordered.length })
          : undefined}
      />
      <div className="review-queue-content">
        {errors.length > 0 ? (
          <StatusBanner tone={hasCoreError ? "danger" : "neutral"}>
            {errors.map(({ source, message }) => (
              <p key={source}>{source === "ajob" ? t(ajobErrorKey(message))
                : t("reviewQueue.sourceError", { source: t(`reviewQueue.source.${source}`), error: message })}</p>
            ))}
          </StatusBanner>
        ) : null}
        {missionIssues?.length ? (
          <StatusBanner tone="warning">
            <div>
              <p>{t("reviewQueue.missionFilesSkipped")}</p>
              <ul>
                {missionIssues.map(({ file, error }, index) => (
                  <li key={index}>{file}: {error}</li>
                ))}
              </ul>
            </div>
          </StatusBanner>
        ) : null}
        {!workPath ? <EmptyState title={t("reviewQueue.noWorkspace")} /> : null}
        {workPath && !coreLoaded ? <EmptyState title={t("reviewQueue.loading")} role="status" /> : null}
        {workPath && coreLoaded && !ordered.length && !hasCoreError ? (
          <EmptyState title={t("reviewQueue.empty")} description={t("reviewQueue.emptyDescription")} />
        ) : null}
        {kinds.map((kind) => {
          const items = ordered.filter((row) => row.kind === kind);
          return items.length > 0 && (
            <section key={kind} className="review-queue-group">
              <h3>{t(`reviewQueue.kind.${kind}`)} <span>{items.length}</span></h3>
              {items.map((item) => (
                <div key={item.id} className="review-queue-row">
                  <Button
                    type="button"
                    variant="ghost"
                    className="review-queue-open"
                    data-review-item
                    tabIndex={selected?.id === item.id ? 0 : -1}
                    onFocus={() => pick(item)}
                    aria-disabled={item.open ? undefined : true}
                    onClick={() => { pick(item); if (item.open) onOpen?.(item.open); }}
                  >
                    <span className="review-queue-fields">
                      <span className="review-queue-source">{t(`reviewQueue.source.${isAjob(item) ? "ajob" : sourceForKind[item.kind]}`)}</span>
                      <span className="review-queue-title">
                        <strong>{item.title}</strong>
                        {item.kind === "vaultProposal" && item.sourcePath ? <small>{item.sourcePath}</small> : null}
                      </span>
                      <span className="review-queue-age">
                        {item.waitingSince && Number.isFinite(Date.parse(item.waitingSince)) ? (
                          <time dateTime={item.waitingSince} title={new Date(item.waitingSince).toLocaleString(locale)}>
                            {item.kind === "vaultProposal" ? proposalAge(item.waitingSince, locale) : new Date(item.waitingSince).toLocaleString(locale)}
                          </time>
                        ) : null}
                      </span>
                      <ArrowUpRight size={16} className="review-queue-action" aria-hidden="true" />
                    </span>
                  </Button>
                  {item.detail && workPath ? (
                    <div className="review-queue-detail">
                      <p>{t("reviewQueue.failure", { code: item.detail.errorCode, exit: item.detail.exitCode ?? t("reviewQueue.noExit") })}</p>
                      <p>{t(nextStep(item))}</p>
                      {selected?.id === item.id && item.open?.mode === "jobs" &&
                        <FailureTail key={item.id} workPath={workPath} mode="jobs" targetId={item.open.jobId} />}
                      {selected?.id === item.id && item.open?.mode === "runs" &&
                        <FailureTail key={item.id} workPath={workPath} mode="runs" targetId={item.open.invocationId} />}
                    </div>
                  ) : null}
                </div>
              ))}
            </section>
          );
        })}
      </div>
    </section>
  );
}

const isAjob = (item: ReviewItem) => item.id.startsWith("ajob:");

function nextStep(item: ReviewItem) {
  if (isAjob(item)) return item.open ? "reviewQueue.ajobNext" : "reviewQueue.ajobPanelOff";
  return item.kind === "jobFailure" ? "reviewQueue.jobNext" : "reviewQueue.runNext";
}

function proposalAge(timestamp: string, locale: string): string {
  const elapsed = (Date.parse(timestamp) - Date.now()) / 60_000;
  const formatter = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (Math.abs(elapsed) < 60) return formatter.format(Math.round(elapsed), "minute");
  if (Math.abs(elapsed) < 1_440) return formatter.format(Math.round(elapsed / 60), "hour");
  return formatter.format(Math.round(elapsed / 1_440), "day");
}

function FailureTail({ workPath, mode, targetId }: { workPath: string; mode: "jobs" | "runs"; targetId: string }) {
  const { t } = useTranslation();
  const [result, setResult] = useState<{ lines: string[] } | { error: string } | null>(null);
  useEffect(() => {
    let active = true;
    void loadReviewFailureLog(workPath, mode === "jobs" ? { mode, jobId: targetId } : { mode, invocationId: targetId }).then(
      (lines) => { if (active) setResult({ lines }); },
      (error: unknown) => { if (active) setResult({ error: String(error) }); },
    );
    return () => { active = false; };
  }, [workPath, mode, targetId]);
  if (!result) return null;
  if ("error" in result) return <p role="alert">{t("reviewQueue.logError", { error: result.error })}</p>;
  return result.lines.length > 0 ? <pre>{result.lines.join("\n")}</pre> : null;
}
