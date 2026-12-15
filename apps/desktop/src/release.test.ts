// @vitest-environment node
/**
 * The decisions `release.yml` leaves to `scripts/release.mjs`: the page's text
 * and its Downloads part, the notes `latest.json` carries, whether the tagged
 * commit is green, which release GitHub calls "latest", which files a release
 * must have, and what the last check finds wrong with a published release.
 */
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  builtIn,
  ciVerdict,
  downloads,
  expected,
  latestOf,
  notes,
  problems,
  stableRelease,
  withDownloads,
  withNotes,
} from "../scripts/release.mjs";
import { manifest } from "../scripts/update-manifest.mjs";

const SIGNED = "It is signed and notarized by Apple.";
const UNSIGNED = "The build is unsigned: right-click the app and choose Open.";

const BEFORE_YOU_UPDATE =
  "**Before you update** a host, check that no run is active. `hulahoop update` does that for you: it stops when a run is active, and `hulahoop update --wait` waits for it to end instead. A host that answers that `update` is not a command is older than the command; run the install command above again.";

const SUMMARY =
  "Sub-tasks now behave like one piece of work, several agents can share a sign-in without cutting each other off, and installing on Linux is one command.";

const HIGHLIGHTS = [
  "**A parent task follows its sub-tasks.** Its status is worked out from them, so it moves across the board by itself. Move the parent to To do and all its sub-tasks are queued, in order. A sub-task that's blocked shows as a marker on the parent.",
  "**You decide how fast a group of sub-tasks goes.** Sub-tasks take their parent's priority. Once a group has started, its next sub-task goes ahead of other work at the same priority, so it gets finished instead of being overtaken. Lower the parent's priority and it steps aside for everything else.",
  "**Installing on Linux needs nothing prepared.** The installer checks what's missing, says why it's needed, shows the exact command, and runs it when you agree. On recent Ubuntu it lets the sandbox start by permitting one program, instead of switching a protection off for the whole machine.",
].join("\n\n");

/** The v0.1.3 notes, written by hand in the approved shape. */
const V013 = `${SUMMARY}

## Before you update

- **Update the server first, then the app.** The app tells you if the server is too old and waits.
- **NixOS:** update the \`hulahoop\` input and rebuild. **Other Linux:** run \`hulahoop update\`.

## Highlights

${HIGHLIGHTS}

## New

- **Zoom on the workflow diagram:** fixed steps from 50% to 200%, shortcuts, and pinch.

## Fixed

- **The board could stay blank** in Parents view while agents were running.

## Good to know

- Installing on Debian and on arm64 machines is expected to work but hasn't been tried by a person yet.
`;

describe("builtIn", () => {
  it("is the one line a page gets when nobody wrote notes", () => {
    expect(builtIn("v0.2.0")).toBe("Hulahoop v0.2.0.");
  });
});

describe("downloads", () => {
  it("is today's two paragraphs, with the signed sentence", () => {
    const text = downloads(true);
    expect(text.startsWith("**The desktop app** (`Hulahoop_<version>_aarch64.dmg`) needs macOS 14 on Apple silicon.")).toBe(true);
    expect(text).toContain(SIGNED);
    expect(text).not.toContain(UNSIGNED);
    expect(text).toContain("**The host that runs the agents** takes one of the `hulahoop-*.tar.gz` assets");
    expect(text).toContain(
      "`curl -fsSL https://raw.githubusercontent.com/theskilllab/hulahoop/stable/scripts/install.sh | bash`",
    );
    expect(text).toContain("The host needs the agent CLIs; the Mac only needs the app.");
    expect(text).not.toContain("## Downloads");
  });

  it("ends with the Before you update paragraph, which names hulahoop update and --wait", () => {
    for (const signed of [true, false]) {
      const paragraphs = downloads(signed).split("\n\n");
      expect(paragraphs).toHaveLength(3);
      const last = paragraphs[2];
      expect(last.startsWith("**Before you update**")).toBe(true);
      expect(last).toContain("`hulahoop update`");
      expect(last).toContain("--wait");
      expect(last).toBe(BEFORE_YOU_UPDATE);
    }
  });

  it("tells a macOS host to update with ./hulahoop update", () => {
    for (const signed of [true, false]) {
      const host = downloads(signed).split("\n\n")[1];
      const mac = host.slice(host.indexOf("On macOS"));
      expect(host).toContain("On macOS");
      expect(mac.slice(0, mac.indexOf("The host needs"))).toContain("`./hulahoop update`");
    }
  });

  it("says how to open an unsigned build", () => {
    expect(downloads(false)).toContain(UNSIGNED);
    expect(downloads(false)).not.toContain(SIGNED);
  });
});

