// @vitest-environment node
/**
 * The shape of `.github/workflows/release.yml` that the release depends on and
 * that only a real tag would otherwise show: the order of its jobs, that
 * "latest" is held before CI is checked, that only `promote` publishes
 * `latest.json` and `SHA256SUMS`, and that no step writes over a page's text.
 * The workflow is read as text, a job at a time; there is no YAML parser here.
 */
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const WORKFLOWS = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", ".github", "workflows");
const RELEASE = readFileSync(resolve(WORKFLOWS, "release.yml"), "utf8");
const RECOVER = readFileSync(resolve(WORKFLOWS, "release-recover.yml"), "utf8");

/** Each job's text under `jobs:`, by name, comment lines left out. */
function jobs(workflow: string): Record<string, string> {
  const lines = workflow.split("\n");
  const start = lines.indexOf("jobs:");
  const found: Record<string, string[]> = {};
  let current = "";
  for (const line of lines.slice(start + 1)) {
    const name = /^ {2}([A-Za-z0-9_-]+):\s*$/.exec(line);
    if (name) {
      current = name[1];
      found[current] = [];
    } else if (current && !/^\s*#/.test(line)) {
      found[current].push(line);
    }
  }
  return Object.fromEntries(Object.entries(found).map(([name, body]) => [name, body.join("\n")]));
}

/** The jobs a job names under `needs:`, inline or as a list. */
function needs(job: string): string[] {
  const inline = /^ {4}needs:\s*\[([^\]]*)\]/m.exec(job) ?? /^ {4}needs:\s*([A-Za-z0-9_-]+)\s*$/m.exec(job);
  return inline ? inline[1].split(",").map((name) => name.trim()) : [];
}

const JOBS = jobs(RELEASE);

describe("release.yml jobs", () => {
  it("are start, app, headless, promote, stable and verify", () => {
    expect(Object.keys(JOBS).sort()).toEqual(["app", "headless", "promote", "stable", "start", "verify"]);
  });

  it("build only after start", () => {
    expect(needs(JOBS.app)).toContain("start");
    expect(needs(JOBS.headless)).toContain("start");
  });

  it("promote only when every build is in", () => {
    expect(needs(JOBS.promote)).toEqual(expect.arrayContaining(["start", "app", "headless"]));
  });

  it("move stable after promote, and only for a stable release", () => {
    expect(needs(JOBS.stable)).toContain("promote");
    expect(JOBS.stable).toMatch(/if:.*needs\.promote\.outputs\.stable == 'true'/);
  });

  it("verify after promote and stable", () => {
    expect(needs(JOBS.verify)).toEqual(expect.arrayContaining(["promote", "stable"]));
  });

  it("never cancel a release in progress", () => {
    expect(RELEASE).toMatch(/^concurrency:/m);
    expect(RELEASE).toContain("release-${{ github.ref }}");
    expect(RELEASE).not.toMatch(/cancel-in-progress:\s*true/);
  });
});

describe("start", () => {
  it("holds latest before it checks CI", () => {
    const held = JOBS.start.indexOf("release.mjs latest");
    const checked = JOBS.start.indexOf("release.mjs ci");
    expect(held).toBeGreaterThan(-1);
    expect(checked).toBeGreaterThan(-1);
    expect(held).toBeLessThan(checked);
  });

  it("creates a page only from the pushed tag, and not as latest", () => {
    expect(JOBS.start).toMatch(/gh release create[^\n]*--verify-tag/);
    expect(JOBS.start).toMatch(/gh release create[^\n]*--latest=false/);
  });
});

describe("what each job publishes", () => {
  const others = Object.entries(JOBS).filter(([name]) => name !== "promote");

  it("no job but start creates a release", () => {
    for (const [name, job] of Object.entries(JOBS)) {
      if (name !== "start") expect(job, name).not.toContain("gh release create");
    }
  });

  it("no job but promote uploads latest.json or SHA256SUMS", () => {
    for (const [name, job] of others) {
      for (const upload of job.match(/gh release upload[^\n]*/g) ?? []) {
        expect(upload, name).not.toMatch(/latest\.json|SHA256SUMS/);
      }
    }
    expect(JOBS.promote).toMatch(/gh release upload[^\n]*SHA256SUMS/);
  });

  it("no job but start and promote sets latest", () => {
    for (const [name, job] of others) {
      if (name !== "start") expect(job.replace(/--latest=false/g, ""), name).not.toMatch(/--latest\b/);
    }
  });

  it("the build jobs replace a file uploaded twice", () => {
    expect(JOBS.app).toMatch(/gh release upload[^\n]*--clobber/);
    expect(JOBS.headless).toMatch(/gh release upload[^\n]*--clobber/);
  });

  it("only promote edits the page's text, from the module's output", () => {
    for (const [name, job] of others) {
      expect(job, name).not.toMatch(/gh release edit[^\n]*--notes/);
    }
    expect(JOBS.promote).toContain("release.mjs downloads");
    expect(JOBS.promote).toMatch(/gh release edit[^\n]*--notes-file/);
    expect(JOBS.promote).not.toMatch(/gh release edit[^\n]*--notes /);
  });
});

describe("release-recover.yml", () => {
  it("does not re-queue a release that start refused", () => {
    const guard = RECOVER.indexOf('select(.name == "start")');
    const rerun = RECOVER.indexOf("gh run rerun");
    expect(guard).toBeGreaterThan(-1);
    expect(guard).toBeLessThan(rerun);
  });
});
