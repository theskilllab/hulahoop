import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ISSUE_DETAIL_FIELDS, ISSUE_SUMMARY_FIELDS, loadBoard, loadWorkspaceIssues } from "./api";

// Contract (plan HUL-121, Done when 6): in Parents the app asks the server for
// top-level tasks only; the flat list everything else reads still asks for all.

let bodies: { query: string; variables: Record<string, unknown> }[] = [];

beforeEach(() => {
  bodies = [];
  localStorage.setItem("hulahoop.url", "http://127.0.0.1:7777");
  localStorage.setItem("hulahoop.token", "secret");
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_url: string, init: RequestInit) => {
      bodies.push(JSON.parse(String(init.body)));
      return new Response(JSON.stringify({ data: { issues: [] } }), { status: 200 });
    }),
  );
});

afterEach(() => vi.unstubAllGlobals());

describe("loadBoard", () => {
  it("asks for top-level tasks only when topLevel is true", async () => {
    await loadBoard("w1", false, true);
    expect(bodies).toHaveLength(1);
    expect(bodies[0].variables).toMatchObject({ workspaceId: "w1", includeDone: false, topLevel: true });
    expect(bodies[0].query).toMatch(/issues\([^)]*topLevel:\s*\$topLevel/);
  });

  it("asks for every task by default", async () => {
    await loadBoard("w1", true);
    expect(bodies[0].variables).toMatchObject({ workspaceId: "w1", includeDone: true, topLevel: false });
  });

  it("keeps the flat list flat for the rest of the app", async () => {
    await loadWorkspaceIssues("w1", false);
    expect(bodies[0].variables).toMatchObject({ topLevel: false });
  });
});

describe("ISSUE_SUMMARY_FIELDS", () => {
  const flat = (text: string) => text.replace(/\s+/g, " ");

  it("asks for the parent and the nested sub-tasks the marker reads", () => {
    expect(flat(ISSUE_SUMMARY_FIELDS)).toContain("parent { id key }");
    expect(flat(ISSUE_SUMMARY_FIELDS)).toMatch(
      /subTasks \{ id key title status assignee \{ type id name \} currentRun \{ id agentId status waitReason \} \}/,
    );
  });

  it("leaves the panel's fields alone", () => {
    expect(ISSUE_DETAIL_FIELDS).not.toContain("subTasks {");
  });
});
