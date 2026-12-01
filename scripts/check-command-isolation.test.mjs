import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { applyRegistrationAdditions, applyRegistrationRelocations, checkPluginEvidence, createCurrentRegistrationManifest, filterHistoricalRegistrations, maskRust, parseArgs } from "./check-command-isolation.mjs";

import { HWPED_SAVE_CASES, parseHwpedSaveBehavior } from "./record-hwped-save-isolation.mjs";
import { HWPED_FORM_BOUNDARY_CASE, HWPED_FORM_CASES, parseHwpedFormBehavior } from "./record-hwped-form-isolation.mjs";

test("relocation requires the exact historical command owner and keeps the wire inventory size", () => {
  const original = { plan: "08-03", module: "src-tauri/src/skill_host/store.rs" };
  const owners = new Map([["skills_list_skills", original]]);
  const rows = new Map([["skills_list_skills", { module: original.module, originalDisposition: "CONVERT" }]]);
  const move = {
    name: "skills_list_skills", fromOwner: original.plan, fromModule: original.module,
    owner: "08-24", module: "src-tauri/src/skill_resolver.rs", reason: "Read-only resolver owns the catalog",
  };
  assert.throws(() => applyRegistrationRelocations(rows, owners, [{ ...move, fromOwner: "08-04" }]),
    /Invalid explicit relocation/);
  const archived = applyRegistrationRelocations(rows, owners, [move]);
  assert.deepEqual(archived.get(move.name), original);
  assert.deepEqual(owners.get(move.name), { plan: move.owner, module: move.module });
  assert.equal(rows.get(move.name).originalDisposition, "CONVERT");
  assert.equal(rows.size, 1);
});

