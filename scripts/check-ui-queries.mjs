#!/usr/bin/env node
/**
 * The desktop sends GraphQL as strings, so the Rust compiler never sees them and
 * `pnpm build` cannot notice a field the server stopped exposing. This posts every
 * query and mutation found in the UI source to a running server and fails on the
 * errors that mean drift: unknown field, unknown argument, unknown type, syntax.
 *
 * It needs a server, because only a server knows its schema:
 *   HULAHOOP_SERVER=http://127.0.0.1:9000 HULAHOOP_TOKEN=… node scripts/check-ui-queries.mjs
 * Without HULAHOOP_SERVER it reads `connection.json` from HULAHOOP_DATA or the
 * platform data directory, which is what `just dev` leaves behind.
 *
 * Variables are sent empty: the server answers "missing variable" and that is fine,
 * because validation of the selection set happens before execution.
 */
import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import { collectDocuments } from "../apps/desktop/scripts/collect-server-needs.mjs";

function connection() {
  const url = process.env.HULAHOOP_SERVER;
  const token = process.env.HULAHOOP_TOKEN;
  if (url && token) return { url, token };
  const data =
    process.env.HULAHOOP_DATA ??
    (process.platform === "darwin"
      ? join(homedir(), "Library", "Application Support", "hulahoop")
      : join(process.env.XDG_DATA_HOME ?? join(homedir(), ".local", "share"), "hulahoop"));
  return { data };
}

async function resolve() {
  const found = connection();
  if (found.url) return found;
  const path = join(found.data, "connection.json");
  let parsed;
  try {
    parsed = JSON.parse(await readFile(path, "utf8"));
  } catch {
    throw new Error(`no server to ask: set HULAHOOP_SERVER and HULAHOOP_TOKEN, or start one so ${path} exists`);
  }
  return { url: parsed.url, token: parsed.token };
}

const DRIFT = /Unknown field|Unknown argument|Unknown type|Unknown directive|Syntax Error|expected one of/i;

const { url, token } = await resolve();
// The same reader that builds the app's list of server needs, so a request it
// cannot read fails here as it fails the build.
const collected = collectDocuments("apps/desktop/src");
if (collected.errors.length > 0) {
  for (const error of collected.errors) console.log(`? ${error}`);
  console.log(`${collected.errors.length} requests could not be collected, so nothing was checked`);
  process.exit(1);
}

const documents = new Map();
for (const { text, file } of collected.documents) {
  const document = text.trim();
  if (!documents.has(document)) documents.set(document, file);
}

let failed = 0;
for (const [document, source] of documents) {
  const response = await fetch(`${url}/graphql`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
    body: JSON.stringify({ query: document, variables: {} }),
  });
  const payload = await response.json();
  const drift = (payload.errors ?? []).filter((problem) => DRIFT.test(problem.message ?? ""));
  if (drift.length > 0) {
    failed += 1;
    const first = document.split("\n")[0].slice(0, 90);
    console.log(`✗ ${source}\n  ${first}`);
    for (const problem of drift) console.log(`  ${problem.message}`);
  }
}

const files = new Set(collected.documents.map(({ file }) => file));
console.log(`${documents.size} documents from ${files.size} files, ${failed} with drift`);
process.exit(failed === 0 ? 0 : 1);
