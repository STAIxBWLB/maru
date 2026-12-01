// Plan 08-27: native Git and workspace-scan responsiveness proof.
//
// What this spec proves, in order:
//  1. Idle calibration: three rounds of fixed-cadence webview-timed samples
//     of the same-runtime async probe and the unrelated production
//     parse_korean_date_cmd ('내일' against a fixed now must return the exact
//     next-day instant — a no-op wrapper cannot pass).
//  2. Thresholds frozen from calibration BEFORE any loaded run.
//  3. blocking_async negative control: the same three real operations routed
//     back onto the two async workers must violate the frozen probe bounds;
//     a green harness without this red control is not accepted.
//  4. Isolated fixed run: three full rounds while git_status x2 and scan_vault
//     (2000-file tree) overlap
//     inside their real blocking closures; loaded/recovery p95 and max stall
//     must meet the frozen bounds with zero missing samples.
// Retired Skills synchronization and source-removal cases are no longer part
// of the app surface. The separate task-completion safety spec remains.
import assert from "node:assert/strict";
import { realpath } from "node:fs/promises";
import path from "node:path";
import type {} from "webdriverio";

import { FIXTURE_VAULT_TREE_FILES, readFixtureMetadata, saturationFixturePaths } from "../helpers/fixtureWorkspace";
import {
  buildRevision,
  frozenBound,
  MAX_STALL_MS,
  readArtifact,
  roundStats,
  runIsolatedRound,
  runNegativeRound,
  sha256File,
  WINDOW_SAMPLES,
  writeArtifact,
  type HarnessBridge,
  type RoundResult,
  type SaturationOpsConfig,
} from "../helpers/responsivenessSamples";

const TEST_TIMEOUT_MS = 300_000;

interface BridgeCallResult {
  ok: boolean;
  value?: unknown;
  error?: string;
}

/** One awaited bridge call: a single WebDriver round trip whose promise
 *  settles inside the webview. */
async function bridgeCall<T>(method: string, ...args: unknown[]): Promise<T> {
  const result = await browser.executeAsync(
    (name: string, callArgs: unknown[], done: (outcome: BridgeCallResult) => void) => {
      const bridge = window.__MARU_NATIVE_E2E__ as unknown as Record<string, (...call: unknown[]) => Promise<unknown>> | undefined;
      const fn = bridge?.[name];
      if (typeof fn !== "function") {
        done({ ok: false, error: `bridge method missing: ${name}` });
        return;
      }
      Promise.resolve(fn(...callArgs)).then(
        (value) => done({ ok: true, value }),
        (error: unknown) =>
          done({
            ok: false,
            error:
              error && typeof error === "object" && "message" in error
                ? String((error as { message: unknown }).message)
                : String(error),
          }),
      );
    },
    method,
    args,
  );
  if (!result.ok) throw new Error(result.error ?? "bridge call failed");
  return result.value as T;
}

async function loadControl(request: Record<string, unknown>): Promise<Record<string, unknown>> {
  return bridgeCall<Record<string, unknown>>("loadControl", request);
}

async function armIsolated(ops: Array<Record<string, unknown>>): Promise<void> {
  const status = await loadControl({ action: "arm", mode: "isolated", ops });
  assert.equal(Array.isArray(status.armed), true, JSON.stringify(status));
}

async function armBlockingAsync(): Promise<void> {
  const paths = saturationFixturePaths();
  const ops = [
    { op: "git_status", paths: [paths.repoA, paths.repoB] },
    { op: "scan_vault", paths: [paths.tree] },
  ];
  const status = await loadControl({ action: "arm", mode: "blockingAsync", ops });
  assert.deepEqual(
    status.armed,
    await Promise.all(ops.map(async ({ op, paths: inputs }) => ({
      op,
      mode: "blockingAsync",
      paths: await Promise.all(inputs.map((input) => realpath(input))),
    }))),
    JSON.stringify(status),
  );
}

async function disarmAndReset(): Promise<void> {
  await loadControl({ action: "disarm" });
  await loadControl({ action: "reset" });
}

function saturationConfig(): SaturationOpsConfig {
  const paths = saturationFixturePaths();
  return {
    repoA: paths.repoA,
    repoB: paths.repoB,
    tree: paths.tree,
    expectedEntries: FIXTURE_VAULT_TREE_FILES,
  };
}

