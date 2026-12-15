#!/usr/bin/env node
/**
 * The decisions `.github/workflows/release.yml` makes about a release, kept
 * here so they can be tested; the workflow's shell only calls `gh` and this.
 *
 *   node scripts/release.mjs <command> [--name value ...]
 *
 * Commands (each prints its answer; a refusal exits 1 with the reason on stderr):
 *
 *   ci --runs FILE                     the tagged commit's CI runs (GitHub's JSON); prints the run's link
 *   latest --releases FILE             the releases, one JSON object per line; prints the tag to call "latest"
 *   built-in --tag TAG                 the text of a page nobody wrote
 *   downloads --body FILE --signed B   the page's text with Downloads, or nothing when it has it
 *   notes --body FILE --tag TAG --manifest FILE   latest.json with the page's notes
 *   stable --tag TAG --prerelease B    whether the release moves "latest" and `stable`
 *   expected --tag TAG --updates B --stable B [--signs B]   the asset names, one per line
 *   problems --tag TAG --updates B --stable B --assets FILE --sums FILE --body FILE
 *            --tag-sha SHA [--stable-sha SHA] [--signs B --version FILE --pubkey KEY]
 *            [--manifest FILE] [--sig FILE]
 *                                      what is wrong with the published release, one per line
 *   same-key --sig FILE --pubkey KEY   refuses a signature made with a key other than KEY's
 */
