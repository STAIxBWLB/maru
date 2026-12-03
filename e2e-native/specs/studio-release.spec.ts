import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";
import type {} from "webdriverio";

import { createInitialStudioState } from "../../src/lib/studio";
import { fixtureHwpxPath } from "../helpers/fixtureWorkspace";
import { openNativeMode } from "../helpers/workspaceNavigation";

const nativeRelease = process.env.MARU_STUDIO_RELEASE_NATIVE === "1" ? describe : describe.skip;
const title = "Native release fixture";
const author = "Release Fixture Author";

function sha256(bytes: Buffer) {
  return createHash("sha256").update(bytes).digest("hex");
}

async function clickLabel(container: string, labels: string[]) {
  await browser.waitUntil(() => browser.execute((selector, names) => {
    const button = Array.from(document.querySelectorAll<HTMLButtonElement>(`${selector} button`))
      .find((item) => names.includes(item.textContent?.trim() ?? "") && item.getClientRects().length && !item.disabled);
    button?.click();
    return Boolean(button);
  }, container, labels), { timeout: 30_000, timeoutMsg: `Missing control: ${labels.join(", ")}` });
}

nativeRelease("Studio release with the real ahwp engine", () => {
  it("checks the staged copy, removes its metadata, and keeps source and export byte-identical", async () => {
    const workspace = path.dirname(await fs.realpath(fixtureHwpxPath()));
    const source = path.join(workspace, "release-fixture.md");
    const filled = path.join(workspace, "release-fixture-filled.hwpx");
    const output = path.join(workspace, "release-fixture.exports/release-fixture.hwpx");
    const manifest = path.join(path.dirname(output), "manifest.yaml");
    const copy = path.join(workspace, "shared/release-copy.hwpx");
    const receipt = path.join(workspace, "shared/_state/index.jsonl");
    const statePath = path.join(workspace, ".maru/studio/release-fixture/state.json");
    await Promise.all([manifest, receipt, statePath].map((file) => fs.mkdir(path.dirname(file), { recursive: true })));
    await fs.writeFile(source, `---\nstatus: final\ntitle: ${title}\n---\n\n# ${title}\n`);
    await fs.copyFile(fixtureHwpxPath(), filled);
    const ahwp = process.env.MARU_HWP_BIN ?? "ahwp";
    execFileSync(ahwp, ["edit", filled, "--set-meta", `author=${author}`, "--output", output, "--verify"], { stdio: "pipe" });
    await fs.copyFile(output, copy);
    const modified = Date.now() / 1_000;
    await Promise.all([
      fs.utimes(source, modified - 3, modified - 3),
      fs.utimes(filled, modified - 2, modified - 2),
      fs.utimes(output, modified - 1, modified - 1),
    ]);
    const [sourceBytes, exportBytes] = await Promise.all([fs.readFile(source), fs.readFile(output)]);
    const hash = sha256(exportBytes);
    const now = new Date().toISOString();
    await fs.writeFile(manifest, JSON.stringify({
      schema_version: 1, source: "release-fixture.md", source_sha256: sha256(sourceBytes),
      source_byte_size: sourceBytes.length, generated_at: now,
      outputs: [{ format: "hwpx", path: path.relative(workspace, output), status: "ready", sha256: hash, byte_size: exportBytes.length }],
    }));
    await fs.appendFile(path.join(workspace, "workspace.config.yaml"), "\nshare_outbox:\n  root: shared\n");
    await fs.writeFile(receipt, JSON.stringify({
      schema: "share-outbox-receipt/v1", source: output, output: copy, created_at: now, sha256: `sha256:${hash}`,
    }) + "\n");
    const initial = createInitialStudioState(null);
    await fs.writeFile(statePath, JSON.stringify({
      ...initial, docId: "release-fixture", updatedAt: now,
      source: { ...initial.source, mode: "activeDocument", documentPath: source, title },
      hwpFields: { ...initial.hwpFields, status: "filled", lastOutputPath: filled },
      export: { ...initial.export, manifestPath: manifest },
    }));

    await openNativeMode("studio");
    await browser.waitUntil(() => browser.execute((expected) => {
      const button = Array.from(document.querySelectorAll<HTMLButtonElement>(".studio-state-list button"))
        .find((item) => item.querySelector("span")?.textContent === expected);
      button?.click();
      return Boolean(button);
    }, title), { timeout: 30_000, timeoutMsg: "The Studio session fixture is missing" });
    await clickLabel(".studio-header-actions", ["Release status", "릴리스 상태"]);
    await browser.waitUntil(() => browser.execute((expected) =>
      document.querySelector(".studio-release-status")?.textContent?.includes(expected) ?? false, author), {
      timeout: 30_000, timeoutMsg: "Studio did not report the staged copy's author",
    });
    await clickLabel(".studio-release-status", ["Remove personal metadata", "개인 메타데이터 제거"]);
    await browser.waitUntil(() => browser.execute(() => {
      const stages = document.querySelectorAll(".studio-release-status ol > li");
      return stages.length === 5 && Array.from(stages).every((row) =>
        ["Done", "완료"].includes(row.querySelector("p")?.textContent ?? ""));
    }), { timeout: 30_000, timeoutMsg: "The staged copy and receipt did not become ready" });

    const info = JSON.parse(execFileSync(ahwp, ["info", "--json", copy], { encoding: "utf8" }));
    assert.ok(!info.metadata?.author || info.metadata.author === "hwp-cli");
    assert.deepEqual(await fs.readFile(source), sourceBytes);
    assert.deepEqual(await fs.readFile(output), exportBytes);
    assert.notEqual(sha256(await fs.readFile(copy)), hash);

    await fs.appendFile(source, "\nUpdated after export.\n");
    await clickLabel(".studio-release-status", ["Refresh", "새로고침"]);
    await browser.waitUntil(() => browser.execute(() => {
      const rows = [...document.querySelectorAll(".studio-release-status ol > li")];
      return rows.length === 5 && rows.slice(2).every((row) =>
        ["Stale", "최신 아님"].includes(row.querySelector("p")?.textContent ?? ""));
    }), { timeout: 30_000, timeoutMsg: "Source update did not mark the export, staged copy, and receipt stale" });
  });
});
