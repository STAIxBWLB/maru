import { useEffect, useState } from "react";
import { prepareShareOutboxFiles } from "../../lib/api";
import { useTranslation } from "../../lib/i18n";
import { deriveReleaseStages, type ReleaseStageId } from "../../lib/releaseFlow";
import { studioStateRead, type StudioReleaseArtifacts, type StudioStep } from "../../lib/studio";
import { Button } from "../ui/Button";
import { EmptyState, ModeHeader, StatusBanner } from "../ui/ModeChrome";

const studioSteps: Partial<Record<ReleaseStageId, StudioStep>> = {
  template: "hwp",
  verify: "export",
};

function releaseOutput(artifacts: StudioReleaseArtifacts | null) {
  const outputs = artifacts?.export?.outputs;
  return outputs?.find(({ file }) => /\.hwpx$/i.test(file.path)) ?? outputs?.[0];
}

export function releaseStages(artifacts: StudioReleaseArtifacts | null) {
  const exported = artifacts?.export;
  const output = releaseOutput(artifacts);
  return deriveReleaseStages({
    source: artifacts?.source ? { ...artifacts.source, pastDraft: artifacts.pastDraft } : null,
    filledTemplate: artifacts?.filledTemplate ?? null,
    export: exported?.source && output ? {
      manifestPath: exported.manifestPath,
      sourcePath: exported.source.path,
      sourceSha256: exported.sourceSha256,
      ...output,
    } : null,
    stagedCopy: artifacts?.copy?.stagedCopy ?? null,
    receipt: artifacts?.copy?.receipt ?? null,
  });
}

export function ReleaseStatusPanel({ workPath, docId, onEvidenceChange, onOpenDocument, onOpenOutbox, onOpenStep }: {
  workPath: string;
  docId: string;
  onEvidenceChange: () => void;
  onOpenDocument?: (path: string) => void;
  onOpenOutbox?: () => void;
  onOpenStep: (step: StudioStep) => void;
}) {
  const { t } = useTranslation();
  const [action, setAction] = useState<{ busy: boolean; error?: string }>({ busy: false });
  const [update, setUpdate] = useState(0);
  const [result, setResult] = useState<{ artifacts: StudioReleaseArtifacts | null } | { error: string } | null>(null);
  useEffect(() => {
    let active = true;
    void studioStateRead(workPath, docId, true).then(
      (state) => { if (active) setResult({ artifacts: state?.releaseArtifacts ?? null }); },
      (error: unknown) => { if (active) setResult({ error: error instanceof Error ? error.message : String(error) }); },
    );
    return () => { active = false; };
  }, [workPath, docId, update]);

  const artifacts = result && "artifacts" in result ? result.artifacts : null;
  const output = releaseOutput(artifacts);
  const staged = artifacts?.copy?.stagedCopy;
  const stages = releaseStages(artifacts);

  function refresh() {
    setResult(null);
    setUpdate((value) => value + 1);
    onEvidenceChange();
  }

  async function runCopyAction(redactSha256?: string) {
    if (!output) return;
    setAction({ busy: true });
    try {
      const [result] = await prepareShareOutboxFiles(workPath, [{ path: output.file.path }], { redactSha256 });
      if (!result?.ok) throw new Error(result?.error ?? t("studio.release.copyFailed"));
      refresh();
      setAction({ busy: false });
    } catch (error) {
      setAction({ busy: false, error: error instanceof Error ? error.message : String(error) });
    }
  }

  return (
    <section className="studio-release-status" aria-label={t("studio.release.title")}>
      <ModeHeader className="studio-release-header" title={t("studio.release.title")}
        actions={<Button size="sm" variant="ghost" disabled={action.busy} onClick={() => { setAction({ busy: false }); refresh(); }}>
          {t("studio.release.refresh")}
        </Button>} />
      {action.error && <StatusBanner tone="danger">{action.error}</StatusBanner>}
      {!result && <EmptyState role="status" title={t("studio.release.loading")} />}
      {result && "error" in result && <StatusBanner tone="danger">{t("studio.release.error", { error: result.error })}</StatusBanner>}
      {result && "artifacts" in result && (
        <ol className="studio-release-steps" role="list">
          {stages.map((stage, index) => {
            const step = studioSteps[stage.id];
            const details = stage.id === "copy" && staged ? [
              staged.author ? t("studio.release.author", { author: staged.author }) : null,
              staged.clearedFields.includes("last_saved_by") ? t("studio.release.lastSaver") : null,
              staged.maskedFields.length > 0 ? t("studio.release.maskedFields", { fields: staged.maskedFields.join(", ") }) : null,
              staged.metadata === "unchecked" ? t("studio.release.unchecked") : null,
              staged.metadata === "sealed" ? t("studio.release.protection") : null,
              ...(staged.protection ? [...staged.protection.reasons, ...staged.protection.unclassified] : []),
            ].filter((line): line is string => Boolean(line)) : [];
            const actions = [
              stage.id === "copy" && stages[2].state === "done" && !staged && !artifacts?.copyError
                ? <Button key="stage" size="sm" disabled={action.busy} onClick={() => void runCopyAction()}>{t("studio.release.stageCopy")}</Button> : null,
              stage.id === "copy" && stage.state === "blocked" && staged?.metadata === "personalFields"
                && staged.protection?.writable && staged.sha256 === output?.file.sha256
                ? <Button key="redact" size="sm" disabled={action.busy} onClick={() => void runCopyAction(staged.sha256)}>{t("studio.release.redact")}</Button> : null,
              stage.id === "draft" && stage.artifactPath && onOpenDocument
                ? <Button key="open" size="sm" variant="ghost" onClick={() => onOpenDocument(stage.artifactPath!)}>{t("studio.release.openDocument")}</Button> : null,
              stage.id === "record" && onOpenOutbox
                ? <Button key="outbox" size="sm" variant="ghost" onClick={onOpenOutbox}>{t("studio.release.openOutbox")}</Button> : null,
              step ? <Button key="step" size="sm" variant="ghost" onClick={() => onOpenStep(step)}>{t(`studio.step.${step}`)}</Button> : null,
            ].filter(Boolean);
            return (
              <li key={stage.id} className={`studio-release-step is-${stage.state}`} role="listitem">
                <span className="studio-step-index" aria-hidden="true">{index + 1}</span>
                <div className="studio-release-step-body">
                  <div className="studio-release-step-head">
                    <strong>{t(`studio.release.stage.${stage.id}`)}</strong>
                    <span className={`studio-release-chip is-${stage.state}`}>{t(`studio.release.state.${stage.state}`)}</span>
                  </div>
                  {stage.artifactPath && <small className="studio-release-path">{stage.artifactPath}</small>}
                  {stage.id === "copy" && artifacts?.copyError && <StatusBanner tone="danger">{artifacts.copyError}</StatusBanner>}
                  {details.map((line, i) => <p key={`${i}:${line}`} className="studio-release-note">{line}</p>)}
                  {stage.id === "copy" && staged?.error && <StatusBanner tone="danger">{staged.error}</StatusBanner>}
                </div>
                {actions.length > 0 && <div className="studio-release-actions">{actions}</div>}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
