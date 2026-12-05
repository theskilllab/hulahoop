#!/usr/bin/env node
/**
 * Writes the release's `latest.json`, the file Tauri's updater reads to find a
 * newer version. Beside the static fields it carries `needs`: the new
 * version's `src/serverNeeds.json`, which the installed app compares with its
 * server before it offers the update.
 *
 *   node scripts/update-manifest.mjs --version 0.3.0 --url URL --sig FILE.sig --pubkey KEY --out latest.json
 *
 * It refuses a pre-release version, and a signature made with a key other than
 * the public key built into the app: an app would refuse that download.
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

/** The platform key Tauri's updater looks up for an Apple silicon Mac. */
const PLATFORM = "darwin-aarch64";
const RELEASE = /^\d+\.\d+\.\d+$/;
/** A minisign key line: two algorithm bytes, then the eight-byte key id. */
const KEY_ID = { from: 2, to: 10 };

/** The `latest.json` object for one release. `date` is a `Date`. */
export function manifest({ version, url, signature, needs, date }) {
  if (!RELEASE.test(version)) {
    throw new Error(`${version} is not a release version like 1.2.3; no latest.json is made for it.`);
  }
  return {
    version,
    pub_date: date.toISOString(),
    platforms: { [PLATFORM]: { signature, url } },
    needs,
  };
}

/**
 * The key id, as hex, of a minisign public key or signature as Tauri stores
 * them: base64 of the minisign text, whose second line is base64 of the key.
 */
export function keyId(text) {
  const minisign = Buffer.from(text.trim(), "base64").toString("utf8");
  const line = minisign.split("\n")[1];
  if (!line) throw new Error("this is not a minisign key or signature");
  return Buffer.from(line.trim(), "base64").subarray(KEY_ID.from, KEY_ID.to).toString("hex");
}

/** Whether `signature` was made with the secret half of `pubkey`. */
export function sameKey(pubkey, signature) {
  return keyId(pubkey) === keyId(signature);
}

function options(argv) {
  const named = {};
  for (let i = 0; i < argv.length; i += 2) {
    if (!argv[i].startsWith("--") || argv[i + 1] === undefined) throw new Error(`unexpected argument ${argv[i]}`);
    named[argv[i].slice(2)] = argv[i + 1];
  }
  for (const name of ["version", "url", "sig", "pubkey", "out"]) {
    if (!named[name]) throw new Error(`--${name} is required`);
  }
  return named;
}

function main(argv) {
  const desktop = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const { version, url, sig, pubkey, out } = options(argv);
  const signature = readFileSync(sig, "utf8").trim();
  if (!sameKey(pubkey, signature)) {
    console.error("The archive was signed with a key other than UPDATER_PUBLIC_KEY; installed apps would refuse it.");
    return 1;
  }
  const needs = JSON.parse(readFileSync(join(desktop, "src", "serverNeeds.json"), "utf8"));
  const made = manifest({ version, url, signature, needs, date: new Date() });
  writeFileSync(out, `${JSON.stringify(made, null, 2)}\n`);
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
