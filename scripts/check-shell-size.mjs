import { readFileSync } from "node:fs";

// Baseline a38660f4. Lower a ceiling when its shell file shrinks.
const ceilings = { "src/App.tsx": 9113, "src/styles.css": 18784 };

for (const [path, ceiling] of Object.entries(ceilings)) {
  const source = readFileSync(path, "utf8");
  const lines = source === "" ? 0 : source.split("\n").length - Number(source.endsWith("\n"));
  const measurement = `${path}: ${lines} lines (ceiling ${ceiling})`;
  if (lines > ceiling) {
    console.error(`shell-size: FAIL ${measurement}; move code out of the shell`);
    process.exitCode = 1;
  } else {
    const hint = lines < ceiling ? `; lower the ceiling to ${lines}` : "";
    console.log(`shell-size: PASS ${measurement}${hint}`);
  }
}