function assertRoundOutcomes(round: RoundResult, config: SaturationOpsConfig, requireOverlap: boolean): void {
  assert.equal(round.ok, true, round.error ?? "round failed");
  const byOp = new Map(round.ops.map((op) => [op.op, op]));
  const gitA = byOp.get("git_status_a");
  const gitB = byOp.get("git_status_b");
  const scan = byOp.get("scan_vault");
  assert.ok(gitA?.ok && (gitA.modified ?? 0) >= 1, `git_status(repo A) must report real changes: ${JSON.stringify(gitA)}`);
  assert.ok(gitB?.ok && (gitB.modified ?? 0) >= 1, `git_status(repo B) must report real changes: ${JSON.stringify(gitB)}`);
  assert.ok(scan?.ok && (scan.entries ?? 0) >= config.expectedEntries, `scan_vault must scan the whole ${config.expectedEntries}-file tree: ${JSON.stringify(scan)}`);
  if (requireOverlap) {
    const status = round.loadStatus as { maxConcurrent?: number; windows?: Record<string, Array<[number, number]>> };
    assert.equal(status.maxConcurrent, 3, `three operations must overlap, got ${JSON.stringify(status.maxConcurrent)}`);
    for (const op of ["git_status_a", "git_status_b", "scan_vault"]) {
      assert.ok((status.windows?.[op === "git_status_a" || op === "git_status_b" ? "git_status" : op]?.length ?? 0) >= 1, `missing overlap window for ${op}`);
    }
  }
  assert.equal(round.workerCount, 2, `installed runtime must report exactly two workers, got ${round.workerCount}`);
}

interface ThresholdsFile {
  plan: string;
  kind: string;
  frozenAt: string;
  buildRevision: string;
  formula: string;
  series: {
    probe: { idleP95Calibrated: number; bound: number };
    parse: { idleP95Calibrated: number; bound: number };
  };
  maxStallMs: number;
  windowSamples: number;
  maxMissingSamples: number;
  workerCount: number;
}

function assertWithinThresholds(round: RoundResult, thresholds: ThresholdsFile, label: string): void {
  const stats = roundStats(round);
  for (const series of ["probe", "parse"] as const) {
    const bound = thresholds.series[series].bound;
    for (const window of ["loaded", "recovery"] as const) {
      const windowStats = stats[series][window];
      assert.equal(windowStats.missing, 0, `${label}/${series}/${window}: missing samples`);
      assert.equal(windowStats.count, thresholds.windowSamples, `${label}/${series}/${window}: sample count`);
      assert.ok(
        windowStats.p95 <= bound,
        `${label}/${series}/${window} p95 ${windowStats.p95}ms exceeds frozen bound ${bound}ms`,
      );
    }
  }
  assert.ok(
    stats.maxStall <= thresholds.maxStallMs,
    `${label}: max stall ${stats.maxStall}ms exceeds ${thresholds.maxStallMs}ms`,
  );
}

