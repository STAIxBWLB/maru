import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "../../lib/i18n";
import { compareReviewItems, loadReviewFailureLog, reviewSources, type ReviewItem, type ReviewKind, type ReviewTarget } from "../../lib/reviewQueue";
import { useReviewQueueResults } from "../../lib/useReviewQueue";
import "./review-queue.css";

const kinds: ReviewKind[] = ["inbox", "draft", "meeting", "task", "jobFailure", "runFailure", "vaultProposal"];
const coreSources = reviewSources.filter((source) => source !== "vaultProposal");
let lastSelection: { workPath: string; id: string } | null = null;

export function ReviewQueue({ workPath, onOpen }: {
  workPath: string | null;
  onOpen?: (target: ReviewTarget) => void;
}) {
  const { t, locale } = useTranslation();
  const results = useReviewQueueResults(workPath);
  const coreLoaded = coreSources.every((source) => results[source]);
  const rows = Object.values(results).flatMap((result) => result?.status === "ready" ? result.items : []);
  const ordered = kinds.flatMap((kind) => rows.filter((row) => row.kind === kind).sort(compareReviewItems));
  const [selectedId, setSelectedId] = useState(() => lastSelection?.workPath === workPath ? lastSelection?.id : undefined);
  const selected = ordered.find((row) => row.id === selectedId) ?? ordered[0];
  const focused = useRef<HTMLButtonElement | null>(null);
  const restoration = useRef(lastSelection?.workPath === workPath && !!lastSelection);
  useEffect(() => {
    if (!restoration.current || !selected || selected.id !== selectedId) return;
    restoration.current = false;
    focused.current?.focus();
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
  return (
    <section className="review-queue" onKeyDown={move}>
      <h2>{t("mode.review")}</h2>
      {!workPath && <p>{t("reviewQueue.noWorkspace")}</p>}
      {workPath && !coreLoaded && <p role="status">{t("reviewQueue.loading")}</p>}
      {workPath && coreLoaded && !ordered.length && !coreSources.some((source) => results[source]?.status === "error")
        && <p>{t("reviewQueue.empty")}</p>}
      {reviewSources.map((source) => {
        const result = results[source];
        return result?.status === "error" && <p key={source} role={source === "vaultProposal" ? "status" : "alert"}>
          {t("reviewQueue.sourceError", { source: t(`reviewQueue.source.${source}`), error: result.message })}
        </p>;
      })}
      {kinds.map((kind) => {
        const items = ordered.filter((row) => row.kind === kind);
        return items.length > 0 && (
          <section key={kind} className="review-queue-group">
            <h3>{t(`reviewQueue.kind.${kind}`)} <span>{items.length}</span></h3>
            {items.map((item) => (
              <div key={item.id} className="review-queue-row">
                <button type="button" data-review-item ref={selected?.id === item.id ? focused : undefined}
                  tabIndex={selected?.id === item.id ? 0 : -1}
                  onFocus={() => pick(item)}
                  onClick={() => { pick(item); onOpen?.(item.open); }}>
                  {item.title}
                  {item.waitingSince && Number.isFinite(Date.parse(item.waitingSince)) &&
                    <time dateTime={item.waitingSince} title={new Date(item.waitingSince).toLocaleString(locale)}>
                      {item.kind === "vaultProposal" ? proposalAge(item.waitingSince, locale) : new Date(item.waitingSince).toLocaleString(locale)}
                    </time>}
                </button>
                {item.kind === "vaultProposal" && item.sourcePath && <p>{item.sourcePath}</p>}
                {item.detail && workPath && <>
                  <p>{t("reviewQueue.failure", { code: item.detail.errorCode, exit: item.detail.exitCode ?? t("reviewQueue.noExit") })}</p>
                  <p>{t(item.kind === "jobFailure" ? "reviewQueue.jobNext" : "reviewQueue.runNext")}</p>
                  {selected?.id === item.id && item.open.mode === "jobs" &&
                    <FailureTail key={item.id} workPath={workPath} mode="jobs" targetId={item.open.jobId} />}
                  {selected?.id === item.id && item.open.mode === "runs" &&
                    <FailureTail key={item.id} workPath={workPath} mode="runs" targetId={item.open.invocationId} />}
                </>}
              </div>
            ))}
          </section>
        );
      })}
    </section>
  );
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
