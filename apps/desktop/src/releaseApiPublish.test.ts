import { beforeEach, describe, expect, it, vi } from "vitest";

// The three requests the CI line, publishing and the chip make, and how their
// answers map to the app's types. The server is stood in for at `gql`.

const gql = vi.hoisted(() => vi.fn());

vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), gql }));

import { contentsWriteMissing, publishRelease, releaseCi } from "./releaseApi";

const releaseData = (over: Record<string, unknown> = {}) => ({
  id: "r1",
  milestoneId: "m1",
  repo: { id: "repo-a", name: "app" },
  version: "v1.3.0",
  name: null,
  status: "DRAFT",
  prerelease: false,
  publishedAt: null,
  updatedAt: "2026-03-01T12:00:00Z",
  target: "main",
  targetCommit: "0123456789abcdef",
  notes: "Notes.",
  notesEdited: false,
  notesWriting: { state: "NONE", written: false, reason: null, taskCount: 0 },
  githubUrl: null,
  publishError: null,
  tasks: [],
  ...over,
});

beforeEach(() => gql.mockReset());

describe("releaseCi", () => {
  it("reads a saved release's CI by its id and lower-cases the state", async () => {
    gql.mockResolvedValue({ release: { ci: { state: "FAILING", failedCheck: "build-docs", problem: null } } });
    expect(await releaseCi("r1")).toEqual({ state: "failing", failedCheck: "build-docs", problem: null });
    const [query, variables] = gql.mock.calls[0];
    expect(query).toMatch(/release\(id: \$id\)\s*\{\s*ci\s*\{[^}]*state[^}]*failedCheck[^}]*problem/);
    expect(variables).toEqual({ id: "r1" });
  });

  it("answers no result with the server's problem", async () => {
    gql.mockResolvedValue({ release: { ci: { state: "NONE", failedCheck: null, problem: "GitHub did not answer." } } });
    expect(await releaseCi("r1")).toEqual({ state: "none", failedCheck: null, problem: "GitHub did not answer." });
  });

  it("throws when the release is gone", async () => {
    gql.mockResolvedValue({ release: null });
    await expect(releaseCi("r1")).rejects.toThrow("This release no longer exists.");
  });
});

describe("publishRelease", () => {
  it("publishes by id and maps the release", async () => {
    gql.mockResolvedValue({
      publishRelease: releaseData({ status: "PUBLISHED", publishedAt: "2026-03-02T12:00:00Z", githubUrl: "https://github.com/o/app/releases/tag/v1.3.0" }),
    });
    const result = await publishRelease("r1");
    expect(result).toMatchObject({ id: "r1", state: "published", url: "https://github.com/o/app/releases/tag/v1.3.0", publishError: null });
    const [query, variables] = gql.mock.calls[0];
    expect(query).toMatch(/mutation[\s\S]*publishRelease\(id: \$id\)[\s\S]*publishError/);
    expect(variables).toEqual({ id: "r1" });
  });

  it("answers a refusal as a draft with its publishError, without throwing", async () => {
    gql.mockResolvedValue({ publishRelease: releaseData({ publishError: "`v1.3.0` is already a tag on o/app." }) });
    const result = await publishRelease("r1");
    expect(result).toMatchObject({ state: "draft", publishError: "`v1.3.0` is already a tag on o/app." });
  });
});

describe("contentsWriteMissing", () => {
  it("asks the repository's access and is true only for a missing Contents write", async () => {
    gql.mockResolvedValue({ releaseAccess: { missing: "Contents write" } });
    expect(await contentsWriteMissing("repo-a")).toBe(true);
    const [query, variables] = gql.mock.calls[0];
    expect(query).toMatch(/releaseAccess\(repoId: \$repoId\)\s*\{\s*missing/);
    expect(variables).toEqual({ repoId: "repo-a" });

    for (const missing of [null, "GitHub remote", "GitHub connection", "Installation on o/app"]) {
      gql.mockResolvedValue({ releaseAccess: { missing } });
      expect(await contentsWriteMissing("repo-a")).toBe(false);
    }
  });
});