describe("native Git and scan saturation harness", () => {
  before(async () => {
    // One saturation round runs 10+ seconds of in-page sampling behind a
    // single executeAsync callback; the WebKit driver's default 30s script
    // timeout kills long rounds mid-window and every later test then reads a
    // wedged session. Raise the script timeout below the 120s mocha backstop.
    await browser.setTimeout({ script: 110_000 });
    // App.tsx's mount effect installs the bridge; the session can open before
    // React mounts, and the samplers check the bridge only once.
    await browser.waitUntil(
      () =>
        browser.execute(
          () => typeof (window as unknown as { __MARU_NATIVE_E2E__?: HarnessBridge }).__MARU_NATIVE_E2E__?.asyncProbe === "function",
        ),
      {
        timeout: 60_000,
        interval: 250,
        timeoutMsg:
          "responsiveness bridge never installed — the app is serving a frontend built without VITE_NATIVE_E2E=1, " +
          "or App.tsx's installNativeE2eHarness effect did not run",
      },
    );
  });

  after(async () => {
    await disarmAndReset().catch(() => {});
  });

  it("calibrates idle responsiveness over three rounds with real command outcomes", async () => {
    const config = saturationConfig();
    const rounds: RoundResult[] = [];
    for (let index = 0; index < 3; index += 1) {
      const round = await runIsolatedRound(config, `calibration-${index + 1}`);
      // Calibration arms nothing: operations must still succeed through the
      // real registrations without the load window.
      const byOp = new Map(round.ops.map((op) => [op.op, op]));
      assert.equal(round.ok, true, round.error);
      assert.ok((byOp.get("git_status_a")?.modified ?? 0) >= 1);
      assert.ok((byOp.get("scan_vault")?.entries ?? 0) >= config.expectedEntries);
      assert.ok(round.idle.probe.every((sample) => sample.ok), "idle probe samples must all settle");
      assert.ok(round.idle.parse.every((sample) => sample.ok), "idle parse samples must all return the exact next-day instant");
      rounds.push(round);
    }
    const stats = rounds.map((round) => roundStats(round));
    const calibration = {
      plan: "08-27",
      kind: "idle-calibration",
      buildRevision: buildRevision(),
      generatedAt: new Date().toISOString(),
      cadenceMs: 25,
      warmupSamples: 40,
      windowSamples: WINDOW_SAMPLES,
      fixture: await readFixtureMetadata(),
      rounds: rounds.map((round, index) => ({ round: index + 1, raw: round, stats: stats[index] })),
      idleP95: {
        probe: Math.max(...stats.map((entry) => entry.probe.idle.p95)),
        parse: Math.max(...stats.map((entry) => entry.parse.idle.p95)),
      },
      idleMaxStall: Math.max(...stats.map((entry) => Math.max(entry.probe.idle.max, entry.parse.idle.max))),
      workerCount: rounds[0].workerCount,
    };
    await writeArtifact("calibration.json", calibration);
    assert.equal(calibration.workerCount, 2, "calibration must observe the installed two-worker runtime");
  }).timeout(TEST_TIMEOUT_MS);

  it("freezes responsiveness thresholds from calibration before any loaded run", async () => {
    const calibration = await readArtifact<{ idleP95: { probe: number; parse: number }; windowSamples: number }>("calibration.json");
    const thresholds: ThresholdsFile = {
      plan: "08-27",
      kind: "frozen-thresholds",
      frozenAt: new Date().toISOString(),
      buildRevision: buildRevision(),
      formula: "per series: loaded/recovery p95 <= max(calibrated idle p95 * 2, calibrated idle p95 + 25ms); max stall <= 250ms",
      series: {
        probe: { idleP95Calibrated: calibration.idleP95.probe, bound: frozenBound(calibration.idleP95.probe) },
        parse: { idleP95Calibrated: calibration.idleP95.parse, bound: frozenBound(calibration.idleP95.parse) },
      },
      maxStallMs: MAX_STALL_MS,
      windowSamples: calibration.windowSamples,
      maxMissingSamples: 0,
      workerCount: 2,
    };
    assert.ok(thresholds.series.probe.bound > 0 && thresholds.series.parse.bound > 0);
    await writeArtifact("thresholds.json", thresholds);
  }).timeout(60_000);

  it("blocking_async negative control violates the frozen probe latency bounds", async () => {
    const thresholds = await readArtifact<ThresholdsFile>("thresholds.json");
    const config = saturationConfig();
    let violation = false;
    let round: RoundResult | null = null;
    try {
      await armBlockingAsync();
      round = await runNegativeRound(config);
      assert.equal(round.ok, true, round.error);
      const stats = roundStats(round);
      const probeViolation = stats.probe.loaded.p95 > thresholds.series.probe.bound || stats.probe.loaded.max > thresholds.maxStallMs;
      assert.ok(
        probeViolation,
        `negative control must violate the frozen probe bound (${thresholds.series.probe.bound}ms): loaded p95=${stats.probe.loaded.p95}ms max=${stats.probe.loaded.max}ms`,
      );
      violation = true;
    } finally {
      await disarmAndReset();
    }
    const restored = await loadControl({ action: "status" });
    assert.equal((restored.armed as unknown[]).length, 0, "isolated mode must be restored after the negative control");
    await writeArtifact("negative-control.json", {
      plan: "08-27",
      kind: "blocking-async-negative-control",
      buildRevision: buildRevision(),
      generatedAt: new Date().toISOString(),
      violatedFrozenBounds: violation,
      thresholds,
      stats: round ? roundStats(round) : null,
      raw: round,
      restoredStatus: restored,
    });
    assert.equal(violation, true, "negative control produced no latency-bound violation");
  }).timeout(TEST_TIMEOUT_MS);

  it("isolated saturation meets frozen bounds across three full rounds", async () => {
    const thresholds = await readArtifact<ThresholdsFile>("thresholds.json");
    const config = saturationConfig();
    const thresholdPath = path.resolve("artifacts/native-responsiveness/thresholds.json");
    const thresholdHash = await sha256File(thresholdPath);
    const rounds: RoundResult[] = [];
    for (let index = 0; index < 3; index += 1) {
      await armSaturationIsolated();
      let round: RoundResult;
      try {
        round = await runIsolatedRound(config, `fixed-${index + 1}`);
      } finally {
        await disarmAndReset();
      }
      assertRoundOutcomes(round, config, true);
      assertWithinThresholds(round, thresholds, `fixed-round-${index + 1}`);
      rounds.push(round);
    }
    await writeArtifact("fixed-run.json", {
      plan: "08-27",
      kind: "isolated-fixed-run",
      buildRevision: buildRevision(),
      generatedAt: new Date().toISOString(),
      thresholdHash,
      thresholds,
      rounds: rounds.map((round, index) => ({ round: index + 1, raw: round, stats: roundStats(round) })),
    });
  }).timeout(TEST_TIMEOUT_MS);

});

async function armSaturationIsolated(): Promise<void> {
  const paths = saturationFixturePaths();
  await armIsolated([
    { op: "git_status", paths: [paths.repoA, paths.repoB] },
    { op: "scan_vault", paths: [paths.tree] },
  ]);
}
