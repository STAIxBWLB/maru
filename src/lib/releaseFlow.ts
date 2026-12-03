/** Paths in the snapshot are canonical, and digests describe the current bytes. */
export interface ReleaseFile {
  path: string;
  modifiedAt: number;
  sha256: string;
}

export interface ReleaseProtection {
  writable: boolean;
  reasons: string[];
  unclassified: string[];
}

export interface ReleaseReceipt {
  path: string;
  sourcePath: string;
  sourceSha256: string;
  outputPath: string;
  recordedAt: number;
}

export interface ReleaseArtifactSnapshot {
  source: (ReleaseFile & { pastDraft: boolean }) | null;
  filledTemplate: ReleaseFile | null;
  export: {
    manifestPath: string;
    sourcePath: string;
    sourceSha256: string;
    file: ReleaseFile;
    verification: "passed" | "blocking" | "unchecked";
  } | null;
  stagedCopy: (ReleaseFile & {
    /** Timestamp of the original copy, before any metadata-only rewrite. */
    stagedAt: number;
    metadata: "passed" | "personalFields" | "sealed" | "unchecked";
    protection?: ReleaseProtection;
  }) | null;
  receipt: ReleaseReceipt | null;
}

export type ReleaseStageId = "draft" | "template" | "verify" | "copy" | "record";
export type ReleaseStageState = "pending" | "done" | "stale" | "blocked";

export interface ReleaseStage {
  id: ReleaseStageId;
  state: ReleaseStageState;
  artifactPath: string | null;
}

function datedStage(
  id: ReleaseStageId,
  artifact: ReleaseFile | null,
  prerequisite: ReleaseStage,
  inputModifiedAt: number | undefined,
  valid: boolean,
  artifactAt = artifact?.modifiedAt,
): ReleaseStage {
  let state: ReleaseStageState = "pending";
  if (artifact) {
    if (prerequisite.state !== "done" || inputModifiedAt === undefined
      || artifactAt === undefined || artifactAt < inputModifiedAt) state = "stale";
    else state = valid ? "done" : "blocked";
  }
  return { id, state, artifactPath: artifact?.path ?? null };
}

function digestMatches(left: string, right: string): boolean {
  const normalized = left.replace(/^sha256:/i, "").toLowerCase();
  return /^[a-f0-9]{64}$/.test(normalized)
    && normalized === right.replace(/^sha256:/i, "").toLowerCase();
}

/** All paths passed here must already have been canonicalized by the reader. */
export function findReleaseReceipt(
  exported: ReleaseFile,
  receipts: readonly ReleaseReceipt[],
): ReleaseReceipt | null {
  let latest: ReleaseReceipt | null = null;
  for (const receipt of receipts) {
    if (receipt.sourcePath === exported.path && digestMatches(receipt.sourceSha256, exported.sha256)
      && (!latest || receipt.recordedAt > latest.recordedAt)) latest = receipt;
  }
  return latest;
}

export function deriveReleaseStages({
  source, filledTemplate, export: exported, stagedCopy, receipt,
}: ReleaseArtifactSnapshot): ReleaseStage[] {
  const draft: ReleaseStage = {
    id: "draft",
    state: source?.pastDraft ? "done" : "pending",
    artifactPath: source?.path ?? null,
  };
  const template = datedStage("template", filledTemplate, draft, source?.modifiedAt, true);
  const verified = datedStage(
    "verify", exported?.file ?? null, template, filledTemplate?.modifiedAt,
    exported?.verification === "passed",
  );
  if (exported && (source?.path !== exported.sourcePath || !digestMatches(source.sha256, exported.sourceSha256))) {
    verified.state = "stale";
  }

  const linked = !!(exported && stagedCopy && receipt
    && receipt.outputPath === stagedCopy.path && receipt.sourcePath === exported.file.path
    && digestMatches(receipt.sourceSha256, exported.file.sha256));
  const copy = datedStage(
    "copy", stagedCopy, verified, exported?.file.modifiedAt,
    linked && stagedCopy?.metadata === "passed" && stagedCopy.protection?.writable === true, stagedCopy?.stagedAt,
  );
  if (stagedCopy && receipt && !linked) copy.state = "stale";

  const record: ReleaseStage = {
    id: "record",
    artifactPath: receipt?.path ?? null,
    state: !receipt ? "pending"
      : copy.state === "blocked" ? "blocked"
      : copy.state !== "done" || !stagedCopy || receipt.recordedAt < stagedCopy.stagedAt ? "stale"
      : "done",
  };
  return [draft, template, verified, copy, record];
}
