import { useEffect, useState } from "react";
import { prepareShareOutboxFiles } from "../../lib/api";
import { useTranslation } from "../../lib/i18n";
import { deriveReleaseStages, type ReleaseStageId } from "../../lib/releaseFlow";
import { studioStateRead, type StudioReleaseArtifacts, type StudioStep } from "../../lib/studio";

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
      <header>
        <h2>{t("studio.release.title")}</h2>
        <button type="button" disabled={action.busy} onClick={() => { setAction({ busy: false }); refresh(); }}>
          {t("studio.release.refresh")}
        </button>
      </header>
      {action.error && <p role="alert">{action.error}</p>}
      {!result && <p role="status">{t("studio.release.loading")}</p>}
      {result && "error" in result && <p role="alert">{t("studio.release.error", { error: result.error })}</p>}
      {result && "artifacts" in result && (
        <ol>
          {stages.map((stage) => {
            const step = studioSteps[stage.id];
            return (
              <li key={stage.id}>
                <div>
                  <strong>{t(`studio.release.stage.${stage.id}`)}</strong>
                  <p>{t(`studio.release.state.${stage.state}`)}</p>
                  {stage.artifactPath && <small>{stage.artifactPath}</small>}
                  {stage.id === "copy" && artifacts?.copyError && <p role="alert">{artifacts.copyError}</p>}
                  {stage.id === "copy" && staged && (
                    <>
                      {staged.author && <p>{t("studio.release.author", { author: staged.author })}</p>}
                      {staged.clearedFields.includes("last_saved_by") && <p>{t("studio.release.lastSaver")}</p>}
                      {staged.maskedFields.length > 0 && <p>{t("studio.release.maskedFields", { fields: staged.maskedFields.join(", ") })}</p>}
                      {staged.metadata === "unchecked" && <p>{t("studio.release.unchecked")}</p>}
                      {staged.metadata === "sealed" && <p>{t("studio.release.protection")}</p>}
                      {staged.protection && [...staged.protection.reasons, ...staged.protection.unclassified].map((reason) => <p key={reason}>{reason}</p>)}
                      {staged.error && <p role="alert">{staged.error}</p>}
                    </>
                  )}
                </div>
                {stage.id === "copy" && stages[2].state === "done" && !staged && !artifacts?.copyError && (
                  <button type="button" disabled={action.busy} onClick={() => void runCopyAction()}>{t("studio.release.stageCopy")}</button>
                )}
                {stage.id === "copy" && stage.state === "blocked" && staged?.metadata === "personalFields"
                  && staged.protection?.writable && staged.sha256 === output?.file.sha256 && (
                  <button type="button" disabled={action.busy} onClick={() => void runCopyAction(staged.sha256)}>{t("studio.release.redact")}</button>
                )}
                {stage.id === "draft" && stage.artifactPath && onOpenDocument && (
                  <button type="button" onClick={() => onOpenDocument(stage.artifactPath!)}>{t("studio.release.openDocument")}</button>
                )}
                {stage.id === "record" && onOpenOutbox && (
                  <button type="button" onClick={onOpenOutbox}>{t("studio.release.openOutbox")}</button>
                )}
                {step && <button type="button" onClick={() => onOpenStep(step)}>{t(`studio.step.${step}`)}</button>}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
