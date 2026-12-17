/// <reference path="../../../node_modules/@staix/vault-mem-ui/src/graph/layout/fa2.d.ts" />
// Use only the worker shipped in the pinned graph package. The full panel
// bundle would also include a second UI and its dynamic worker constructor.
import { runLayoutWorker } from "../../../node_modules/@staix/vault-mem-ui/src/graph/layout/worker";

runLayoutWorker();
