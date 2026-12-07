// @vitest-environment node
/**
 * The project dialog's repository rows are back to what v0.1.0 showed: the
 * block of environment, commands, tool folders, cache variables and
 * onboarding is gone from the app, and so are the requests only it made. The
 * server keeps every field; only the app stops asking for them.
 */
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const src = __dirname;
const needs = JSON.parse(readFileSync(join(src, "serverNeeds.json"), "utf8"));
const repoFields = Object.keys(needs.query.projects.fields.repos.fields);

/** Every source file under `src`, tests included, but not the generated list. */
function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.(ts|tsx)$/.test(name) ? [path] : [];
  });
}

describe("the repository settings block is gone (Done when 2)", () => {
  it.each([
    "components/RepoSettings.tsx",
    "components/RepoSettings.css",
    "components/RepoSettings.test.tsx",
    "repoSettings.ts",
    "repoSettings.test.ts",
  ])("%s does not exist", (file) => {
    expect(existsSync(join(src, file))).toBe(false);
  });

  it("is imported or called by nothing", () => {
    const self = join(src, "repoRowNeeds.test.ts");
    const naming = sources(src)
      .filter((path) => path !== self)
      .filter((path) => /RepoSettings|repoSettings|setRepoSettings|loadEnvironments/.test(readFileSync(path, "utf8")));
    expect(naming).toEqual([]);
  });
});

describe("what the app needs from a server (Done when 3)", () => {
  it("no longer has the requests only the block made", () => {
    expect(needs.mutation.setRepoSettings).toBeUndefined();
    expect(needs.query.environments).toBeUndefined();
  });

  it.each(["environment", "setupCommand", "formatCommand", "cacheVariables", "onboardedAt", "onboarding", "recordings"])(
    "asks for no repository's %s",
    (field) => {
      expect(repoFields).not.toContain(field);
    },
  );

  it("asks why a repository cannot be unlinked", () => {
    expect(repoFields).toContain("unlinkRefusal");
  });

  it("still asks for tool folders and can decide them, for the Inbox", () => {
    expect(repoFields).toContain("toolFolders");
    for (const mutation of ["decideToolFolder", "addToolFolder", "removeToolFolder"]) {
      expect(needs.mutation[mutation]).toBeDefined();
    }
  });

  it("keeps what the v0.1.0 row shows", () => {
    for (const field of ["id", "name", "remoteUrl", "baseBookmark", "description"]) expect(repoFields).toContain(field);
  });
});
