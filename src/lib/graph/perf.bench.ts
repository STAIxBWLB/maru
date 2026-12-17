// The client owns layout and analysis. Benchmark the scanner and host conversion.
import { bench, describe } from "vitest";
import { buildAdjacency, buildVaultGraph } from "./model";
import { GRAPH_FIXTURES } from "./fixtures";
import { projectGraph } from "./snapshot";

const modelEntries = GRAPH_FIXTURES.stress();
const model = buildVaultGraph(modelEntries);

describe(`graph 10k nodes / ${model.edges.length} edges`, () => {
  bench("buildVaultGraph (<500ms budget)", () => {
    buildVaultGraph(modelEntries);
  });

  bench("projectGraph (columnar pages)", () => {
    projectGraph(model, "workspace", "bench");
  });

  bench("buildAdjacency cold (<50ms budget)", () => {
    buildAdjacency({ ...model });
  });
});
