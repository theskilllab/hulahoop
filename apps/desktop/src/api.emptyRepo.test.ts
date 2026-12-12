import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { addRepo, loadWorkspace } from "./api";

// Contract (plan: an empty linked repository gets its base branch): the base is
// sent when the repository is created, so the fetch queued with it cannot
// create the wrong branch; the projects query reads what the dialog shows.

let bodies: { query: string; variables: Record<string, unknown> }[] = [];

beforeEach(() => {
  bodies = [];
  localStorage.setItem("hulahoop.url", "http://127.0.0.1:7777");
  localStorage.setItem("hulahoop.token", "secret");
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_url: string, init: RequestInit) => {
      bodies.push(JSON.parse(String(init.body)));
      const data = {
        addRepo: { id: "r9" },
        workspaces: [{ id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null }],
        projects: [],
        agents: [],
      };
      return new Response(JSON.stringify({ data }), { status: 200 });
    }),
  );
});

afterEach(() => vi.unstubAllGlobals());

describe("addRepo", () => {
  it("creates the repository with its base in one request", async () => {
    const id = await addRepo("p1", { name: "web", remoteUrl: "https://github.com/acme/web.git", baseBookmark: "trunk", description: "" });
    expect(id).toBe("r9");
    expect(bodies).toHaveLength(1);
    expect(bodies[0].query).toMatch(/addRepo\([^)]*baseBookmark:\s*\$baseBookmark/);
    expect(bodies[0].variables).toMatchObject({ projectId: "p1", name: "web", baseBookmark: "trunk" });
  });

  it("sends main too, rather than leaving it to the server", async () => {
    await addRepo("p1", { name: "api", remoteUrl: "/srv/api", baseBookmark: "main", description: "" });
    expect(bodies).toHaveLength(1);
    expect(bodies[0].variables).toMatchObject({ baseBookmark: "main" });
  });
});

describe("loadWorkspace", () => {
  it("reads whether each repository is empty, its GitHub name and why its fetch failed", async () => {
    await loadWorkspace("w1").catch(() => undefined);
    const projects = bodies.find((body) => body.query.includes("projects(workspaceId"));
    expect(projects, "the projects query was sent").toBeDefined();
    const repos = projects!.query.slice(projects!.query.indexOf("repos {"));
    for (const field of ["baseEmpty", "fullName", "fetchProblem"]) expect(repos).toContain(field);
  });
});
