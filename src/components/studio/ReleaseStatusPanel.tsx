import { useEffect, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import { deriveReleaseStages, type ReleaseStageId } from "../../lib/releaseFlow";
import { studioStateRead, type StudioReleaseArtifacts, type StudioStep } from "../../lib/studio";

const studioSteps: Partial<Record<ReleaseStageId, StudioStep>> = {
  template: "hwp",
  verify: "export",
};

export function ReleaseStatusPanel({ workPath, docId, pastDraft, onOpenStep }: {
  workPath: string;
  docId: string;
  pastDraft: boolean;
  onOpenStep: (step: StudioStep) => void;
}) {
  const { t } = useTranslation();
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
  const exported = artifacts?.export;
  const output = exported?.outputs.find(({ file }) => /\.hwpx$/i.test(file.path)) ?? exported?.outputs[0];
  const stages = deriveReleaseStages({
    source: artifacts?.source ? { ...artifacts.source, pastDraft } : null,
    filledTemplate: artifacts?.filledTemplate ?? null,
    export: exported?.source && output ? {
      manifestPath: exported.manifestPath,
      sourcePath: exported.source.path,
      sourceSha256: exported.sourceSha256,
      ...output,
    } : null,
    stagedCopy: null,
    receipt: null,
  });

  return (
    <section className="studio-release-status" aria-label={t("studio.release.title")}>
      <header>
        <h2>{t("studio.release.title")}</h2>
        <button type="button" onClick={() => { setResult(null); setUpdate((value) => value + 1); }}>
          {t("studio.release.refresh")}
        </button>
      </header>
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
                </div>
                {step && <button type="button" onClick={() => onOpenStep(step)}>{t(`studio.step.${step}`)}</button>}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
