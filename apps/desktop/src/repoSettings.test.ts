import { describe, expect, it } from "vitest";
import type { Repo } from "./api";
import { changed, whoSet, type Recording } from "./repoSettings";

const now = new Date("2026-12-05T12:00:00Z");

function recording(change: Partial<Recording>): Recording {
  return {
    field: "setup",
    setBy: "run",
    person: null,
    agent: null,
    issueKey: null,
    runId: null,
    setAt: "2026-12-04T12:00:00Z",
    ...change,
  };
}

const repo: Repo = {
  id: "r1",
  name: "api",
  remoteUrl: "https://github.com/acme/api.git",
  vcs: "jj",
  baseBookmark: "main",
  contractVersion: "1",
  fetchedAt: null,
  description: null,
  environment: "flake",
  setupCommand: "just setup",
  formatCommand: "",
  recordings: [],
};

describe("whoSet", () => {
  it("names the person who set a value", () => {
    expect(whoSet(recording({ setBy: "person", person: "Reza" }), now)).toBe("Set by Reza, 4 Dec");
  });

  it("names the agent and the task of the run that recorded a value", () => {
    expect(whoSet(recording({ setBy: "run", agent: "Developer", issueKey: "HUL-12", runId: "run-1" }), now)).toBe(
      "Recorded by Developer in HUL-12, 4 Dec",
    );
  });

  it("leaves out what a run's recording does not know", () => {
    expect(whoSet(recording({ setBy: "run", agent: "Developer" }), now)).toBe("Recorded by Developer, 4 Dec");
    expect(whoSet(recording({ setBy: "run", issueKey: "HUL-12" }), now)).toBe("Recorded in HUL-12, 4 Dec");
  });

  it("names nobody for a value recorded before recordings were kept", () => {
    expect(whoSet(recording({ setBy: "upgrade", setAt: "2026-12-03T12:00:00Z" }), now)).toBe("Recorded 3 Dec");
  });
});

describe("changed", () => {
  const same = { environment: "flake", setupCommand: "just setup", formatCommand: "" };

  it("sends nothing when nothing differs", () => {
    expect(changed(repo, same)).toEqual({});
  });

  it("sends only the fields that differ", () => {
    expect(changed(repo, { ...same, setupCommand: "npm ci" })).toEqual({ setupCommand: "npm ci" });
    expect(changed(repo, { ...same, environment: "host", formatCommand: "npm run fmt" })).toEqual({
      environment: "host",
      formatCommand: "npm run fmt",
    });
  });

  it("sends an emptied command as none", () => {
    expect(changed(repo, { ...same, setupCommand: "" })).toEqual({ setupCommand: "" });
  });

  it("sends changed cache variables", () => {
    const before = { ...repo, cacheVariables: "GOMODCACHE" };
    expect(changed(before, { ...same, cacheVariables: "GOMODCACHE" })).toEqual({});
    expect(changed(before, { ...same, cacheVariables: "" })).toEqual({ cacheVariables: "" });
  });

  it("sends no environment while none is recorded and none was chosen", () => {
    expect(changed({ ...repo, environment: null }, { ...same, environment: null })).toEqual({});
  });
});
