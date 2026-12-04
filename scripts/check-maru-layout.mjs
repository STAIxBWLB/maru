import { readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { maskRust } from "./check-command-isolation.mjs";

const TABLE = "src-tauri/src/maru_dir.rs";
const RESOLVER = "maru_home_dir";
const HOME_CALL = /\b(?:maru_home_dir|maru_home)\s*\(\s*\)/;
const HOME_BASE = /\b(?:home_dir|test_maru_home_override|native_e2e_dir_override)\s*\(|\bvar(?:_os)?\(\s*"(?:HOME|USERPROFILE)"\s*\)/;
const STRING = String.raw`(?:r#*")([^"]+)"#*|"([^"\\]*(?:\\.[^"\\]*)*)"`;

function closeBrace(source, start) {
  let level = 1;
  for (let index = start + 1; index < source.length; index++) {
    if (source[index] === "{") level++;
    if (source[index] === "}" && --level === 0) return index + 1;
  }
  return source.length;
}

function blank(text) {
  return text.replace(/[^\r\n]/g, " ");
}

// Ignore test-only declarations, while retaining line offsets for diagnostics.
function productionSource(source) {
  const masked = maskRust(source);
  const skipped = [];
  const attributes = /#\[\s*(?:cfg\(\s*(?:test|all\(\s*test\b[^\]]*\))\s*\)|test)\s*\]/g;
  for (const match of masked.matchAll(attributes)) {
    const after = match.index + match[0].length;
    const next = masked.slice(after).search(/[;{]/);
    if (next < 0) continue;
    const delimiter = after + next;
    const end = masked[delimiter] === "{" ? closeBrace(masked, delimiter) : delimiter + 1;
    if (!skipped.some(([start, stop]) => match.index >= start && match.index < stop)) skipped.push([match.index, end]);
  }
  let result = source;
  for (const [start, end] of skipped.reverse()) result = result.slice(0, start) + blank(result.slice(start, end)) + result.slice(end);
  return result;
}

// Keep string literals for path inspection but remove Rust comments.
function withoutComments(source) {
  const tokens = /\/\/[^\n]*|\/\*|(?:br|r)(#*)"|(?:b|c)?"(?:\\[\s\S]|[^"\\])*"|(?:b)?'(?:\\.|[^'\\\n])'/g;
  let result = source;
  for (let token; (token = tokens.exec(source));) {
    const start = token.index;
    if (token[1] !== undefined) {
      const closer = '"' + token[1];
      const end = source.indexOf(closer, tokens.lastIndex);
      tokens.lastIndex = end < 0 ? source.length : end + closer.length;
      continue;
    }
    if (!token[0].startsWith("/")) continue;
    if (token[0] === "/*") {
      let depth = 1;
      while (tokens.lastIndex < source.length && depth > 0) {
        if (source.startsWith("/*", tokens.lastIndex)) { depth++; tokens.lastIndex += 2; }
        else if (source.startsWith("*/", tokens.lastIndex)) { depth--; tokens.lastIndex += 2; }
        else tokens.lastIndex++;
      }
    }
    result = result.slice(0, start) + blank(source.slice(start, tokens.lastIndex)) + result.slice(tokens.lastIndex);
  }
  return result;
}

function layoutEntries(source) {
  const table = source.match(/pub const MARU_LAYOUT\b[^=]*=\s*&\[([\s\S]+?)\n\];/)?.[1];
  if (!table) throw new Error("MARU_LAYOUT table missing in " + TABLE);
  const rows = [...table.matchAll(/\blayout!\(\s*"([^"]+)",\s*(Workspace|Home),/g)];
  if (rows.length === 0) throw new Error("MARU_LAYOUT has no entries");
  const entries = { Workspace: new Set(), Home: new Set() };
  for (const [, name, root] of rows) {
    if (entries[root].has(name)) throw new Error(`Duplicate ${root} layout entry ${name}`);
    entries[root].add(name);
  }
  return entries;
}

function firstSegment(value) {
  return value.replaceAll("\\\\", "/").replaceAll("\\", "/").split("/")[0];
}

function declared(entries, root, value) {
  if (!value || value === "." || value === "..") return false;
  return (root ? [entries[root]] : Object.values(entries)).some((rows) => rows.has(value)
    || [...rows].some((name) => name.endsWith("*") && value.startsWith(name.slice(0, -1))));
}

function joinPatterns(body, rootPattern, offset = 0) {
  const pattern = new RegExp(String.raw`${rootPattern}\s*\??\s*(?:\.ok\(\)\s*\?\s*)?\.join\(\s*(?:${STRING})\s*\)`, "g");
  return [...body.matchAll(pattern)].map((match) => ({
    value: firstSegment(match.at(-2) ?? match.at(-1)), index: offset + match.index,
  }));
}

export function inspectMaruSource(path, source, entries) {
  const production = productionSource(source);
  const code = withoutComments(production);
  const structure = maskRust(production);
  const errors = [];
  const aliases = [...structure.matchAll(/\b(?:maru_home_dir|maru_home)\s+as\s+(\w+)/g)].map((match) => match[1]);
  const homeCall = aliases.length ? new RegExp(String.raw`\b(?:maru_home_dir|maru_home|${aliases.join("|")})\s*\(\s*\)`) : HOME_CALL;
  const line = (index) => code.slice(0, index).split("\n").length;
  const reportPath = (root, value, index) => {
    if (!declared(entries, root, value)) errors.push(`${path}:${line(index)}: undeclared ${root ?? ".maru"} entry ${value}`);
  };

  const literals = new RegExp(STRING, "g");
  for (const match of code.matchAll(literals)) {
    // A token in a nested raw string or comment will have been consumed by
    // the string match or comment masker. Ignore byte/ordinary text without paths.
    const value = (match[1] ?? match[2]).replaceAll("\\\\", "/").replaceAll("\\", "/");
    for (const entry of value.matchAll(/(?:^|[\s/])(~\/)?\.maru\/([\w.-]+)/g)) {
      reportPath(entry[1] ? "Home" : null, entry[2], match.index);
    }
  }

  const workspaceRoot = String.raw`(?:\.join\(\s*(?:"\.maru"|MARU_DIR)\s*\)|\bmaru_path\([^;{}]*?\))`;
  for (const hit of joinPatterns(code, workspaceRoot)) reportPath("Workspace", hit.value, hit.index);
  for (const hit of joinPatterns(code, homeCall.source)) reportPath("Home", hit.value, hit.index);

  for (const fn of structure.matchAll(/\bfn\s+(\w+)[^{;]*\{/g)) {
    const open = fn.index + fn[0].length - 1;
    const end = closeBrace(structure, open);
    const body = code.slice(open + 1, end - 1);
    const name = fn[1];
    const configuredResolver = path === TABLE && name === RESOLVER;
    if (!configuredResolver && (/^(?:maru_home|maru_home_dir)$/.test(name)
      || (HOME_BASE.test(body) && /\.join\(\s*(?:"\.maru"|MARU_DIR)\s*\)/.test(body)
        && /(?:\.join\(\s*(?:"\.maru"|MARU_DIR)\s*\)\s*\)?\s*|\b(?:Ok|require_absolute)\(\s*\w+\s*\)\s*)$/.test(body)))) {
      errors.push(`${path}:${line(fn.index)}: second .maru home resolver ${name}; use maru_dir::${RESOLVER}`);
    }
    // Existing consumers sometimes bind the root before joining its first entry.
    const roots = new Map();
    for (const binding of body.matchAll(/\blet\s+(?:mut\s+)?(\w+)\s*=\s*([^;]+);/g)) {
      const [, local, value] = binding;
      if (homeCall.test(value) && !/\.join\s*\(/.test(value)) roots.set(local, "Home");
      else if (/(?:\.join\(\s*(?:"\.maru"|MARU_DIR)\s*\)|\bmaru_path\([^;{}]*?\))\s*$/.test(value)) roots.set(local, "Workspace");
      else roots.delete(local);
      const root = roots.get(local);
      if (!root) continue;
      const rest = body.slice(binding.index + binding[0].length);
      const reassignment = rest.search(new RegExp(String.raw`\b(?:let\s+(?:mut\s+)?)?${local}\s*=(?!=)`));
      for (const hit of joinPatterns(reassignment < 0 ? rest : rest.slice(0, reassignment), String.raw`\b${local}`, open + 1 + binding.index + binding[0].length)) reportPath(root, hit.value, hit.index);
    }
  }
  return [...new Set(errors)];
}

function rustFiles(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return entry.name === "tests" ? [] : rustFiles(path);
    return entry.name.endsWith(".rs") && !/(?:^tests|_tests|test_support)\.rs$/.test(entry.name) ? [path] : [];
  });
}

export function checkMaruLayout(root = process.cwd()) {
  const tableSource = readFileSync(resolve(root, TABLE), "utf8");
  const entries = layoutEntries(tableSource);
  const resolvers = maskRust(productionSource(tableSource)).match(/\bfn\s+maru_home_dir\s*\(/g);
  if (resolvers?.length !== 1) throw new Error(`Expected one canonical home resolver in ${TABLE}`);
  return rustFiles(resolve(root, "src-tauri/src")).flatMap((path) =>
    inspectMaruSource(relative(root, path).replaceAll("\\", "/"), readFileSync(path, "utf8"), entries));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const errors = checkMaruLayout();
  if (errors.length) {
    console.error(errors.join("\n"));
    process.exitCode = 1;
  } else {
    console.log("maru-layout: PASS");
  }
}
