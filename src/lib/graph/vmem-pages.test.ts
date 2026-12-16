import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { expect, it } from "vitest";

it("keeps browser page declarations in sync with the graph client's provider", () => {
  const resolve = createRequire(import.meta.url).resolve;
  const provider = createRequire(resolve("@staix/vault-mem-ui/package.json")).resolve("@staix/vault-mem/ui-plugin");
  const declarations = readFileSync(join(dirname(provider), "panel-types.ts"), "utf8");
  const local = readFileSync(join(import.meta.dirname, "vmem-pages.d.ts"), "utf8");
  const start = "export interface GraphNodeColumns";
  expect(local).toContain(start);
  expect(declarations).toContain(local.slice(local.indexOf(start)).trim());
});