import { existsSync, readFileSync } from "node:fs";
import { basename, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { sameKey } from "./update-manifest.mjs";

const SIGNED = "It is signed and notarized by Apple.";
const UNSIGNED = "The build is unsigned: right-click the app and choose Open.";
const DOWNLOADS = /^## Downloads[ \t\r]*$/gm;
const HEADING = /^## (.*?)\s*$/;
const SUMS = "SHA256SUMS";
const SIG = "SHA256SUMS.sig";
const VERSION = "VERSION";
const MANIFEST = "latest.json";
/** The server archives: the Mac one comes from the `app` job, the Linux ones from `headless`. */
const TRIPLES = ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"];
const BEFORE_YOU_UPDATE =
  "**Before you update** a host, check that no run is active. `hulahoop update` does that for you: it stops when a run is active, and `hulahoop update --wait` waits for it to end instead. A host that answers that `update` is not a command is older than the command; run the install command above again.";
const FOREIGN_SIG = `${SUMS} was signed with a key other than UPDATER_PUBLIC_KEY; no installed hulahoop would accept it`;

/** The one line a page gets when nobody wrote its notes (a tag pushed by hand). */
export function builtIn(tag) {
  return `Hulahoop ${tag}.`;
}

/** The part of the page that says which file to download, without its heading. */
export function downloads(signed) {
  const signing = signed ? SIGNED : UNSIGNED;
  return [
    `**The desktop app** (\`Hulahoop_<version>_aarch64.dmg\`) needs macOS 14 on Apple silicon. ${signing}`,
    "**The host that runs the agents** takes one of the `hulahoop-*.tar.gz` assets — one `hulahoop` binary that runs the server, the runner, and the CLI; the Linux ones carry `jj` too. On Linux, install it as a service with `curl -fsSL https://raw.githubusercontent.com/theskilllab/hulahoop/stable/scripts/install.sh | bash` (docs/UBUNTU.md); it needs no nix unless a repository uses a flake, and then nix and direnv. On macOS, unpack the asset, put `jj` on the PATH and run `./hulahoop up --listen 0.0.0.0 --port 9000`; later releases install with `./hulahoop update`. The host needs the agent CLIs; the Mac only needs the app.",
    BEFORE_YOU_UPDATE,
  ].join("\n\n");
}

/**
 * The page's text with Downloads appended, or `null` when it already has the
 * heading: a person's text is never rewritten, only added to once.
 */
export function withDownloads(body, signed) {
  if (body.match(DOWNLOADS)) return null;
  return `${body.trimEnd()}\n\n## Downloads\n\n${downloads(signed)}\n`;
}

/** The text before the first `## ` heading, and each section's text by heading. */
function sections(body) {
  const lead = [];
  const parts = new Map();
  let current = lead;
  for (const line of body.replace(/\r\n/g, "\n").split("\n")) {
    const heading = HEADING.exec(line);
    if (heading) {
      current = [];
      if (!parts.has(heading[1])) parts.set(heading[1], current);
    } else {
      current.push(line);
    }
  }
  return { lead: lead.join("\n").trim(), parts: new Map([...parts].map(([name, lines]) => [name, lines.join("\n").trim()])) };
}

/**
 * The notes the app shows for an update: the page's summary and the body of
 * its Highlights, as Markdown. `null` when the page says nothing more than
 * the built-in line.
 */
export function notes(body, tag) {
  const { lead, parts } = sections(body);
  const summary = lead === builtIn(tag) ? "" : lead;
  const found = [summary, parts.get("Highlights") ?? ""].filter((part) => part !== "");
  return found.length ? found.join("\n\n") : null;
}

/**
 * `manifest` with Tauri's `notes` set. The updater only parses a string
 * there, so nothing else is ever put in it.
 */
export function withNotes(manifest, text) {
  return text === null ? manifest : { ...manifest, notes: text };
}

/**
 * Whether the tagged commit is green: its newest `push` run of `ci.yml`
 * passed. `runs` is GitHub's `workflow_runs`; a pull request's run tests a
 * merge commit, so the caller asks for push runs only.
 */
export function ciVerdict(runs) {
  const newest = [...runs].sort((a, b) => b.created_at.localeCompare(a.created_at) || b.id - a.id)[0];
  if (!newest) {
    return {
      ok: false,
      why: "no CI run for this commit: a commit pushed together with others has no run of its own, so tag a commit CI ran on",
      url: null,
    };
  }
  const url = newest.html_url;
  if (newest.status !== "completed") return { ok: false, why: "CI is still running", url };
  if (newest.conclusion !== "success") return { ok: false, why: `CI ended as ${newest.conclusion}`, url };
  return { ok: true, why: "CI passed", url };
}

/** Compares two `v1.2.3` tags by number, part by part. */
function byVersion(a, b) {
  const parts = (tag) => tag.replace(/^v/, "").split(".").map(Number);
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i += 1) {
    const diff = (x[i] ?? 0) - (y[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

/**
 * The release GitHub should call "latest": the highest version that is
 * stable and complete (has `SHA256SUMS`). The app and `install.sh` download
 * from "latest", so it must never be a page whose files are not all there.
 */
export function latestOf(releases) {
  const complete = releases
    .filter((r) => !r.draft && stableRelease(r.tag_name, r.prerelease))
    .filter((r) => r.assets.some((asset) => asset.name === SUMS))
    .map((r) => r.tag_name);
  return complete.sort(byVersion).at(-1) ?? null;
}

/**
 * Whether a release is offered to everyone: a tag with no suffix whose page
 * is not marked pre-release (a person can tick that in Hulahoop).
 */
export function stableRelease(tag, prerelease) {
  return !tag.includes("-") && !prerelease;
}

/** The asset names a complete release has. */
export function expected(tag, { updates, stable, signs }) {
  const version = tag.replace(/^v/, "");
  const names = [`Hulahoop_${version}_aarch64.dmg`, ...TRIPLES.map((triple) => `hulahoop-${triple}.tar.gz`), VERSION, SUMS];
  if (signs) names.push(SIG);
  if (updates) names.push(`Hulahoop_${version}_aarch64.app.tar.gz`);
  if (updates && stable) names.push(MANIFEST);
  return names;
}

/** The file names `SHA256SUMS` lists. */
function listed(sums) {
  return sums
    .split("\n")
    .map((line) => /^[0-9a-f]{64}\s+\*?(.+?)\s*$/.exec(line))
    .filter(Boolean)
    .map((match) => match[1]);
}

function assetProblems({ tag, updates, stable, signs, assets, sums }) {
  const found = expected(tag, { updates, stable, signs })
    .filter((name) => !assets.includes(name))
    .map((name) => `${name} is not on the page`);
  const names = listed(sums);
  // The signature is made from SHA256SUMS, so it can never be listed in it.
  if (names.includes(SIG)) found.push(`${SUMS} lists its own signature`);
  for (const name of assets.filter((asset) => asset !== SUMS && asset !== SIG && !names.includes(asset))) {
    found.push(`${SUMS} does not list ${name}`);
  }
  for (const name of names.filter((listedName) => !assets.includes(listedName))) {
    found.push(`${SUMS} lists ${name}, which is not on the page`);
  }
  if (!stable && assets.includes(MANIFEST)) found.push(`a pre-release has ${MANIFEST}; the updater would offer it`);
  return found;
}

function manifestProblems({ tag, assets, manifest, pubkey }) {
  if (!manifest) return [`the latest release serves no ${MANIFEST}`];
  const version = tag.replace(/^v/, "");
  const found = [];
  if (manifest.version !== version) found.push(`${MANIFEST} is at ${manifest.version}, not ${version}`);
  const platforms = Object.values(manifest.platforms ?? {});
  for (const { signature, url } of platforms) {
    if (!sameKey(pubkey, signature)) found.push(`${MANIFEST} is signed with a key other than UPDATER_PUBLIC_KEY`);
    if (!assets.includes(basename(url))) found.push(`${MANIFEST} points at ${url}, which is not on the page`);
  }
  if (platforms.length === 0) found.push(`${MANIFEST} names no platform`);
  return found;
}

/**
 * What `hulahoop update` reads before the archive: `VERSION` and the
 * signature. A missing file is already reported as not on the page.
 */
function updateProblems({ tag, signs, version, sig, pubkey }) {
  const found = [];
  const wanted = tag.replace(/^v/, "");
  if (typeof version === "string" && version.trim() !== wanted) {
    found.push(`${VERSION} says ${version.trim()}, not ${wanted}`);
  }
  if (signs && sig && !sameKey(pubkey, sig)) found.push(`${SIG} is signed with a key other than UPDATER_PUBLIC_KEY`);
  return found;
}

/** What is wrong with a published release, one sentence each; empty when it is right. */
export function problems(release) {
  const found = [...assetProblems(release), ...updateProblems(release)];
  const headings = release.body.match(DOWNLOADS)?.length ?? 0;
  if (headings !== 1) found.push(`the page has ${headings} Downloads headings, not one`);
  if (release.stable && release.stableSha !== release.tagSha) {
    found.push(`stable is at ${release.stableSha || "nothing"}, not the tag's commit ${release.tagSha}`);
  }
  if (release.updates && release.stable) found.push(...manifestProblems(release));
  return found;
}

function options(argv) {
  const named = {};
  for (let i = 0; i < argv.length; i += 2) {
    if (!argv[i].startsWith("--") || argv[i + 1] === undefined) throw new Error(`unexpected argument ${argv[i]}`);
    named[argv[i].slice(2)] = argv[i + 1];
  }
  return named;
}

const read = (file) => readFileSync(file, "utf8");
const json = (file) => JSON.parse(read(file));
const yes = (value) => value === "true";
const lines = (text) => text.split("\n").filter((line) => line.trim() !== "");
const readIfThere = (file) => (file && existsSync(file) ? read(file) : null);

const COMMANDS = {
  ci: ({ runs }) => {
    const given = json(runs);
    const verdict = ciVerdict(Array.isArray(given) ? given : given.workflow_runs);
    return { out: verdict.url ?? "", refusal: verdict.ok ? null : verdict.why };
  },
  latest: ({ releases }) => ({ out: latestOf(lines(read(releases)).map((line) => JSON.parse(line))) ?? "" }),
  "built-in": ({ tag }) => ({ out: builtIn(tag) }),
  downloads: ({ body, signed }) => ({ out: withDownloads(read(body), yes(signed)) ?? "", raw: true }),
  notes: ({ body, tag, manifest }) => ({ out: JSON.stringify(withNotes(json(manifest), notes(read(body), tag)), null, 2) }),
  stable: ({ tag, prerelease }) => ({ out: String(stableRelease(tag, yes(prerelease))) }),
  expected: ({ tag, updates, stable, signs }) => ({
    out: expected(tag, { updates: yes(updates), stable: yes(stable), signs: yes(signs) }).join("\n"),
  }),
  problems: (o) => {
    const found = problems({
      tag: o.tag,
      updates: yes(o.updates),
      stable: yes(o.stable),
      signs: yes(o.signs),
      version: readIfThere(o.version),
      sig: readIfThere(o.sig),
      assets: lines(read(o.assets)).map((name) => name.trim()),
      sums: read(o.sums),
      body: read(o.body),
      manifest: o.manifest ? json(o.manifest) : null,
      pubkey: o.pubkey ?? "",
      stableSha: o["stable-sha"] ?? "",
      tagSha: o["tag-sha"],
    });
    return { out: found.join("\n"), refusal: found.length ? `${found.length} problem(s) with the release` : null };
  },
  "same-key": ({ sig, pubkey }) => ({ out: "", refusal: sameKey(pubkey, read(sig)) ? null : FOREIGN_SIG }),
};

function main([command, ...argv]) {
  const run = COMMANDS[command];
  if (!run) {
    console.error(`unknown command ${command}; one of ${Object.keys(COMMANDS).join(", ")}`);
    return 2;
  }
  const { out, refusal, raw } = run(options(argv));
  if (out) process.stdout.write(raw ? out : `${out}\n`);
  if (refusal) console.error(refusal);
  return refusal ? 1 : 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