describe("V013", () => {
  it("tells other Linux hosts to run hulahoop update", () => {
    expect(V013).toContain("**Other Linux:** run `hulahoop update`.");
  });
});

describe("withDownloads", () => {
  it("appends Downloads once to written notes and keeps every earlier character", () => {
    const text = withDownloads(V013, true);
    expect(text).toBe(`${V013.trimEnd()}\n\n## Downloads\n\n${downloads(true)}\n`);
    expect(text.startsWith(V013.trimEnd())).toBe(true);
    expect(text.match(/^## Downloads\s*$/gm)).toHaveLength(1);
  });

  it("leaves a text that already has Downloads alone", () => {
    expect(withDownloads(withDownloads(V013, true), true)).toBeNull();
  });

  it("leaves the heading alone whatever follows it", () => {
    expect(withDownloads(`${SUMMARY}\n\n## Downloads\n\nSomething a person wrote.\n`, false)).toBeNull();
  });

  it("gives a hand-pushed tag its built-in line followed by Downloads", () => {
    expect(withDownloads(builtIn("v0.2.0"), false)).toBe(`Hulahoop v0.2.0.\n\n## Downloads\n\n${downloads(false)}\n`);
  });

  it("chooses the signing sentence", () => {
    expect(withDownloads(V013, true)).toContain(SIGNED);
    expect(withDownloads(V013, false)).toContain(UNSIGNED);
  });
});

describe("notes", () => {
  it("takes the summary and the three highlights from written notes", () => {
    expect(notes(V013, "v0.1.3")).toBe(`${SUMMARY}\n\n${HIGHLIGHTS}`);
  });

  it("leaves out every other part, Downloads included", () => {
    const text = notes(withDownloads(V013, true), "v0.1.3");
    expect(text).toBe(`${SUMMARY}\n\n${HIGHLIGHTS}`);
    for (const left of ["Before you update", "Update the server first", "## New", "Zoom on", "Downloads", "desktop app"]) {
      expect(text).not.toContain(left);
    }
  });

  it("gives nothing for the built-in text", () => {
    expect(notes(builtIn("v0.2.0"), "v0.2.0")).toBeNull();
  });

  it("gives nothing for the built-in text with Downloads", () => {
    expect(notes(withDownloads(builtIn("v0.2.0"), true), "v0.2.0")).toBeNull();
  });

  it("gives the summary alone when there are no highlights", () => {
    expect(notes(`${SUMMARY}\n\n## Fixed\n\n- Something.\n`, "v0.1.3")).toBe(SUMMARY);
  });

  it("gives the highlights alone when the summary is the built-in line", () => {
    expect(notes(`Hulahoop v0.1.3.\n\n## Highlights\n\n${HIGHLIGHTS}\n`, "v0.1.3")).toBe(HIGHLIGHTS);
  });

  it("reads Windows line ends as plain ones", () => {
    expect(notes(V013.replace(/\n/g, "\r\n"), "v0.1.3")).toBe(`${SUMMARY}\n\n${HIGHLIGHTS}`);
  });
});

const NEEDS = { query: {}, mutation: {}, subscription: {} };
const URL_ = "https://github.com/theskilllab/hulahoop/releases/download/v0.3.0/Hulahoop_0.3.0_aarch64.app.tar.gz";

function made() {
  return manifest({ version: "0.3.0", url: URL_, signature: "sig", needs: NEEDS, date: new Date("2026-12-13T10:00:00Z") });
}

describe("withNotes", () => {
  it("sets notes as a string", () => {
    const out = withNotes(made(), "A summary.");
    expect(out.notes).toBe("A summary.");
    expect(typeof out.notes).toBe("string");
  });

  it("keeps every key the updater and the app read", () => {
    const out = withNotes(made(), "A summary.");
    expect(out.version).toBe("0.3.0");
    expect(out.pub_date).toBe(made().pub_date);
    expect(out.platforms).toEqual(made().platforms);
    expect(out.needs).toEqual(NEEDS);
  });

  it("leaves the manifest as it was when there are no notes", () => {
    const out = withNotes(made(), null);
    expect(out).toEqual(made());
    expect(Object.keys(out)).not.toContain("notes");
  });
});

/** One entry of GitHub's `workflow_runs`, newest first as the API lists them. */
function run(id: number, status: string, conclusion: string | null, created: string) {
  return { id, status, conclusion, created_at: created, html_url: `https://github.com/theskilllab/hulahoop/actions/runs/${id}` };
}

describe("ciVerdict", () => {
  it("refuses a commit with no CI run", () => {
    const verdict = ciVerdict([]);
    expect(verdict.ok).toBe(false);
    expect(verdict.why).toMatch(/no CI run/);
  });

  it("accepts a commit whose newest run passed after an older one failed", () => {
    const verdict = ciVerdict([
      run(2, "completed", "success", "2026-12-13T11:00:00Z"),
      run(1, "completed", "failure", "2026-12-13T10:00:00Z"),
    ]);
    expect(verdict.ok).toBe(true);
    expect(verdict.url).toBe("https://github.com/theskilllab/hulahoop/actions/runs/2");
  });

  it("refuses while the newest run is still going, even after an older success", () => {
    const verdict = ciVerdict([
      run(2, "in_progress", null, "2026-12-13T11:00:00Z"),
      run(1, "completed", "success", "2026-12-13T10:00:00Z"),
    ]);
    expect(verdict.ok).toBe(false);
    expect(verdict.why).toMatch(/still running/);
    expect(verdict.url).toBe("https://github.com/theskilllab/hulahoop/actions/runs/2");
  });

  it("refuses a cancelled run", () => {
    const verdict = ciVerdict([run(3, "completed", "cancelled", "2026-12-13T11:00:00Z")]);
    expect(verdict.ok).toBe(false);
    expect(verdict.why).toMatch(/cancelled/);
  });

  it("refuses a failed run", () => {
    const verdict = ciVerdict([run(4, "completed", "failure", "2026-12-13T11:00:00Z")]);
    expect(verdict.ok).toBe(false);
    expect(verdict.why).toMatch(/failure/);
    expect(verdict.url).toBe("https://github.com/theskilllab/hulahoop/actions/runs/4");
  });
});

/** One entry of GitHub's releases list. */
function release(tag: string, { draft = false, prerelease = false, sums = true } = {}) {
  const assets = [{ name: "hulahoop-x86_64-unknown-linux-gnu.tar.gz" }, ...(sums ? [{ name: "SHA256SUMS" }] : [])];
  return { tag_name: tag, draft, prerelease, assets };
}

describe("latestOf", () => {
  it("is the highest complete stable release", () => {
    expect(latestOf([release("v0.1.3"), release("v0.1.4"), release("v0.1.2")])).toBe("v0.1.4");
  });

  it("orders versions by number, not by text", () => {
    expect(latestOf([release("v0.1.9"), release("v0.1.10")])).toBe("v0.1.10");
  });

  it("skips drafts, pre-releases, suffixed tags and releases without SHA256SUMS", () => {
    const releases = [
      release("v0.1.4"),
      release("v0.2.0", { draft: true }),
      release("v0.1.9", { prerelease: true }),
      release("v0.3.0-rc1"),
      release("v0.1.5", { sums: false }),
    ];
    expect(latestOf(releases)).toBe("v0.1.4");
  });

  it("is nothing when no release is complete", () => {
    expect(latestOf([])).toBeNull();
    expect(latestOf([release("v0.2.0", { sums: false }), release("v0.3.0-rc1")])).toBeNull();
  });
});

describe("stableRelease", () => {
  it.each([
    ["v0.2.0", false, true],
    ["v0.2.0", true, false],
    ["v0.2.0-rc1", false, false],
    ["v0.2.0-rc1", true, false],
  ])("%s with pre-release %s is stable: %s", (tag, prerelease, stable) => {
    expect(stableRelease(tag, prerelease)).toBe(stable);
  });
});

const BUILDS = [
  "Hulahoop_0.3.0_aarch64.dmg",
  "hulahoop-aarch64-apple-darwin.tar.gz",
  "hulahoop-x86_64-unknown-linux-gnu.tar.gz",
  "hulahoop-aarch64-unknown-linux-gnu.tar.gz",
];
const UPDATE = "Hulahoop_0.3.0_aarch64.app.tar.gz";

const SIG = "SHA256SUMS.sig";

describe("expected", () => {
  it.each([
    [false, false, false, [...BUILDS, "VERSION", "SHA256SUMS"]],
    [false, true, false, [...BUILDS, "VERSION", "SHA256SUMS"]],
    [true, false, false, [...BUILDS, UPDATE, "VERSION", "SHA256SUMS"]],
    [true, true, false, [...BUILDS, UPDATE, "VERSION", "SHA256SUMS", "latest.json"]],
    [false, false, true, [...BUILDS, "VERSION", "SHA256SUMS", SIG]],
    [false, true, true, [...BUILDS, "VERSION", "SHA256SUMS", SIG]],
    [true, false, true, [...BUILDS, UPDATE, "VERSION", "SHA256SUMS", SIG]],
    [true, true, true, [...BUILDS, UPDATE, "VERSION", "SHA256SUMS", SIG, "latest.json"]],
  ])("with updates %s, stable %s and signs %s", (updates, stable, signs, names) => {
    expect([...expected("v0.3.0", { updates, stable, signs })].sort()).toEqual([...names].sort());
  });
});

const b64 = (bytes: Uint8Array | string) => Buffer.from(bytes).toString("base64");

/** A minisign public key or signature line as Tauri stores it, for key id `id`. */
function key(kind: "public" | "signature", id: number): string {
  const bytes = Uint8Array.from([69, 100, id, id, id, id, id, id, id, id, ...new Array(32).fill(7)]);
  return b64(`untrusted comment: ${kind}\n${b64(bytes)}\n`);
}

const TAG_SHA = "a".repeat(40);

/** Everything `verify` gathers about a release that is right. */
function right() {
  const assets = [...BUILDS, UPDATE, "VERSION", "SHA256SUMS", SIG, "latest.json"];
  const sums = assets
    .filter((name) => name !== "SHA256SUMS" && name !== SIG)
    .map((name, i) => `${String(i).repeat(64).slice(0, 64)}  ${name}`)
    .join("\n");
  return {
    tag: "v0.3.0",
    updates: true,
    stable: true,
    signs: true,
    version: "0.3.0\n",
    sig: key("signature", 1),
    assets,
    sums: `${sums}\n`,
    body: withDownloads(V013, true),
    manifest: manifest({ version: "0.3.0", url: URL_, signature: key("signature", 1), needs: NEEDS, date: new Date() }),
    pubkey: key("public", 1),
    stableSha: TAG_SHA,
    tagSha: TAG_SHA,
  };
}

describe("problems", () => {
  it("finds nothing wrong with a right release", () => {
    expect(problems(right())).toEqual([]);
  });

  it("finds nothing wrong with a right pre-release", () => {
    const given = right();
    const assets = given.assets.filter((name) => name !== "latest.json");
    const sums = given.sums
      .split("\n")
      .filter((line) => !line.endsWith("latest.json"))
      .join("\n");
    expect(problems({ ...given, tag: "v0.3.0", stable: false, assets, sums, manifest: null, stableSha: "b".repeat(40) })).toEqual(
      [],
    );
  });

  it("names a missing asset", () => {
    const given = right();
    const found = problems({ ...given, assets: given.assets.filter((name) => name !== BUILDS[2]) });
    expect(found.length).toBeGreaterThan(0);
    expect(found.join(" ")).toContain(BUILDS[2]);
  });

  it("names an asset that SHA256SUMS does not list", () => {
    const given = right();
    const sums = given.sums
      .split("\n")
      .filter((line) => !line.endsWith(BUILDS[0]))
      .join("\n");
    const found = problems({ ...given, sums });
    expect(found.length).toBeGreaterThan(0);
    expect(found.join(" ")).toContain(BUILDS[0]);
  });

  it("names a file SHA256SUMS lists that is not on the page", () => {
    const given = right();
    const found = problems({ ...given, sums: `${given.sums}${"f".repeat(64)}  stray.tar.gz\n` });
    expect(found.join(" ")).toContain("stray.tar.gz");
  });

  it("finds Downloads missing", () => {
    expect(problems({ ...right(), body: V013 }).length).toBeGreaterThan(0);
  });

  it("finds Downloads twice", () => {
    const given = right();
    expect(problems({ ...given, body: `${given.body}\n## Downloads\n\nAgain.\n` }).length).toBeGreaterThan(0);
  });

  it("finds latest.json at the old version", () => {
    const given = right();
    expect(problems({ ...given, manifest: { ...given.manifest, version: "0.2.9" } }).length).toBeGreaterThan(0);
  });

  it("finds latest.json signed with another key", () => {
    expect(problems({ ...right(), pubkey: key("public", 2) }).length).toBeGreaterThan(0);
  });

  it("finds latest.json pointing at a file that is not on the page", () => {
    const given = right();
    const other = { ...given.manifest.platforms["darwin-aarch64"], url: URL_.replace("0.3.0_", "0.2.9_") };
    expect(problems({ ...given, manifest: { ...given.manifest, platforms: { "darwin-aarch64": other } } }).length).toBeGreaterThan(0);
  });

  it("finds stable on another commit", () => {
    expect(problems({ ...right(), stableSha: "b".repeat(40) }).length).toBeGreaterThan(0);
  });

  it("finds VERSION saying another version", () => {
    const found = problems({ ...right(), version: "0.2.9\n" });
    expect(found).toContain("VERSION says 0.2.9, not 0.3.0");
  });

  it("finds SHA256SUMS.sig signed with another key", () => {
    const found = problems({ ...right(), sig: key("signature", 2) });
    expect(found).toContain("SHA256SUMS.sig is signed with a key other than UPDATER_PUBLIC_KEY");
  });

  it("finds a signing release without SHA256SUMS.sig", () => {
    const given = right();
    const found = problems({ ...given, assets: given.assets.filter((name) => name !== SIG), sig: null });
    expect(found).toContain(`${SIG} is not on the page`);
  });

  it("finds SHA256SUMS listing its own signature", () => {
    const given = right();
    const found = problems({ ...given, sums: `${given.sums}${"e".repeat(64)}  ${SIG}\n` });
    expect(found).toContain("SHA256SUMS lists its own signature");
  });

  it("finds nothing wrong with a release that does not sign and has no signature", () => {
    const given = right();
    expect(problems({ ...given, signs: false, sig: null, assets: given.assets.filter((name) => name !== SIG) })).toEqual([]);
  });

  it("finds latest.json on a pre-release", () => {
    const given = right();
    expect(problems({ ...given, stable: false, manifest: null, stableSha: "b".repeat(40) }).length).toBeGreaterThan(0);
  });
});

describe("the same-key command", () => {
  function sameKeyCommand(signature: string, pubkey: string) {
    const dir = mkdtempSync(join(tmpdir(), "release-same-key-"));
    const sig = join(dir, "SHA256SUMS.sig");
    writeFileSync(sig, signature);
    return spawnSync(process.execPath, ["scripts/release.mjs", "same-key", "--sig", sig, "--pubkey", pubkey], {
      cwd: join(__dirname, ".."),
      encoding: "utf8",
    });
  }

  it("accepts a signature made with the public key's pair", () => {
    const result = sameKeyCommand(key("signature", 1), key("public", 1));
    expect(result.status, result.stderr).toBe(0);
  });

  it("refuses a signature made with another key", () => {
    const result = sameKeyCommand(key("signature", 2), key("public", 1));
    expect(result.status).toBe(1);
    expect(result.stderr).toContain(
      "SHA256SUMS was signed with a key other than UPDATER_PUBLIC_KEY; no installed hulahoop would accept it",
    );
  });
});
