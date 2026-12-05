#!/usr/bin/env node
/**
 * Collects everything the app's GraphQL requests use (root fields, nested
 * fields, arguments, variable types) into `src/serverNeeds.json`. On connect
 * the app compares that list with what the server says it offers, so a server
 * too old for the app is named before a screen breaks.
 *
 * The list is generated, never written by hand: `pnpm build` runs this first.
 *   node scripts/collect-server-needs.mjs           writes the list
 *   node scripts/collect-server-needs.mjs --check   fails when the list is stale
 * A request it cannot read is an error with its file and line, and nothing is written.
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { harvest, SourceTree } from "./server-needs/documents.mjs";
import { GraphqlError, parseDocument } from "./server-needs/graphql.mjs";
import { ownerKey, Reach } from "./server-needs/reach.mjs";
import { where } from "./server-needs/sources.mjs";

const ROOTS = ["query", "mutation", "subscription"];

/** Every document under `srcDir` as `{ text, file, owner }`, and every error met finding them. */
export function collectDocuments(srcDir) {
  const { documents, errors } = harvest(new SourceTree(srcDir));
  return { documents: documents.map(({ text, file, owner }) => ({ text, file, owner })), errors };
}

/** Adds one selection (and what it selects) to `nodes`, by the field's real name. */
function addSelection(nodes, selection) {
  if (selection.name.startsWith("__")) return null;
  const node = (nodes[selection.name] ??= { args: {}, fields: {} });
  for (const [name, need] of Object.entries(selection.args)) node.args[name] = mergeNeed(node.args[name], need);
  for (const child of selection.selections) addSelection(node.fields, child);
  return node;
}

function mergeNeed(left, right) {
  if (!left) return right;
  const fields = { ...(left.fields ?? {}) };
  for (const [name, need] of Object.entries(right.fields ?? {})) fields[name] = mergeNeed(fields[name], need);
  return Object.keys(fields).length === 0 ? {} : { fields };
}

/** Drops empty `args` and `fields`, as the list leaves them out. */
function tidy(node) {
  const out = {};
  for (const part of ["args", "fields"]) {
    const entries = Object.entries(node[part] ?? {});
    if (entries.length > 0) out[part] = Object.fromEntries(entries.map(([name, child]) => [name, tidy(child)]));
  }
  return out;
}

function addDocument(roots, operations, screens) {
  for (const operation of operations) {
    for (const selection of operation.selections) {
      const node = addSelection(roots[operation.kind], selection);
      if (!node) continue;
      node.screens ??= new Set();
      node.types ??= new Set();
      for (const screen of screens) node.screens.add(screen);
      for (const type of operation.types) node.types.add(type);
    }
  }
}

/** What the app needs of a server, by root kind and root field, and every error met collecting it. */
export function collectNeeds(srcDir) {
  const tree = new SourceTree(srcDir);
  const { documents, errors } = harvest(tree);
  const screens = new Reach(tree, srcDir).screensByDeclaration();
  const roots = { query: {}, mutation: {}, subscription: {} };
  for (const document of documents) {
    let operations;
    try {
      operations = parseDocument(document.text);
    } catch (error) {
      if (!(error instanceof GraphqlError)) throw error;
      const { module, node } = document;
      errors.push(`${where(module.path, module.sourceFile, node)}: ${error.message}`);
      continue;
    }
    addDocument(roots, operations, screens.get(ownerKey(document)) ?? []);
  }
  const needs = {};
  for (const kind of ROOTS) {
    needs[kind] = {};
    for (const [name, node] of Object.entries(roots[kind])) {
      needs[kind][name] = { ...tidy(node), screens: [...node.screens].sort(), types: [...node.types].sort() };
    }
  }
  return { needs, errors };
}

function sortKeys(value) {
  if (Array.isArray(value)) return value.map(sortKeys);
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.keys(value)
      .sort()
      .map((key) => [key, sortKeys(value[key])]),
  );
}

/** The list as it is written: keys sorted at every level, two-space indent, one trailing newline. */
export function serialize(needs) {
  return `${JSON.stringify(sortKeys(needs), null, 2)}\n`;
}

function main(argv) {
  const desktop = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const target = join(desktop, "src", "serverNeeds.json");
  const { needs, errors } = collectNeeds(join(desktop, "src"));
  if (errors.length > 0) {
    for (const error of errors) console.error(error);
    console.error(`${errors.length} request(s) could not be collected; src/serverNeeds.json was not written.`);
    return 1;
  }
  const text = serialize(needs);
  if (!argv.includes("--check")) {
    writeFileSync(target, text);
    return 0;
  }
  let committed = "";
  try {
    committed = readFileSync(target, "utf8");
  } catch {
    // A missing list is a stale one.
  }
  if (committed === text) return 0;
  console.error("src/serverNeeds.json is stale: run `node scripts/collect-server-needs.mjs` in apps/desktop.");
  return 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
