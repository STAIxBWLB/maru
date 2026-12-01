import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";

const script = fileURLToPath(new URL("./check-shell-size.mjs", import.meta.url));

function check(appLines: number, cssLines: number) {
  const root = mkdtempSync(join(tmpdir(), "maru-shell-size-"));
  try {
    mkdirSync(join(root, "src"));
    writeFileSync(join(root, "src/App.tsx"), "line\n".repeat(appLines));
    writeFileSync(join(root, "src/styles.css"), "line\n".repeat(cssLines).trimEnd());
    return spawnSync(process.execPath, [script], { cwd: root, encoding: "utf8" });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

it.each([
  [9114, 18784, "src/App.tsx: 9114 lines (ceiling 9113)"],
  [9113, 18785, "src/styles.css: 18785 lines (ceiling 18784)"],
] as const)("rejects a shell over either ceiling (%s, %s)", (app, css, reason) => {
  const result = check(app, css);
  expect(result.status).toBe(1);
  expect(result.stderr).toContain(reason);
});

it("passes the ceiling and prints a smaller value without requiring a final newline", () => {
  const result = check(9113, 18783);
  expect(result.status).toBe(0);
  expect(result.stdout).toContain("src/App.tsx: 9113 lines (ceiling 9113)");
  expect(result.stdout).toContain("lower the ceiling to 18783");
});
