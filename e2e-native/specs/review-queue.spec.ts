import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import type {} from "webdriverio";
import { fixtureRootDir } from "../helpers/fixtureWorkspace";
import { openNativeMode } from "../helpers/workspaceNavigation";

const execute = promisify(execFile);

describe("native review queue", () => {
  it("reads a real nonzero job exit and offers the owning Jobs view", async () => {
    assert.ok(process.env.MARU_NATIVE_E2E_HOME);
    const workPath = path.join(fixtureRootDir(), "workspace");
    const stateDir = path.join(workPath, ".maru");
    await fs.mkdir(stateDir, { recursive: true });
    await fs.writeFile(path.join(stateDir, "jobs.json"), JSON.stringify({
      schema: 1,
      jobs: [{
        id: "review-queue-failure", title: "Native review failure", enabled: false,
        program: { command: "/bin/sh", args: ["-c", "printf 'native failure tail\n' >&2; exit 23"], env: {} },
        schedule: { hour: 0, minute: 0, recoveryIntervalSeconds: 0, recoveryMode: "repeat", runAtLoad: false },
        logs: { dir: ".maru/native-review-logs" },
      }],
    }));
    await assert.rejects(
      execute(path.resolve("src-tauri/target/debug/maru"), ["--maru-cli", "jobs", "exec", "review-queue-failure"],
        { cwd: workPath, env: process.env, timeout: 10_000 }),
      (error: unknown) => (error as { code?: number }).code === 23,
    );
    await openNativeMode("review");
    await browser.waitUntil(() => browser.execute(() => {
      const button = [...document.querySelectorAll<HTMLButtonElement>(".review-queue-row button")]
        .find((row) => row.textContent?.includes("Native review failure"));
      button?.focus();
      return Boolean(button);
    }), { timeout: 30_000, timeoutMsg: "The review queue did not list the real failed job" });
    await browser.waitUntil(() => browser.execute(() => {
      const text = document.querySelector(".review-queue")?.textContent ?? "";
      return text.includes("Native review failure") && text.includes("23") && text.includes("native failure tail");
    }), { timeout: 30_000, timeoutMsg: "The review queue did not display the real job failure and log" });
  }).timeout(75_000);
});