const CHECKER = fileURLToPath(new URL("./check-command-isolation.mjs", import.meta.url));
const PHASE = ".planning/milestones/v1.1-phases/08-main-thread-responsiveness";
const MOD = "src-tauri/src/model.rs";
const protectedRun = (handlers) => `fn run() { builder.channel_interceptor(crate::channel_delivery::intercept).invoke_handler(crate::ipc_policy::restrict_app_commands(tauri::generate_handler![${handlers}])); }`;
const integrationModules = ["skill_host/store", "skill_host/env", "skill_host/dispatch", "git", "dot_sync", "mission_state", "agent_host/event_store"];
function fixture(t, specs = [{ name: "sample", plan: "06", module: MOD }]) {
  const root = mkdtempSync(join(tmpdir(), "maru-command-evidence-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (path, value) => { mkdirSync(dirname(join(root, path)), { recursive: true }); writeFileSync(join(root, path), typeof value === "string" ? value : JSON.stringify(value, null, 2)); };
  const grouped = Map.groupBy(specs, (spec) => spec.module);
  for (const [module, entries] of grouped) {
    write(module, entries.map(({ name, disposition = "CONVERT" }) => `
#[tauri::command]
pub ${disposition === "CONVERT" ? "async " : ""}fn ${name}() -> u32 {
  ${disposition === "CONVERT" ? `tauri::async_runtime::spawn_blocking(move || ${name}_blocking()).await.unwrap()` : "1"}
}
fn ${name}_blocking() -> u32 { std::fs::read("synthetic").unwrap().len() as u32 }
#[cfg(test)]
mod tests_${name} {
  #[test]
  fn ${name}_behavior() { assert_eq!(super::${name}_blocking(), 1); }
}
`).join("\n"));
  }
  const pathOf = ({ module, name }) => module.replace(/^src-tauri\/src\//, "").replace(/\/mod\.rs$|\.rs$/, "").replaceAll("/", "::") + "::" + name;
  write("src-tauri/src/lib.rs", protectedRun(specs.map(pathOf).join(",")));
  write(`${PHASE}/08-COMMAND-INVENTORY.md`, specs.map(({ name, module, disposition = "CONVERT" }) => `| \`${name}\` | \`${module}:1\` | sync | **${disposition}**: research |`).join("\n"));
  write(`${PHASE}/08-PLAN-MAP.md`, specs.map(({ plan, module, name }) => `| 08-${plan} | \`${module}\` | \`${name}\` |`).join("\n"));
  const shards = new Map();
  for (const spec of specs) {
    const { name, module, plan, disposition = "CONVERT" } = spec;
    if (!shards.has(plan)) shards.set(plan, { plan: `08-${plan}`, moduleIntegrationOwner: `08-${plan}`, commands: [] });
    const row = {
      name, module, registrationPath: `src-tauri/src/lib.rs::${pathOf(spec)}`, originalDisposition: disposition,
      disposition: disposition === "CONVERT" ? "ISOLATED" : disposition,
      helperChain: [`${module}::${name} -> ${name}_blocking; inspected finite I/O path`, `${module}::${name}_blocking uses std::fs::read in the worker`],
      workerBoundary: disposition === "CONVERT" ? `${module}::${name} -> tauri::async_runtime::spawn_blocking awaited owned worker` : "UI platform main-thread dispatch or pure bounded model with fixed one item",
      syncCallers: [`${module}::${name}_blocking remains available to synchronous domain tests`],
      mutationKey: "read-only; no mutation",
      tests: [{ command: `cargo test --manifest-path src-tauri/Cargo.toml --lib ${name}_behavior`, passed: 1, failed: 0, ignored: 0 }],
      processingCaller: { path: "src/lib/model.ts::invoke", payload: "Real returned result, classified success and retained errors", terminalNoticeOwner: "model action store", classifier: "Classify fulfilled domain success/failure", successRetention: "Retain successful sibling data", failureReasons: "Expose actionable reason from domain payload", singleTerminalNoticeOwner: true },
      evidence: { behaviorCases: [`tests_${name}::${name}_behavior`], bounds: "Fixed one-item model bound or finite worker I/O" },
    };
    shards.get(plan).commands.push(row);
  }
  write("src/lib/model.ts", "export const invoke = () => 1;\n");
  const save = () => { for (const [plan, shard] of shards) write(`docs/performance/phase08-${plan}.json`, shard); };
  save();
  return { root, write, specs, shards, save, row: shards.values().next().value.commands[0], read: (path) => readFileSync(join(root, path), "utf8"), run: (...args) => spawnSync(process.execPath, [CHECKER, ...args, "--expected-count", String(specs.length)], { cwd: root, encoding: "utf8" }) };
}
function pass(result) { assert.equal(result.status, 0, result.stderr || result.stdout); assert.match(result.stdout, /PASS/); }
function fail(result, reason) { assert.notEqual(result.status, 0, result.stdout); assert.match(result.stderr, reason); }

test("valid isolated command resolves physical worker, helper and behavior case", (t) => { const f = fixture(t); pass(f.run("--plan", "06")); });
test("valid bounded model and UI dispositions pass", (t) => {
  const f = fixture(t, [{ name: "pure", plan: "06", module: MOD, disposition: "RETAIN" }, { name: "ui", plan: "06", module: MOD, disposition: "UI" }]);
  pass(f.run("--plan", "06"));
});
test("missing exact assigned command fails", (t) => { const f = fixture(t); f.shards.get("06").commands = []; f.save(); fail(f.run("--plan", "06"), /missing\/extra/); });
test("duplicate command row fails even with the same row count", (t) => {
  const f = fixture(t, [{ name: "a", plan: "06", module: MOD }, { name: "b", plan: "06", module: MOD }]);
  f.shards.get("06").commands[1] = structuredClone(f.row); f.save(); fail(f.run("--plan", "06"), /Duplicate evidence/);
});
test("unknown command row fails", (t) => { const f = fixture(t); f.row.name = "invented"; f.save(); fail(f.run("--plan", "06"), /unknown\/unowned/); });
test("wrong exclusive owner fails", (t) => { const f = fixture(t); f.row.module = "src-tauri/src/other.rs"; f.save(); fail(f.run("--plan", "06"), /wrong exclusive owner/); });
test("AUDIT cannot pass final disposition", (t) => { const f = fixture(t); f.row.disposition = "AUDIT"; f.save(); fail(f.run("--plan", "06"), /AUDIT/); });
test("CONVERT cannot be relabeled as bounded", (t) => { const f = fixture(t); f.row.disposition = "RETAIN"; f.save(); fail(f.run("--plan", "06"), /CONVERT requires/); });
test("empty evidence fails", (t) => { const f = fixture(t); f.row.evidence = {}; f.save(); fail(f.run("--plan", "06"), /empty evidence/); });
test("missing physical helper path fails", (t) => { const f = fixture(t); f.row.helperChain.push("src-tauri/src/missing.rs::helper"); f.save(); fail(f.run("--plan", "06"), /Missing source\/helper path/); });
test("missing physical helper symbol fails", (t) => { const f = fixture(t); f.row.helperChain.push(`${MOD}::ghost`); f.save(); fail(f.run("--plan", "06"), /missing physical symbol/); });
test("comment-only helper symbol does not count", (t) => { const f = fixture(t); f.write(MOD, f.read(MOD) + "\n// fn ghost() {}\n"); f.row.helperChain.push(`${MOD}::ghost`); f.save(); fail(f.run("--plan", "06"), /missing physical symbol/); });
test("stale registration path fails", (t) => { const f = fixture(t); f.row.registrationPath += "_old"; f.save(); fail(f.run("--plan", "06"), /stale registrationPath/); });
test("changed original disposition fails", (t) => { const f = fixture(t); f.row.originalDisposition = "AUDIT"; f.save(); fail(f.run("--plan", "06"), /changed original disposition/); });
test("command(async) attribute on synchronous blocking body fails", (t) => {
  const f = fixture(t); f.write(MOD, f.read(MOD).replace("#[tauri::command]", "#[tauri::command(async)]").replace("pub async fn sample", "pub fn sample"));
  fail(f.run("--plan", "06"), /blocking command\(async\)\/sync registration/);
});
test("spawn_blocking mentioned in a string is not a boundary", (t) => {
  const f = fixture(t); f.write(MOD, f.read(MOD).replace("tauri::async_runtime::spawn_blocking(move || sample_blocking()).await.unwrap()", 'let note = "spawn_blocking().await"; sample_blocking()'));
  fail(f.run("--plan", "06"), /missing actual spawn_blocking/);
});
test("worker must be awaited before command completion", (t) => { const f = fixture(t); f.write(MOD, f.read(MOD).replace(".await.unwrap()", ".unwrap()")); fail(f.run("--plan", "06"), /await completion/); });
test("omitted indirect helper in isolated evidence fails", (t) => { const f = fixture(t); f.row.helperChain = [`${MOD}::sample worker boundary reviewed`]; f.save(); fail(f.run("--plan", "06"), /omitted indirect helper/); });
test("omitted indirect blocking helper behind RETAIN fails", (t) => {
  const f = fixture(t, [{ name: "sample", plan: "06", module: MOD, disposition: "RETAIN" }]);
  f.write(MOD, f.read(MOD).replace("-> u32 {\n  1", "-> u32 {\n  middle()") + "\nfn middle() -> u32 { sample_blocking() }\n");
  f.row.helperChain = [`${MOD}::sample bounded model entry`]; f.save(); fail(f.run("--plan", "06"), /blocking operation in retained\/UI helper chain/);
});
test("UI requires positive affinity evidence", (t) => { const f = fixture(t, [{ name: "ui", plan: "06", module: MOD, disposition: "UI" }]); f.row.workerBoundary = "safe"; f.save(); fail(f.run("--plan", "06"), /UI lacks positive affinity/); });
test("RETAIN requires positive bounds", (t) => { const f = fixture(t, [{ name: "pure", plan: "06", module: MOD, disposition: "RETAIN" }]); f.row.workerBoundary = "safe"; f.row.evidence = { behaviorCases: ["pure_behavior"] }; f.save(); fail(f.run("--plan", "06"), /RETAIN lacks positive bound/); });
test("compile check alone cannot replace nonzero behavior tests", (t) => { const f = fixture(t); f.row.tests = [{ command: "cargo check --lib", exitCode: 0 }]; f.save(); fail(f.run("--plan", "06"), /no nonzero passing behavioral tests/); });
for (const [field, value] of [["passed", 0], ["failed", 1], ["ignored", 1], ["skipped", 1]]) test(`behavior ${field}=${value} fails closed`, (t) => { const f = fixture(t); f.row.tests[0][field] = value; f.save(); fail(f.run("--plan", "06"), /zero\/failed\/skipped/); });
test("missing behavior test name fails", (t) => { const f = fixture(t); f.row.evidence.behaviorCases = ["invented_behavior"]; f.save(); fail(f.run("--plan", "06"), /missing physical behavior-test/); });
test("test selector unrelated to named case fails", (t) => { const f = fixture(t); f.row.tests[0].command = "cargo test --lib unrelated"; f.save(); fail(f.run("--plan", "06"), /not covered by a recorded passing selector/); });
test("missing synchronous caller evidence fails", (t) => { const f = fixture(t); f.row.syncCallers = []; f.save(); fail(f.run("--plan", "06"), /empty syncCallers/); });
test("missing processing outcome owner fails", (t) => { const f = fixture(t); delete f.row.processingCaller.terminalNoticeOwner; f.save(); fail(f.run("--plan", "06"), /processingCaller.terminalNoticeOwner/); });
test("new unowned production registration fails", (t) => { const f = fixture(t); f.write(MOD, f.read(MOD) + "\npub fn surprise() {}\n"); f.write("src-tauri/src/lib.rs", protectedRun("model::sample, model::surprise")); fail(f.run("--plan", "06"), /New production registration/); });
test("missing production registration fails", (t) => { const f = fixture(t); f.write("src-tauri/src/lib.rs", protectedRun("")); fail(f.run("--plan", "06"), /No generate_handler/); });
test("duplicate production registration fails", (t) => { const f = fixture(t); f.write("src-tauri/src/lib.rs", protectedRun("model::sample,model::sample")); fail(f.run("--plan", "06"), /Duplicate production/); });
test("production invoke_handler requires the app command policy wrapper", (t) => {
  const f = fixture(t);
  f.write("src-tauri/src/lib.rs", "fn run() { builder.invoke_handler(tauri::generate_handler![model::sample]); }");
  fail(f.run("--plan", "06"), /Production run\(\)\.invoke_handler must wrap/);
});
test("production run requires the application channel interceptor", (t) => {
  const f = fixture(t);
  f.write("src-tauri/src/lib.rs", "fn run() { builder.invoke_handler(crate::ipc_policy::restrict_app_commands(tauri::generate_handler![model::sample])); }");
  fail(f.run("--plan", "06"), /Production run\(\) must contain exactly one channel_interceptor/);
});
test("helper, comment and test-only interceptors do not protect production run", (t) => {
  const f = fixture(t);
  f.write("src-tauri/src/lib.rs", `
    fn helper() { builder.channel_interceptor(crate::channel_delivery::intercept); }
    // builder.channel_interceptor(channel_delivery::intercept)
    #[cfg(test)] mod tests {
      fn helper() { builder.channel_interceptor(crate::channel_delivery::intercept); }
    }
    fn run() { builder.invoke_handler(crate::ipc_policy::restrict_app_commands(tauri::generate_handler![model::sample])); }
  `);
  fail(f.run("--plan", "06"), /Production run\(\) must contain exactly one channel_interceptor/);
});
test("helper, comment and test-only wrappers do not protect production invoke_handler", (t) => {
  const f = fixture(t);
  f.write("src-tauri/src/lib.rs", `
    fn helper() { let _ = ipc_policy::restrict_app_commands(|invoke| invoke); }
    // ipc_policy::restrict_app_commands(tauri::generate_handler![model::sample])
    #[cfg(test)] mod tests {
      fn helper() { let _ = crate::ipc_policy::restrict_app_commands(|invoke| invoke); }
    }
    fn run() { builder.invoke_handler(tauri::generate_handler![model::sample]); }
  `);
  fail(f.run("--plan", "06"), /Production run\(\)\.invoke_handler must wrap/);
});
test("native feature commands use a separate positive allowlist", (t) => {
  const f = fixture(t); f.write(MOD, f.read(MOD) + "\n#[cfg(feature = \"native-e2e\")]\npub fn probe() {}\n");
  f.write("src-tauri/src/lib.rs", protectedRun('model::sample, #[cfg(feature = "native-e2e")] model::probe'));
  fail(f.run("--plan", "06"), /Native feature command missing separate allowlist/);
  f.write("docs/performance/phase08-native-allowlist.json", { commands: [{ name: "probe", registrationPath: "src-tauri/src/lib.rs::model::probe", feature: "native-e2e", reason: "synthetic observation only" }] });
  pass(f.run("--plan", "06"));
  f.write("src-tauri/src/lib.rs", protectedRun("model::sample, model::probe"));
  fail(f.run("--plan", "06"), /New production registration/);
});
test("reexports and same-name ipc wrappers resolve current physical definition", (t) => {
  const f = fixture(t); f.write("src-tauri/src/lib.rs", `use bridge::sample; ${protectedRun("sample")}`);
  f.write("src-tauri/src/bridge.rs", "pub use crate::model::sample;"); pass(f.run("--plan", "06"));
});
test("early-stage integration obligation passes without future overlay", (t) => {
  const f = fixture(t, [{ name: "sample", plan: "04", module: "src-tauri/src/skill_host/env.rs" }]);
  const shard = f.shards.get("04"); shard.moduleIntegrationOwner = "08-29"; shard.integrationRequired = "08-29"; f.save();
  pass(f.run("--plan", "04"));
  delete shard.integrationRequired; f.save(); fail(f.run("--plan", "04"), /missing explicit 08-29/);
});
test("final closure requires future integration overlay", (t) => { const f = fixture(t); fail(f.run("--all"), /phase08-29-integration.json/); });
test("overlay cannot inject duplicate inventory rows", (t) => { const f = fixture(t); f.write("docs/performance/phase08-29-integration.json", { plan: "08-29", commandCount: 1, commands: [f.row] }); fail(f.run("--integration", "29"), /cannot inject commands/); });

function overlayFixture(t) {
  const specs = integrationModules.map((module, i) => ({ name: `entry_${i}`, module: `src-tauri/src/${module}.rs`, plan: i < 5 ? "04" : i === 5 ? "16" : "17" }));
  specs[0].name = "skills_save_skill_file";
  specs[3].name = "git_sync_pull_rebase";
  specs.push({ name: "skills_sync_source", module: specs[0].module, plan: "04" });
  specs.push({ name: "rename_workspace_entry", module: "src-tauri/src/workspace_files.rs", plan: "06" });
  specs.push({ name: "trash_workspace_entries", module: "src-tauri/src/workspace_files.rs", plan: "06" });
  const f = fixture(t, specs);
  const shard = f.shards.get("04"); shard.moduleIntegrationOwner = "08-29"; shard.integrationRequired = "08-29";
  f.save();
  const entryRef = (name) => { const spec = specs.find((v) => v.name === name); return `${spec.module}::${name}`; };
  const pair = (writer, other, future = false) => ({ entryPair: future ? [writer, other] : [entryRef(writer), entryRef(other)], orders: ["writer-first", "other-first"], aliases: ["lexical", "symlink", "ancestor"], failureRelease: "Injected error releases admission", outcome: "Complete serial persisted fixture result", module: specs.find((v) => v.name === writer)?.module, tests: [{ command: `cargo test --lib ${writer}_behavior`, passed: 1, failed: 0 }], evidence: { behaviorCases: [`${writer}_behavior`] } });
  const overlay = {
    plan: "08-29", commandCount: specs.length,
    integrations: integrationModules.map((module, i) => {
      const spec = specs[i], ref = `${spec.module}::${spec.name}`;
      return { id: `integration-${i}`, module: spec.module, entrySymbols: [ref], commandRefs: [{ module: spec.module, name: spec.name }], stageOwner: "08-29", finalModuleOwner: i < 5 ? "08-29" : i === 5 ? "08-16" : "08-17", admissionEntry: ref, pathSources: [ref], lexicalPaths: ["fixture/whole-checkout", "fixture/registry.json"], aliasPaths: ["canonical fixture checkout and existing ancestor"], parentPreconditions: ["Existing parent identity rechecked after admission"], sourceReservationOrder: "Nonqueued source reservation before path admission", domainLockOrder: "Shared admission before all domain locks", lifetime: { scope: i === 1 || i === 2 ? "background" : "finite", admissionHeldThroughEffects: true, admissionHeldThroughRollback: true, backgroundCallbacksCovered: true, evidence: ref }, networkRegistryAvailability: { networkWork: true, registryReleasedDuringNetwork: true, registryReleasedDuringAdmissionWait: true, listAndMetadataRemoveProgress: true, sourceDuplicateReturnsBusy: true, batchBusySourceSkipped: true, evidence: ref }, writeSetCoverage: { wholeCheckout: true, gitDirectory: true, gitCommonDirectory: true, stagingRollback: true, registrySidecars: true }, testCases: [pair(spec.name, "rename_workspace_entry")], evidence: "Real synthetic fixture source/test paths" };
    }),
    documentRaceConsumer: { plan: "08-07", selector: "phase08_07_earlier_writer_document_races", requiredPairs: ["skills_save_skill_file", "skills_sync_source", "git_sync_pull_rebase"].flatMap((name) => ["save_document", "create_document"].map((target) => pair(name, target, true))) },
  };
  overlay.integrations[0].testCases = ["skills_save_skill_file", "skills_sync_source"].flatMap((writer) => ["rename_workspace_entry", "trash_workspace_entries"].map((other) => pair(writer, other)));
  overlay.integrations[3].testCases = ["rename_workspace_entry", "trash_workspace_entries"].map((other) => pair("git_sync_pull_rebase", other));
  const saveOverlay = () => f.write("docs/performance/phase08-29-integration.json", overlay);
  saveOverlay();
  return { ...f, overlay, saveOverlay };
}
test("integration29 accepts produced parent evidence with future document obligation", (t) => { const f = overlayFixture(t); pass(f.run("--integration", "29")); });
test("integration29 rejects missing module", (t) => { const f = overlayFixture(t); f.overlay.integrations.pop(); f.saveOverlay(); fail(f.run("--integration", "29"), /exactly seven/); });
test("integration29 rejects conflicting final ownership", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].finalModuleOwner = "08-03"; f.saveOverlay(); fail(f.run("--integration", "29"), /conflicting ownership/); });
test("integration29 rejects unknown commandRefs", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].commandRefs[0].name = "ghost"; f.saveOverlay(); fail(f.run("--integration", "29"), /invalid command reference/); });
test("integration29 rejects missing source symbol", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].pathSources = ["src-tauri/src/git.rs::ghost"]; f.saveOverlay(); fail(f.run("--integration", "29"), /missing physical symbol/); });
test("integration29 rejects missing real parent pair", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].testCases.pop(); f.saveOverlay(); fail(f.run("--integration", "29"), /missing skills_sync_source\/trash_workspace_entries pair/); });
test("integration29 rejects missing admission ordering", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].testCases[0].orders = ["writer-first"]; f.saveOverlay(); fail(f.run("--integration", "29"), /missing orders\/aliases/); });
test("integration29 rejects missing alias variant", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].testCases[0].aliases = ["lexical"]; f.saveOverlay(); fail(f.run("--integration", "29"), /missing orders\/aliases/); });
test("integration29 rejects zero real behavior tests", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].testCases[0].tests[0].passed = 0; f.saveOverlay(); fail(f.run("--integration", "29"), /zero\/failed\/skipped/); });
test("integration29 requires exact 07 obligation", (t) => { const f = overlayFixture(t); delete f.overlay.documentRaceConsumer; f.saveOverlay(); fail(f.run("--integration", "29"), /exact 07 document consumer/); });
test("final closure rejects missing 16/17 completed handoff", (t) => { const f = overlayFixture(t); fail(f.run("--all"), /completed handoff/); });
function completeFinal(f) {
  const module = "src-tauri/src/document.rs";
  const commands = [];
  let source = "";
  for (const name of ["save_document", "create_document"]) {
    const row = JSON.parse(JSON.stringify(f.row).replaceAll("skills_save_skill_file", name).replaceAll("skill_host/store.rs", "document.rs").replaceAll("skill_host::store", "document"));
    row.module = module;
    commands.push(row);
    f.specs.push({ name, module, plan: "07" });
    source += `
#[tauri::command]
pub async fn ${name}() -> u32 { tauri::async_runtime::spawn_blocking(move || ${name}_blocking()).await.unwrap() }
fn ${name}_blocking() -> u32 { std::fs::read("fixture").unwrap().len() as u32 }
#[cfg(test)] mod tests_${name} { #[test] fn ${name}_behavior() { assert_eq!(1, 1); } }
`;
    f.write(`${PHASE}/08-COMMAND-INVENTORY.md`, f.read(`${PHASE}/08-COMMAND-INVENTORY.md`) + `\n| \`${name}\` | \`${module}:1\` | sync | **CONVERT**: research |`);
    f.write(`${PHASE}/08-PLAN-MAP.md`, f.read(`${PHASE}/08-PLAN-MAP.md`) + `\n| 08-07 | \`${module}\` | \`${name}\` |`);
    f.write("src-tauri/src/lib.rs", f.read("src-tauri/src/lib.rs").replace("tauri::generate_handler![", `tauri::generate_handler![document::${name},`));
  }
  const selector = "phase08_07_earlier_writer_document_races";
  const cases = f.overlay.documentRaceConsumer.requiredPairs.map((pair) => {
    const [writer, target] = pair.entryPair;
    const behavior = `${writer}_versus_${target}_behavior`;
    const writerModule = f.specs.find((spec) => spec.name === writer).module;
    return { ...pair, entryPair: [`${writerModule}::${writer}`, `${module}::${target}`], module, tests: [{ command: `cargo test --lib ${selector}`, passed: 6, failed: 0, ignored: 0 }], evidence: { behaviorCases: [`${selector}::${behavior}`] } };
  });
  source += `\n#[cfg(test)] mod ${selector} {` + cases.map((record) => `\n#[test] fn ${record.evidence.behaviorCases[0].split("::").at(-1)}() { assert_eq!(1,1); }`).join("") + "\n}";
  f.write(module, source);
  f.shards.set("07", { plan: "08-07", moduleIntegrationOwner: "08-07", commands, crossDomainConsumers: [{ integration: "08-29", selector, testCases: cases }] });
  for (const [plan, index] of [["16", 5], ["17", 6]]) {
    const row = f.shards.get(plan).commands[0];
    f.shards.get(plan).moduleIntegrations = [{ integrationId: `integration-${index}`, status: "complete", module: row.module, entrySymbols: [`${row.module}::${row.name}`], tests: row.tests, evidence: row.evidence }];
  }
  f.overlay.commandCount = f.specs.length;
  f.save(); f.saveOverlay();
}
test("final closure passes with actual 07 consumer and tested 16/17 handoffs", (t) => { const f = overlayFixture(t); completeFinal(f); pass(f.run("--all")); });
test("final closure rejects missing actual 07 consumer even with completed handoffs", (t) => {
  const f = overlayFixture(t); completeFinal(f); delete f.shards.get("07").crossDomainConsumers; f.save(); fail(f.run("--all"), /Missing actual 07 crossDomainConsumers/);
});
test("final closure rejects untested handoff marked complete", (t) => {
  const f = overlayFixture(t); completeFinal(f); delete f.shards.get("16").moduleIntegrations[0].tests; f.save(); fail(f.run("--all"), /missing tests/);
});
test("final closure rejects document result missing pair or ancestor", (t) => {
  const f = overlayFixture(t); completeFinal(f); f.shards.get("07").crossDomainConsumers[0].testCases[0].aliases = ["lexical", "symlink"]; f.save(); fail(f.run("--all"), /ancestor variants/);
});
test("integration29 rejects missing ancestor alias", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].testCases[0].aliases = ["lexical", "symlink"]; f.saveOverlay(); fail(f.run("--integration", "29"), /missing orders\/aliases/); });
test("integration29 rejects registry exclusion held over network", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].networkRegistryAvailability.registryReleasedDuringNetwork = false; f.saveOverlay(); fail(f.run("--integration", "29"), /network registry exclusion violation/); });
test("integration29 rejects incomplete background callback lifetime", (t) => { const f = overlayFixture(t); delete f.overlay.integrations[2].lifetime.backgroundCallbacksCovered; f.saveOverlay(); fail(f.run("--integration", "29"), /background callback/); });
test("integration29 rejects abbreviated checkout write set", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].writeSetCoverage.wholeCheckout = false; f.saveOverlay(); fail(f.run("--integration", "29"), /abbreviated write set/); });
test("empty nested evidence and placeholders fail outside helperChain", (t) => {
  const f = fixture(t); f.row.evidence = { behaviorCases: ["sample_behavior"], safety: { review: "" } }; f.save(); fail(f.run("--plan", "06"), /empty evidence/);
  f.row.evidence.safety.review = "TODO: review this"; f.save(); fail(f.run("--plan", "06"), /unresolved placeholder/);
});
test("wrong nonstaged module integration owner fails", (t) => { const f = fixture(t); f.shards.get("06").moduleIntegrationOwner = "08-29"; f.save(); fail(f.run("--plan", "06"), /wrong final moduleIntegrationOwner/); });
test("blocking work before worker boundary fails", (t) => { const f = fixture(t); f.write(MOD, f.read(MOD).replace("tauri::async_runtime::spawn_blocking", 'std::fs::read("early").unwrap(); tauri::async_runtime::spawn_blocking')); fail(f.run("--plan", "06"), /blocking work before/); });
test("native registration feature gate does not excuse ungated definition", (t) => {
  const f = fixture(t); f.write(MOD, f.read(MOD) + "\npub fn probe() {}\n");
  f.write("src-tauri/src/lib.rs", protectedRun('model::sample, #[cfg(feature = "native-e2e")] model::probe'));
  f.write("docs/performance/phase08-native-allowlist.json", { commands: [{ name: "probe", registrationPath: "src-tauri/src/lib.rs::model::probe", feature: "native-e2e", reason: "synthetic observation only" }] });
  fail(f.run("--plan", "06"), /definition is not feature-gated/);
});
test("native module definition feature gate is accepted", (t) => {
  const f = fixture(t); f.write("src-tauri/src/probe.rs", "pub fn inspect() {}\n");
  f.write("src-tauri/src/lib.rs", `#[cfg(feature = "native-e2e")] mod probe; ${protectedRun('model::sample, #[cfg(feature = "native-e2e")] probe::inspect')}`);
  f.write("docs/performance/phase08-native-allowlist.json", { commands: [{ name: "inspect", registrationPath: "src-tauri/src/lib.rs::probe::inspect", feature: "native-e2e", reason: "synthetic observation only" }] });
  pass(f.run("--plan", "06"));
});
test("Rust mask preserves offsets and ignores nested comments, raw strings and lifetimes", () => {
  const source = '/* outer /* nested } */ } */ fn real<\'a>() { let x = r##" } // \" "##; let y = "{"; }';
  const masked = maskRust(source); assert.equal(masked.length, source.length); assert.equal(masked.match(/\{/g).length, 1); assert.equal(masked.match(/\}/g).length, 1); assert.match(masked, /real<'a>/);
});
test("CLI rejects missing/mixed/unknown modes and invalid counts", () => {
  for (const args of [[], ["--all", "--plan", "04"], ["--plan"], ["--plan", "29"], ["--integration", "07"], ["--all", "--expected-count", "0"], ["--refresh-current-manifest", "--all"], ["--wat"]]) assert.throws(() => parseArgs(args));
  assert.deepEqual(parseArgs(["--plan", "4"]), { plan: "04", expectedCount: 360 });
  assert.deepEqual(parseArgs(["--refresh-current-manifest"]), { expectedCount: 360, refreshCurrentManifest: true });
});

test("read-only evidence permits explicitly empty write sets", (t) => {
  const f = fixture(t); f.row.mutationKey = { readOnly: true, lexicalPaths: [], aliasPaths: [], domainLockOrder: "Read-only diagnostics", sharedAdmissionEntry: "No filesystem mutation" }; f.save(); pass(f.run("--plan", "06"));
  f.row.mutationKey.readOnly = false; f.save(); fail(f.run("--plan", "06"), /empty mutationKey/);
});
test("cited shell helper path must physically exist", (t) => {
  const f = fixture(t); f.row.helperChain.push("src-tauri/skills-bootstrap/envs/default/setup.sh owns finite setup work"); f.save(); fail(f.run("--plan", "06"), /Missing source\/helper path/);
  f.write("src-tauri/skills-bootstrap/envs/default/setup.sh", "#!/bin/sh\nexit 0\n"); pass(f.run("--plan", "06"));
});
test("invented named case cannot hide behind another valid case", (t) => {
  const f = fixture(t); f.row.evidence.behaviorCases.push("invented_case"); f.save(); fail(f.run("--plan", "06"), /missing physical named case/);
});
test("final processing caller requires fulfilled-domain classification and single owner", (t) => {
  const f = overlayFixture(t); completeFinal(f); delete f.row.processingCaller.classifier; f.save(); fail(f.run("--all"), /final processingCaller missing classifier/);
});
test("final closure rejects pending integration outside early staged modules", (t) => {
  const f = overlayFixture(t); completeFinal(f); f.shards.get("07").commands[0].mutationKey = { lexicalPaths: ["fixture/document.md"], aliasPaths: ["fixture/canonical/document.md"], postAdmissionPreconditions: ["Parent still exists"], domainLockOrder: "Shared admission before domain lock", sharedAdmissionEntry: "integrationRequired: 08-29" }; f.save(); fail(f.run("--all"), /pending integration/);
});

test("store/git cannot relabel network work to omit registry availability", (t) => { const f = overlayFixture(t); f.overlay.integrations[0].networkRegistryAvailability = { networkWork: false, registryReleasedDuringNetwork: true, registryReleasedDuringAdmissionWait: true, listAndMetadataRemoveProgress: true, sourceDuplicateReturnsBusy: true, batchBusySourceSkipped: true, reason: "Assumed no network", evidence: "src-tauri/src/git.rs::git_sync_pull_rebase" }; f.saveOverlay(); fail(f.run("--integration", "29"), /store\/git must prove network/); });
test("env/dispatch cannot relabel callback lifetime as finite", (t) => { const f = overlayFixture(t); f.overlay.integrations[1].lifetime.scope = "finite"; f.saveOverlay(); fail(f.run("--integration", "29"), /env\/dispatch require background/); });
test("explicit processing caller source path must exist", (t) => { const f = fixture(t); f.row.processingCaller.path = "src/lib/nonexistent.ts::invoke"; f.save(); fail(f.run("--plan", "06"), /Missing source\/helper path/); });

// Plan 29 consumes the earlier shards' mutation declarations. A physically
// valid module record cannot silently omit a writer that its shard still owns.
function declareFixtureWriter(f, name) {
  const row = [...f.shards.values()].flatMap((shard) => shard.commands).find((command) => command.name === name);
  row.mutationKey = {
    lexicalPaths: ["fixture/checkout"], aliasPaths: ["fixture/physical-checkout"],
    postAdmissionPreconditions: ["Pinned original existing parent remains identical"],
    domainLockOrder: "Shared admission before registry guard",
    sharedAdmissionEntry: "integrationRequired: 08-29",
  };
  f.save();
  return row;
}
test("integration29 rejects a mutating command omitted from its module references", (t) => {
  const f = overlayFixture(t);
  declareFixtureWriter(f, "skills_sync_source");
  fail(f.run("--integration", "29"), /missing writer command reference skills_sync_source/);
});
test("integration29 accepts all declared writers with unchanged inventory ownership", (t) => {
  const f = overlayFixture(t);
  const row = declareFixtureWriter(f, "skills_sync_source");
  f.overlay.integrations[0].commandRefs.push({ module: row.module, name: row.name });
  f.saveOverlay();
  pass(f.run("--integration", "29"));
});
test("integration29 rejects duplicated module command references", (t) => {
  const f = overlayFixture(t);
  f.overlay.integrations[0].commandRefs.push({ ...f.overlay.integrations[0].commandRefs[0] });
  f.saveOverlay();
  fail(f.run("--integration", "29"), /duplicate command reference/);
});
for (const field of ["lexicalPaths", "aliasPaths", "parentPreconditions", "sourceReservationOrder", "pathSources", "admissionEntry"]) {
  test(`integration29 rejects omitted ${field} from an otherwise complete producer`, (t) => {
    const f = overlayFixture(t);
    delete f.overlay.integrations[1][field];
    f.saveOverlay();
    fail(f.run("--integration", "29"), new RegExp(`missing ${field}`));
  });
}
for (const field of ["registryReleasedDuringAdmissionWait", "listAndMetadataRemoveProgress", "sourceDuplicateReturnsBusy", "batchBusySourceSkipped"]) {
  test(`integration29 rejects lost source contract ${field}`, (t) => {
    const f = overlayFixture(t);
    f.overlay.integrations[0].networkRegistryAvailability[field] = false;
    f.saveOverlay();
    fail(f.run("--integration", "29"), /network (?:registry exclusion violation|source regression)/);
  });
}
for (const field of ["gitDirectory", "gitCommonDirectory", "stagingRollback", "registrySidecars"]) {
  test(`integration29 rejects missing checkout coverage ${field}`, (t) => {
    const f = overlayFixture(t);
    delete f.overlay.integrations[3].writeSetCoverage[field];
    f.saveOverlay();
    fail(f.run("--integration", "29"), /abbreviated write set/);
  });
}
test("integration29 requires both lifetime effects and rollback settlement", (t) => {
  for (const field of ["admissionHeldThroughEffects", "admissionHeldThroughRollback"]) {
    const f = overlayFixture(t);
    f.overlay.integrations[1].lifetime[field] = false;
    f.saveOverlay();
    fail(f.run("--integration", "29"), /incomplete admission lifetime/);
  }
});
test("integration29 validates the exact future document pair matrix without claiming results", (t) => {
  const f = overlayFixture(t);
  // Future obligations intentionally do not contain executed-result evidence.
  for (const pair of f.overlay.documentRaceConsumer.requiredPairs) {
    delete pair.tests;
    delete pair.evidence;
  }
  f.saveOverlay();
  pass(f.run("--integration", "29"));
  f.overlay.documentRaceConsumer.requiredPairs.pop();
  f.saveOverlay();
  fail(f.run("--integration", "29"), /missing git_sync_pull_rebase\/create_document pair/);
});

// Plan 28 final closure: the whole-batch wrapper must keep its async
// spawn_blocking boundary and its actual-wrapper same-runtime batch proof.
function batchClosureFixture(t) {
  const f = overlayFixture(t);
  completeFinal(f);
  const name = "skills_sync_all_sources";
  const module = "src-tauri/src/skill_host/store.rs";
  f.specs.push({ name, module, plan: "04" });
  f.write(module, f.read(module) + `
#[tauri::command]
pub async fn ${name}() -> u32 { tauri::async_runtime::spawn_blocking(move || ${name}_blocking()).await.unwrap() }
fn ${name}_blocking() -> u32 { std::fs::read("fixture").unwrap().len() as u32 }
#[cfg(test)] mod tests_${name} { #[test] fn ${name}_behavior() { assert_eq!(1, 1); } }
#[cfg(test)] mod phase08_batch_transactions { #[test] fn actual_wrapper_allows_async_progress() { assert_eq!(1, 1); } }
`);
  f.write(`${PHASE}/08-COMMAND-INVENTORY.md`, f.read(`${PHASE}/08-COMMAND-INVENTORY.md`) + `\n| \`${name}\` | \`${module}:1\` | sync | **CONVERT**: research |`);
  f.write(`${PHASE}/08-PLAN-MAP.md`, f.read(`${PHASE}/08-PLAN-MAP.md`) + `\n| 08-04 | \`${module}\` | \`${name}\` |`);
  f.write("src-tauri/src/lib.rs", f.read("src-tauri/src/lib.rs").replace("tauri::generate_handler![", `tauri::generate_handler![skill_host::store::${name},`));
  const row = JSON.parse(JSON.stringify(f.row).replaceAll("skills_save_skill_file", name));
  row.registrationPath = `src-tauri/src/lib.rs::skill_host::store::${name}`;
  row.tests = [{ command: "cargo test --manifest-path src-tauri/Cargo.toml --lib phase08_batch_transactions", passed: 2, failed: 0, ignored: 0 }];
  row.evidence = { behaviorCases: [`tests_${name}::${name}_behavior`], batchCases: ["actual_wrapper_allows_async_progress"], bounds: "Actual wrapper batch proof fixture" };
  f.shards.get("04").commands.push(row);
  f.overlay.commandCount = f.specs.length;
  f.save(); f.saveOverlay();
  return f;
}
test("final closure passes with the actual-wrapper same-runtime batch proof", (t) => { const f = batchClosureFixture(t); pass(f.run("--all")); });
test("final closure rejects missing actual-wrapper same-runtime batch test", (t) => {
  const f = batchClosureFixture(t);
  const row = f.shards.get("04").commands.find((command) => command.name === "skills_sync_all_sources");
  delete row.evidence.batchCases;
  f.save(); fail(f.run("--all"), /missing actual-wrapper same-runtime batch test/);
  row.evidence.batchCases = ["renamed_case"];
  f.save(); fail(f.run("--all"), /missing actual-wrapper same-runtime batch test/);
});
test("final closure rejects a synchronous skills_sync_all_sources boundary", (t) => {
  const f = batchClosureFixture(t);
  const module = "src-tauri/src/skill_host/store.rs";
  f.write(module, f.read(module).replace(`pub async fn skills_sync_all_sources`, "pub fn skills_sync_all_sources"));
  fail(f.run("--all"), /synchronous skills_sync_all_sources boundary|not async fn/);
});
test("final closure rejects exact-path-only mutation exclusion", (t) => {
  const f = overlayFixture(t); completeFinal(f);
  const row = f.shards.get("04").commands.find((command) => command.name === "skills_sync_source");
  f.overlay.integrations[0].commandRefs.push({ module: row.module, name: row.name });
  row.mutationKey = { lexicalPaths: ["fixture/checkout"], aliasPaths: ["fixture/canonical-checkout"], postAdmissionPreconditions: ["Pinned parent remains identical"], domainLockOrder: "Shared admission before domain lock", sharedAdmissionEntry: "exact-path-only lock on the single target file" };
  f.save(); f.saveOverlay(); fail(f.run("--all"), /exact-path-only mutation exclusion/);
});
test("final closure rejects existing-domain-guard exemption from shared admission", (t) => {
  const f = overlayFixture(t); completeFinal(f);
  const row = f.shards.get("04").commands.find((command) => command.name === "skills_sync_source");
  f.overlay.integrations[0].commandRefs.push({ module: row.module, name: row.name });
  row.mutationKey = { lexicalPaths: ["fixture/checkout"], aliasPaths: ["fixture/canonical-checkout"], postAdmissionPreconditions: ["Pinned parent remains identical"], domainLockOrder: "Shared admission before domain lock", sharedAdmissionEntry: "existing domain guard exemption; no shared path admission" };
  f.save(); f.saveOverlay(); fail(f.run("--all"), /existing-domain-guard exemption/);
});

// Synthetic unit fixtures exercise scanner drift; real gate evidence is emitted by Rust IPC tests.
function pluginFixture(t, { outline = false } = {}) {
  const f = fixture(t);
  const base = "src-tauri/crates/tauri-plugin-maru-diagram";
  f.write("scripts/check-command-isolation.mjs", readFileSync(CHECKER, "utf8"));
  f.write(`${base}/Cargo.toml`, `[package]\nname = "tauri-plugin-maru-diagram"\nversion = "0.1.0"\n`);
  f.write(`${base}/permissions/default.toml`, '[default]\npermissions = ["allow-validate"]\n');
  const source = `
fn build() {
  #[cfg(all(feature = "png", feature = "outline"))]
  let builder = builder.invoke_handler(tauri::generate_handler![commands::validate, commands::render_png, commands::render_svg]);
  #[cfg(all(feature = "png", not(feature = "outline")))]
  let builder = builder.invoke_handler(tauri::generate_handler![commands::validate, commands::render_png]);
  #[cfg(all(not(feature = "png"), feature = "outline"))]
  let builder = builder.invoke_handler(tauri::generate_handler![commands::validate, commands::render_svg]);
  #[cfg(not(any(feature = "png", feature = "outline")))]
  let builder = builder.invoke_handler(tauri::generate_handler![commands::validate]);
}
mod commands {
  #[tauri::command]
  pub async fn validate() { tauri::async_runtime::spawn_blocking(|| ()).await; }
  #[tauri::command]
  pub async fn render_png() { tauri::async_runtime::spawn_blocking(|| ()).await; }
  #[cfg(feature = "outline")]
  #[tauri::command]
  pub async fn render_svg() { tauri::async_runtime::spawn_blocking(|| ()).await; }
}`;
  f.write(`${base}/src/lib.rs`, source);
  const features = ["png", ...(outline ? ["outline"] : [])];
  f.write("src-tauri/Cargo.toml", `[dependencies]\ntauri-plugin-maru-diagram = { path = "crates/tauri-plugin-maru-diagram", features = ${JSON.stringify(features)} }`);
  f.write("src-tauri/tauri.conf.json", { app: { security: { capabilities: ["default", "diagram-render"] } } });
  f.write(`${base}/build.rs`, `fn main() {
  let mut commands = vec!["validate"];
  if std::env::var_os("CARGO_FEATURE_PNG").is_some() { commands.push("render_png"); }
  if std::env::var_os("CARGO_FEATURE_OUTLINE").is_some() { commands.push("render_svg"); }
}`);
  const names = ["validate", "render_png", ...(outline ? ["render_svg"] : [])];
  const permissions = names.map((name) => `maru-diagram:allow-${name.replaceAll("_", "-")}`);
  f.write("src-tauri/capabilities/diagram-render.json", { identifier: "diagram-render", webviews: ["main"], permissions });
  f.write("src-tauri/capabilities/default.json", { identifier: "default", windows: ["main", "skill-editor"], permissions: [] });
  f.write("docs/performance/diagram-engine-e3/plugin-acl-mock-ipc.json", {
    schemaVersion: 1, scope: "synthetic compiled generate_context ACL scanner fixture",
    mainWindowLabel: "main", deniedWindowLabel: "sites", deniedChildWebviewLabel: "sites-child",
    mainHandlerReached: names, sitesDeniedByAcl: names, sitesChildDeniedByAcl: names,
  });
  const evidence = {
    schemaVersion: 1, scope: "synthetic MockRuntime scanner unit fixture",
    pluginCommandCount: names.length,
    pluginCommandsObserved: names,
    differentWorkerThread: true, singleInFlight: true,
    cases: ["typical", "1000"].map((name) => ({ name, requestBytes: 1, responseBytes: 1, pngSha256: "a".repeat(64), roundTripMs: [1] })),
  };
  const saveEvidence = () => {
    f.write("docs/performance/diagram-engine-e3/png-mock-ipc-transport.json", evidence);
    f.write("docs/performance/diagram-engine-e3/plugin-command-mock-ipc.json", {
      schemaVersion: 1, scope: "synthetic MockRuntime scanner unit fixture", windowLabel: "main",
      pluginCommandCount: evidence.pluginCommandCount, pluginCommandsObserved: evidence.pluginCommandsObserved,
    });
  };
  saveEvidence();
  return { ...f, base, source, evidence, saveEvidence };
}

test("plugin commands have independent invoke evidence and production permission scope", (t) => {
  const f = pluginFixture(t);
  assert.equal(checkPluginEvidence(f.root), 2);
  pass(f.run("--plan", "06"));
});

test("current registration manifest is explicitly source-scan provenance", (t) => {
  const f = pluginFixture(t);
  const manifest = createCurrentRegistrationManifest(f.root, "a".repeat(40));
  assert.equal(manifest.evidenceClass, "SOURCE-SCAN only; this manifest is not behavioral evidence");
  assert.deepEqual(manifest.counts, { app: 1, plugin: 2, total: 3 });
  assert.ok(manifest.sourceFiles.some((file) => file.path === "src-tauri/src/lib.rs" && /^[a-f0-9]{64}$/.test(file.sha256)));
  assert.ok(manifest.commands.every((entry) => ["app", "plugin:maru-diagram"].includes(entry.surface)));
});

test("current production plugin count follows enabled render-store features and handler cfg", (t) => {
  const f = pluginFixture(t);
  const names = ["validate", "render_png", "diagram_list_renders", "diagram_prepare_render_view", "diagram_delete_render", "render_and_store"];
  const all = names.map((name) => `commands::${name}`).join(", ");
  const stores = names.slice(2).map((name) => `commands::${name}`).join(", ");
  const functions = names.map((name) => `#[tauri::command]\npub async fn ${name}() { tauri::async_runtime::spawn_blocking(|| ()).await; }`).join("\n");
  f.write(`${f.base}/src/lib.rs`, `fn build() {
    #[cfg(all(feature = "png", feature = "render-store"))]
    let builder = builder.invoke_handler(tauri::generate_handler![${all}]);
    #[cfg(all(feature = "render-store", not(feature = "png")))]
    let builder = builder.invoke_handler(tauri::generate_handler![commands::validate, ${stores}]);
    #[cfg(all(feature = "png", not(feature = "render-store")))]
    let builder = builder.invoke_handler(tauri::generate_handler![commands::validate, commands::render_png]);
    #[cfg(not(any(feature = "png", feature = "render-store")))]
    let builder = builder.invoke_handler(tauri::generate_handler![commands::validate]);
  }
  mod commands { ${functions} }`);
  f.write("src-tauri/Cargo.toml", '[dependencies]\ntauri-plugin-maru-diagram = { path = "crates/tauri-plugin-maru-diagram", features = ["png", "render-store"] }');
  f.write(`${f.base}/build.rs`, `fn main() {
    let mut commands = vec!["validate"];
    if std::env::var_os("CARGO_FEATURE_PNG").is_some() { commands.push("render_png"); }
    if std::env::var_os("CARGO_FEATURE_RENDER_STORE").is_some() {
      commands.extend(["diagram_list_renders", "diagram_prepare_render_view", "diagram_delete_render", "render_and_store"]);
    }
  }`);
  const permissions = names.map((name) => `maru-diagram:allow-${name.replaceAll("_", "-")}`);
  f.write("src-tauri/capabilities/diagram-render.json", { identifier: "diagram-render", webviews: ["main"], permissions });
  f.evidence.pluginCommandCount = names.length;
  f.evidence.pluginCommandsObserved = names;
  f.saveEvidence();
  f.write("docs/performance/diagram-engine-e3/plugin-acl-mock-ipc.json", {
    schemaVersion: 1, scope: "synthetic compiled generate_context ACL scanner fixture",
    mainWindowLabel: "main", deniedWindowLabel: "sites", deniedChildWebviewLabel: "sites-child",
    mainHandlerReached: names, sitesDeniedByAcl: names, sitesChildDeniedByAcl: names,
  });
  const manifest = createCurrentRegistrationManifest(f.root, "b".repeat(40));
  assert.deepEqual(manifest.counts, { app: 1, plugin: 6, total: 7 });
});

test("historical phase evidence keeps inactive rows archival while active rows retain ownership", () => {
  const rows = new Map([["active", { module: "src-tauri/src/active.rs" }], ["retired", { module: "src-tauri/src/retired.rs" }]]);
  const owners = new Map([["active", { module: "src-tauri/src/active.rs" }], ["retired", { module: "src-tauri/src/retired.rs" }]]);
  const filtered = filterHistoricalRegistrations(rows, owners, ["active"]);
  assert.deepEqual([...filtered.rows.keys()], ["active"]);
  assert.deepEqual([...filtered.owners.keys()], ["active"]);
  assert.deepEqual(filtered.archivalNames, ["retired"]);
  assert.equal(rows.size, 2, "the source history remains unchanged");
});

test("plugin permissions cannot be granted outside the main-only capability", (t) => {
  const f = pluginFixture(t);
  f.write("src-tauri/capabilities/default.json", { identifier: "default", windows: ["main", "Sites"], permissions: ["maru-diagram:allow-render-png"] });
  assert.throws(() => checkPluginEvidence(f.root), /permission escaped the main-only capability/);
});

test("plugin permissions reject a window-wide grant even when webviews are narrowed", (t) => {
  const f = pluginFixture(t);
  f.write("src-tauri/capabilities/diagram-render.json", {
    identifier: "diagram-render", windows: ["main"], webviews: ["main"],
    permissions: ["maru-diagram:allow-validate", "maru-diagram:allow-render-png"],
  });
  assert.throws(() => checkPluginEvidence(f.root), /main-only capability/);
});

test("plugin scanner refuses stale permission and observed command lists", (t) => {
  const f = pluginFixture(t);
  f.write(`${f.base}/build.rs`, `fn main() {
  let mut commands = vec!["validate"];
}`);
  assert.throws(() => checkPluginEvidence(f.root), /No plugin handler matches/);
  f.write(`${f.base}/build.rs`, `fn main() {
  let mut commands = vec!["validate"];
  if std::env::var_os("CARGO_FEATURE_PNG").is_some() { commands.push("render_png"); }
}`);
  f.evidence.pluginCommandsObserved = ["validate"];
  f.saveEvidence();
  assert.throws(() => checkPluginEvidence(f.root), /command evidence drift/);
});

test("plugin scanner rejects an unawaited worker and failed behavioral evidence", (t) => {
  const f = pluginFixture(t);
  f.write(`${f.base}/src/lib.rs`, f.source.replaceAll(".await", ""));
  assert.throws(() => checkPluginEvidence(f.root), /lost its awaited worker boundary/);
  f.write(`${f.base}/src/lib.rs`, f.source);
  f.evidence.singleInFlight = false;
  f.saveEvidence();
  assert.throws(() => checkPluginEvidence(f.root), /single-flight behavior failed/);
});

test("plugin scanner requires outlined SVG invoke evidence for the registered command", (t) => {
  const f = pluginFixture(t, { outline: true });
  assert.throws(() => checkPluginEvidence(f.root), /Outlined SVG evidence is missing a measured scene/);
  f.evidence.svgCases = ["typical", "1000"].map((name) => ({
    name, requestBytes: 1, responseBytes: 1, svgBytes: 1, svgSha256: "b".repeat(64), textMode: "outlines", roundTripMs: [1],
  }));
  f.saveEvidence();
  assert.throws(() => checkPluginEvidence(f.root), /share one render permit/);
  f.evidence.svgCases[1].textMode = "text";
  f.evidence.sharedPermit = true;
  f.saveEvidence();
  assert.throws(() => checkPluginEvidence(f.root), /Outlined SVG evidence has invalid payload, hash, mode or latency data/);
  f.evidence.svgCases[1].textMode = "outlines";
  f.saveEvidence();
  assert.equal(checkPluginEvidence(f.root), 3);
});


test("explicit later registration owns its shard without rewriting archival ownership", () => {
  const rows = new Map(Array.from({ length: 365 }, (_, i) => [`baseline_${i}`, { module: MOD }]));
  const owners = new Map([...rows.keys()].map((name) => [name, { plan: "08-06", module: MOD }]));
  const addition = { name: "hwped_save", owner: "08-21", module: "src-tauri/src/hwped.rs", originalDisposition: "ISOLATED", reason: "Guarded binary save in an awaited worker" };
  applyRegistrationAdditions(rows, owners, { baselineCount: 365, additions: [addition] });
  assert.equal(rows.size, 366);
  assert.deepEqual(owners.get("hwped_save"), { plan: "08-21", module: "src-tauri/src/hwped.rs" });
  assert.equal(owners.get("baseline_0").plan, "08-06");
});

test("later registrations cannot change recorded owners or remove the baseline", () => {
  const baseline = () => new Map(Array.from({ length: 365 }, (_, i) => [`baseline_${i}`, { module: MOD }]));
  const addition = { name: "hwped_save", owner: "08-21", module: "src-tauri/src/hwped.rs", originalDisposition: "ISOLATED", reason: "Guarded binary save in an awaited worker" };
  for (const changes of [
    { baselineCount: 364, additions: [addition] },
    { baselineCount: 365, additions: [addition], removals: ["baseline_0"] },
    { baselineCount: 365, additions: [{ ...addition, owner: "08-29" }] },
    { baselineCount: 365, additions: [{ ...addition, name: "baseline_0" }] },
  ]) assert.throws(() => applyRegistrationAdditions(baseline(), new Map(), changes), /Registration reconciliation|Invalid explicit/);
  const owners = new Map([["hwped_save", { plan: "08-06", module: MOD }]]);
  assert.throws(() => applyRegistrationAdditions(baseline(), owners, { baselineCount: 365, additions: [addition] }), /Invalid explicit/);
});


test("HWPX save recorder requires every actual passing case and complete non-skipped summary", () => {
  const log = HWPED_SAVE_CASES.map((name) => `test hwped::phase08_21::${name} ... ok`).join("\n")
    + "\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out; finished in 0.01s\n";
  assert.deepEqual(parseHwpedSaveBehavior(log), { passed: 3, failed: 0, ignored: 0, exitCode: 0 });
  for (const invalid of [
    log.replace(HWPED_SAVE_CASES[0], "invented_case"),
    log.replace("3 passed", "0 passed"),
    log.replace("0 ignored", "1 ignored"),
    log.replace("0 failed", "1 failed"),
    log.replace("test result: ok.", "test result: FAILED."),
    log + log,
    log.slice(0, log.indexOf("test result:")),
  ]) assert.throws(() => parseHwpedSaveBehavior(invalid), /Expected one complete|behavioral evidence|Missing unique/);
});

test("form binding recorder requires the worker-boundary case and every contract case", () => {
  const log = [`test hwped::phase08_21::${HWPED_FORM_BOUNDARY_CASE} ... ok`,
    ...HWPED_FORM_CASES.map((name) => `test hwped::forms::tests::${name} ... ok`)].join("\n")
    + "\ntest result: ok. 92 passed; 0 failed; 5 ignored; 0 measured; 50 filtered out; finished in 0.01s\n";
  assert.deepEqual(parseHwpedFormBehavior(log), { passed: 92, failed: 0, ignored: 0, exitCode: 0 });
  for (const invalid of [
    log.replace(HWPED_FORM_CASES[0], "invented_case"),
    log.replace(HWPED_FORM_BOUNDARY_CASE, "invented_case"),
    log.replace("92 passed", "3 passed"),
    log.replace("0 failed", "1 failed"),
    log.replace("test result: ok.", "test result: FAILED."),
    log + log,
    log.slice(0, log.indexOf("test result:")),
  ]) assert.throws(() => parseHwpedFormBehavior(invalid), /Expected one complete|form evidence|Missing unique/);
});
