import { describe, expect, it } from "vitest";
import { deriveReleaseStages, type ReleaseArtifactSnapshot } from "./releaseFlow";

const sourceHash = "a".repeat(64);
const exportHash = "b".repeat(64);
const file = (path: string, modifiedAt: number, sha256 = exportHash) => ({ path, modifiedAt, sha256 });

function completed(): ReleaseArtifactSnapshot {
  const source = { ...file("/work/report.md", 1, sourceHash), pastDraft: true };
  const output = file("/work/export/report.hwpx", 3);
  const copy = { ...file("/work/outbox/report.hwpx", 6), stagedAt: 4, metadata: "passed" as const };
  return {
    source,
    filledTemplate: file("/work/filled.hwpx", 2),
    export: {
      manifestPath: "/work/export/manifest.json", sourcePath: source.path,
      sourceSha256: source.sha256, file: output, verification: "passed",
    },
    stagedCopy: copy,
    receipt: {
      path: "/work/outbox/receipts.jsonl", sourcePath: output.path,
      sourceSha256: `sha256:${output.sha256}`, outputPath: copy.path, recordedAt: 5,
    },
  };
}

describe("release stages", () => {
  const states = (input: ReleaseArtifactSnapshot) => deriveReleaseStages(input).map(({ state }) => state);

  it("uses existing artifacts and preserves receipt evidence after metadata redaction", () => {
    const input = completed();
    expect(states(input)).toEqual(["done", "done", "done", "done", "done"]);
    expect(deriveReleaseStages(input).at(-1)?.artifactPath).toBe(input.receipt?.path);
  });

  it("marks the export and all following artifacts stale when source bytes change", () => {
    const input = completed();
    input.source!.sha256 = "c".repeat(64);
    expect(states(input)).toEqual(["done", "done", "stale", "stale", "stale"]);
    input.source!.modifiedAt = 7;
    expect(states(input)).toEqual(["done", "stale", "stale", "stale", "stale"]);
  });

  it("moves incomplete stages back when an artifact disappears", () => {
    const input = completed();
    input.stagedCopy = null;
    expect(states(input)).toEqual(["done", "done", "done", "pending", "stale"]);
    input.export = null;
    input.receipt = null;
    expect(states(input)).toEqual(["done", "done", "pending", "pending", "pending"]);
  });

  it("blocks unchecked metadata and rejects a receipt for different export bytes", () => {
    const input = completed();
    input.stagedCopy!.metadata = "personalFields";
    expect(states(input)).toEqual(["done", "done", "done", "blocked", "blocked"]);
    input.receipt!.sourceSha256 = sourceHash;
    expect(states(input)).toEqual(["done", "done", "done", "stale", "stale"]);
  });
});
