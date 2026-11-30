import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { loadDoneIssueCount } from "./api";

// The "+N" done count follows the Tasks project filter: a list of project ids
// and/or "none" (no project); [] means every project.

let sent: Record<string, unknown>[] = [];

beforeEach(() => {
  sent = [];
  localStorage.setItem("hulahoop.url", "http://test.invalid");
  localStorage.setItem("hulahoop.token", "t");
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_url: string, init: RequestInit) => {
      sent.push(JSON.parse(init.body as string).variables);
      return { json: async () => ({ data: { doneIssueCount: 7 } }) };
    }),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
});

describe("loadDoneIssueCount", () => {
  it("asks for every project for an empty filter", async () => {
    expect(await loadDoneIssueCount("w1", [])).toBe(7);
    expect(sent[0]).toEqual({ workspaceId: "w1", projectIds: [], noProject: false });
  });

  it("passes every chosen project id", async () => {
    await loadDoneIssueCount("w1", ["p1", "p2"]);
    expect(sent[0]).toEqual({ workspaceId: "w1", projectIds: ["p1", "p2"], noProject: false });
  });

  it("turns \"none\" into noProject and keeps it out of the ids", async () => {
    await loadDoneIssueCount("w1", ["p1", "none"]);
    expect(sent[0]).toEqual({ workspaceId: "w1", projectIds: ["p1"], noProject: true });
    await loadDoneIssueCount("w1", ["none"]);
    expect(sent[1]).toEqual({ workspaceId: "w1", projectIds: [], noProject: true });
  });
});
