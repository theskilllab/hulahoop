// @vitest-environment node
/**
 * The list of what the app asks a server for is generated from the app's own
 * requests and committed beside them. It must match a fresh collection, so a
 * change to a request that forgot to rebuild the list fails here, and a change
 * that touches no request leaves the file as it is.
 */
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { collectNeeds, serialize } from "../scripts/collect-server-needs.mjs";

const desktop = join(__dirname, "..");
const src = join(desktop, "src");

describe("the committed serverNeeds.json", () => {
  it("collects every request in the app without an error", () => {
    const { errors } = collectNeeds(src);
    expect(errors).toEqual([]);
  });

  it("is byte for byte what a fresh collection writes", () => {
    const committed = readFileSync(join(src, "serverNeeds.json"), "utf8");
    expect(committed).toBe(serialize(collectNeeds(src).needs));
  });

  it("names a request the app is known to make", () => {
    const needs = JSON.parse(readFileSync(join(src, "serverNeeds.json"), "utf8"));
    expect(Object.keys(needs).sort()).toEqual(["mutation", "query", "subscription"]);
    expect(needs.subscription.workspaceChanges).toBeDefined();
    expect(needs.subscription.workspaceChanges.args).toEqual({ workspaceId: {} });
    expect(needs.subscription.workspaceChanges.types).toEqual(["UUID"]);
  });

  it("is not changed by the introspection request the app sends to compare", () => {
    const text = readFileSync(join(src, "serverNeeds.json"), "utf8");
    expect(text).not.toContain("__schema");
  });
});

describe("the build", () => {
  it("collects the list before it type-checks and bundles", () => {
    const pkg = JSON.parse(readFileSync(join(desktop, "package.json"), "utf8"));
    expect(pkg.scripts.build).toMatch(/^node scripts\/collect-server-needs\.mjs && /);
  });

  it("has a --check mode that passes on a fresh list and writes nothing", () => {
    const before = readFileSync(join(src, "serverNeeds.json"), "utf8");
    const result = spawnSync(process.execPath, ["scripts/collect-server-needs.mjs", "--check"], {
      cwd: desktop,
      encoding: "utf8",
    });
    expect(result.status, result.stderr).toBe(0);
    expect(readFileSync(join(src, "serverNeeds.json"), "utf8")).toBe(before);
  });
});
